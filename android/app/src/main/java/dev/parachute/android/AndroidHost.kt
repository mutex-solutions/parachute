package dev.parachute.android

import android.view.accessibility.AccessibilityNodeInfo
import android.view.accessibility.AccessibilityNodeInfo.AccessibilityAction
import com.phoneuse.agent.DeviceController
import com.phoneuse.agent.GlobalAction
import com.phoneuse.agent.ServiceUnavailableException
import com.phoneuse.agent.SettleKind
import com.phoneuse.screen.ScreenSnapshot
import com.phoneuse.screen.UiNode
import com.phoneuse.service.AccessibilityTreeReader
import com.phoneuse.service.PhoneUseAccessibilityService
import dev.parachute.android.ui.UiBus
import dev.parachute.android.ui.UiState
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject

/**
 * The one method dispatcher of the Android platform layer. Two transports reach it with the same methods and
 * JSON: the Rust core in this process through JNI ([Host.call]) and the Rust core on a computer through
 * [HostSocket]. The vendored OpenPhoneUse controller does the work.
 *
 * Node handles: `observe` numbers the nodes of one read and returns its generation `gen`. Every method that
 * names a node takes `gen` and `id`; a handle from an older read is refused as stale, never guessed.
 */
class AndroidHost : Host {
    private var gen = 0L
    private var nodes: List<UiNode> = emptyList()

    /** The node the next question is about ("aim"), or null when the core named none. */
    private var aimed: UiNode? = null

    /** JNI entry: the same envelope as the socket, without the id. */
    override fun call(method: String, argsJson: String): String = try {
        JSONObject().put("ok", true).put("result", invoke(method, JSONObject(argsJson.ifEmpty { "{}" }))).toString()
    } catch (e: Exception) {
        JSONObject().put("ok", false).put("error", message(e)).toString()
    }

    /** Runs one method. Blocks; never call it on the main thread. Throws with a short reason on failure. */
    @Synchronized
    fun invoke(method: String, a: JSONObject): Any {
        val service = PhoneUseAccessibilityService.instance ?: throw ServiceUnavailableException()
        val c = service.controller
        return runBlocking {
            when (method) {
                "observe" -> observe(c.snapshot())
                "click" -> {
                    val node = node(a)
                    actingAt(node)
                    // "long": press and hold (selects a row, opens its menu) instead of a tap.
                    val long = a.optBoolean("long", false)
                    var how = "action"
                    var done = c.click(node, long)
                    if (!done) {
                        // No clickable node there (a custom view): touch the part of it that is not covered.
                        val b = node.uncovered ?: node.bounds
                        how = "tap"
                        done = !b.isEmpty && (if (long) c.longPress(b.centerX, b.centerY) else c.tap(b.centerX, b.centerY))
                    }
                    JSONObject().put("done", done).put("how", how)
                }
                "set_text" -> done(c.setText(node(a).also { actingAt(it) }, a.getString("text")))
                "append_text" -> {
                    val more = a.getString("text")
                    edit(c, service, node(a), secret = { more }) { it + more }
                }
                "delete_last" -> edit(c, service, node(a), secret = { throw IllegalStateException("a password cannot be edited, only set") }) {
                    // One character as the reader sees it: an emoji or an accented letter goes as a whole.
                    val at = java.text.BreakIterator.getCharacterInstance().apply { setText(it); last() }.previous()
                    if (at == java.text.BreakIterator.DONE) "" else it.substring(0, at)
                }
                "aim" -> { aimed = if (a.has("id")) node(a) else null; JSONObject() }
                "focus" -> {
                    val node = node(a)
                    actingAt(node)
                    val live = AccessibilityTreeReader(service).resolve(node) ?: throw IllegalStateException("stale: node gone")
                    val ok = live.performAction(AccessibilityNodeInfo.ACTION_FOCUS) ||
                        (node.editable && live.performAction(AccessibilityNodeInfo.ACTION_CLICK))
                    done(ok)
                }
                "global" -> when (val action = a.getString("action").lowercase()) {
                    "enter" -> {
                        // Enter is the keyboard's action key (Search, Go, Next, Send) on the field that has input focus.
                        val f = service.findFocus(AccessibilityNodeInfo.FOCUS_INPUT)
                            ?: throw IllegalStateException("no field has input focus")
                        if (f.packageName?.toString() == AccessibilityTreeReader.OWN_PACKAGE) throw IllegalStateException("no field has input focus")
                        done(f.performAction(AccessibilityAction.ACTION_IME_ENTER.id))
                    }
                    else -> {
                        val g = try { GlobalAction.valueOf(action.uppercase()) } catch (_: IllegalArgumentException) {
                            throw IllegalArgumentException("unknown global action $action")
                        }
                        done(c.globalAction(g))
                    }
                }
                "scroll" -> done(c.scroll(if (a.has("id")) node(a) else null, a.getString("direction")))
                "launch" -> done(c.launchApp(a.getString("package"), a.optBoolean("fresh", false)))
                "open_uri" -> done(c.openUri(a.getString("uri")))
                "apps" -> JSONObject().put("apps", JSONArray(c.installedApps().map {
                    JSONObject().put("package", it.packageName).put("label", it.label)
                }))
                "settle" -> {
                    val kind = when (a.optString("kind", "action")) {
                        "app" -> SettleKind.APP
                        "link" -> SettleKind.LINK
                        else -> SettleKind.ACTION
                    }
                    JSONObject().put("how", c.settleAfterAction(null, kind))
                }
                else -> throw IllegalArgumentException("unknown method $method")
            }
        }
    }

    /**
     * Sets a field to [change] of the text it holds now. The text comes from the live node, whole: `observe` cuts it
     * at [MAX_TEXT] and the core drops the spaces round it. [secret] is the new text of a password field, whose
     * present text nobody can read. "changed" tells that the field was seen to take it.
     */
    private suspend fun edit(
        c: DeviceController, service: PhoneUseAccessibilityService, node: UiNode, secret: () -> String, change: (String) -> String,
    ): JSONObject {
        val live = AccessibilityTreeReader(service).resolve(node) ?: throw IllegalStateException("stale: node gone")
        live.refresh()
        val old = if (live.isShowingHintText) "" else live.text?.toString().orEmpty()
        // Android hands out at most this much of a text: setting the field from it would cut the rest off.
        if (old.length >= WHOLE_TEXT) throw IllegalStateException("the field holds too much text to edit it at its end")
        val new = if (live.isPassword) secret() else change(old)
        actingAt(node)
        val ok = c.setText(node, new)
        val changed = ok && !live.isPassword && new != old && live.refresh() && live.text?.toString().orEmpty() == new
        return done(ok).put("changed", changed)
    }

    private fun done(ok: Boolean) = JSONObject().put("done", ok)

    /**
     * The step that [method] with [argsJson] is about to run, in the words of the core's progress lines
     * (`click "Dark theme"`, `open Clock`, `key back`), so the pill can name it before the screen reacts. Null for
     * calls that change nothing, and when the handle is stale.
     */
    fun describe(method: String, argsJson: String): String? = runCatching {
        val a = JSONObject(argsJson.ifEmpty { "{}" })
        fun name(): String {
            val n = synchronized(this) { nodes.getOrNull(a.optInt("id", -1)) }
            val label = (n?.text?.takeIf { it.isNotBlank() } ?: n?.contentDescription?.takeIf { it.isNotBlank() } ?: n?.hint)?.lineSequence()?.firstOrNull()?.trim()
            return if (label.isNullOrEmpty()) "" else " \"$label\""
        }
        when (method) {
            "click" -> (if (a.optBoolean("long", false)) "longclick" else "click") + name()
            "set_text", "append_text" -> "set_value" + name()
            "focus" -> "focus" + name()
            "scroll" -> "key page" + a.optString("direction")
            "global" -> "key " + a.optString("action")
            "launch" -> {
                val pm = PhoneUseAccessibilityService.instance?.packageManager
                val label = pm?.let { m -> runCatching { m.getApplicationLabel(m.getApplicationInfo(a.getString("package"), 0)).toString() }.getOrNull() }
                "open " + (label ?: "")
            }
            else -> null
        }
    }.getOrNull()

    /** What a control acts on: [name] of the thing, more of its row in [detail], the control's [bounds], the [app]. */
    data class Subject(val name: String, val detail: String, val bounds: com.phoneuse.screen.Bounds, val app: String)

    /**
     * Finds what the control called [label] belongs to in the last read of the screen, so a question about a risky
     * tap can name the thing and not only the button: for "Delete" in a timer's card, the timer's label and time.
     * It looks at the smallest group round the control that holds other, non-button text and is not most of the
     * screen, and takes only text in the same row as the control (never a heading or a neighbouring line: no guessed
     * names). Null when the control is not on the last read; [Subject.name] is empty when nothing names the thing.
     */
    fun subject(label: String): Subject? = runCatching {
        val all = synchronized(this) { nodes }
        fun labelOf(n: UiNode) = (n.text?.takeIf { it.isNotBlank() } ?: n.contentDescription)?.lineSequence()?.firstOrNull()?.trim().orEmpty()
        val want = label.trim()
        // The node the core is about to act on. Without it, only a label that is on the screen once: a question that
        // names the wrong row is worse than one that names none.
        val named = all.filter { labelOf(it).equals(want, true) }
        val t = synchronized(this) { aimed?.takeIf { a -> all.any { it === a } } }
            ?: named.filter { it.clickable }.ifEmpty { named }.singleOrNull() ?: return null
        val service = PhoneUseAccessibilityService.instance
        val app = service?.let { s ->
            val pkg = AccessibilityTreeReader(s).resolve(t)?.packageName?.toString()
            pkg?.let { runCatching { s.packageManager.getApplicationLabel(s.packageManager.getApplicationInfo(it, 0)).toString() }.getOrNull() }
        }.orEmpty()
        val screenH = service?.resources?.displayMetrics?.heightPixels ?: 2400
        val sameWindow = all.filter { it.windowId == t.windowId }
        fun under(n: UiNode, root: List<Int>) = n.path.size >= root.size && n.path.subList(0, root.size) == root
        fun isButton(n: UiNode) = n.clickable || n.checkable || n.editable || n.className?.endsWith("Button") == true ||
            sameWindow.any { it.clickable && it.path.size < n.path.size && under(n, it.path) && (it.bounds.bottom - it.bounds.top) < screenH / 8 && it.children.size <= 2 }
        var words = emptyList<String>()
        val tb = t.bounds
        // First plain text only; then also text that can be tapped itself (a timer's label opens its editor).
        search@ for (strict in listOf(true, false)) for (depth in t.path.size - 1 downTo 0) {
            val root = t.path.subList(0, depth)
            val group = sameWindow.firstOrNull { it.path == root } ?: continue
            if ((group.bounds.bottom - group.bounds.top) > screenH * 3 / 4) break
            words = sameWindow.asSequence()
                // Only text in the control's own row: a line above or below may be a section heading or another item,
                // and a wrong name in the question is worse than none.
                .filter { it !== t && under(it, root) && !under(it, t.path) && it.visibleToUser && !it.heading }
                .filter { it.bounds.top < tb.bottom && it.bounds.bottom > tb.top }
                .filter { if (strict) !isButton(it) else it.className?.endsWith("Button") != true && !it.checkable && !it.editable && !it.text.isNullOrBlank() }
                .map { labelOf(it).replace(Regex("\\s+"), " ") }
                .filter { it.length in 1..60 && !it.equals(want, true) && it.any { c -> c.isLetterOrDigit() } }
                .distinct().take(2).toList()
            if (words.isNotEmpty()) break@search
        }
        Subject(words.firstOrNull().orEmpty(), words.drop(1).joinToString(" · "), t.uncovered ?: t.bounds, app)
    }.getOrNull()

    /** A message about to be sent: its literal [text], and [to], the name of the open chat ("" when not certain). */
    data class Draft(val text: String, val to: String)

    /**
     * The message about to be sent: the text of the field with the input focus, or in a chat app the only field there
     * is (text can be set without a focus). Read from the screen now, not from the last read, which may be older than
     * the typing. The name is given only where it is certain: in a known chat app, with no second
     * field to type in (such as a list of recipients), when one single text stands in the bar at the top.
     */
    fun draft(): Draft? = runCatching {
        val service = PhoneUseAccessibilityService.instance ?: return null
        fun words(f: AccessibilityNodeInfo?): String? = f
            ?.takeIf { it.packageName?.toString() != AccessibilityTreeReader.OWN_PACKAGE && !it.isPassword && !it.isShowingHintText }
            ?.text?.toString()?.trim()?.ifEmpty { null }
        val focused = words(service.findFocus(AccessibilityNodeInfo.FOCUS_INPUT))
        val root = service.rootInActiveWindow?.takeIf { r -> r.packageName?.toString().orEmpty().let { pkg -> CHATS.any { c -> pkg == c || pkg.startsWith("$c.") } } }
            ?: return focused?.let { Draft(it, "") }
        val barBottom = service.resources.displayMetrics.heightPixels * 13 / 100
        val names = LinkedHashSet<String>()
        val fields = ArrayList<AccessibilityNodeInfo>()
        val r = android.graphics.Rect()
        val queue = ArrayDeque(listOf(root))
        var seen = 0
        while (queue.isNotEmpty() && seen++ < 600) {
            val n = queue.removeFirst()
            if (n.isEditable && n.isVisibleToUser) fields.add(n)
            n.getBoundsInScreen(r)
            val label = n.text?.toString()?.trim().orEmpty()
            if (n.isVisibleToUser && !n.isEditable && r.centerY() < barBottom && label.length in 1..40 && label.any { it.isLetterOrDigit() } &&
                n.className?.endsWith("Button") != true
            ) names.add(label)
            for (i in 0 until n.childCount) n.getChild(i)?.let { queue.add(it) }
        }
        val only = fields.singleOrNull()?.takeIf { queue.isEmpty() }
        (focused ?: words(only))?.let { Draft(it, if (only != null) names.singleOrNull().orEmpty() else "") }
    }.getOrNull()

    /** Tells the overlay where the agent is about to act, for the tap mark. */
    private fun actingAt(node: UiNode) {
        val b = node.uncovered ?: node.bounds
        if (b.isEmpty || UiBus.current is UiState.Hidden) return
        UiBus.publish(UiState.ActingAt(b.left, b.top, b.right, b.bottom))
        // The mark lands just before the input, so the eye is already there when the screen reacts.
        runCatching { Thread.sleep(MARK_LEAD_MS) }
    }

    private fun node(a: JSONObject): UiNode {
        if (a.getLong("gen") != gen) throw IllegalStateException("stale: the screen was read again since this handle")
        return nodes.getOrNull(a.getInt("id")) ?: throw IllegalStateException("stale: unknown node")
    }

    /** The whole read as a flat, depth-first list. Pruning and wording for the model happen in the Rust core. */
    private fun observe(snap: ScreenSnapshot): JSONObject {
        val flat = ArrayList<UiNode>()
        val out = JSONArray()
        fun walk(n: UiNode, depth: Int, system: Boolean) {
            if (!n.covered) {
                val o = JSONObject().put("id", flat.size).put("depth", depth).put("window", n.windowId)
                    .put("path", n.path.joinToString("."))
                n.className?.let { o.put("class", it) }
                if (!n.showingHint) n.text?.takeIf { it.isNotEmpty() }?.let { o.put("text", it.take(MAX_TEXT)) }
                n.contentDescription?.takeIf { it.isNotEmpty() }?.let { o.put("desc", it.take(MAX_TEXT)) }
                (n.hint ?: n.text.takeIf { n.showingHint })?.takeIf { it.isNotEmpty() }?.let { o.put("hint", it.take(MAX_TEXT)) }
                n.viewId?.let { o.put("view_id", it) }
                o.put("bounds", JSONArray(listOf(n.bounds.left, n.bounds.top, n.bounds.right, n.bounds.bottom)))
                val flags = JSONArray()
                if (system) flags.put("system")
                if (n.clickable) flags.put("clickable")
                if (n.longClickable) flags.put("long_clickable")
                if (n.editable) flags.put("editable")
                if (n.scrollable) flags.put("scrollable")
                if (n.checkable) flags.put("checkable")
                if (n.checked) flags.put("checked")
                if (!n.enabled) flags.put("disabled")
                if (n.focused) flags.put("focused")
                if (n.selected) flags.put("selected")
                if (n.password) flags.put("password")
                if (n.moreAfter) flags.put("more_after")
                if (n.moreBefore) flags.put("more_before")
                if (!n.visibleToUser) flags.put("hidden")
                if (n.heading) flags.put("heading")
                if (n.hasRange) flags.put("range")
                o.put("flags", flags)
                flat.add(n)
                out.put(o)
            }
            for (child in n.children) walk(child, depth + 1, system)
        }
        for (root in snap.roots) walk(root, 0, root.windowId in snap.systemWindowIds)
        gen += 1
        nodes = flat
        return JSONObject()
            .put("gen", gen)
            .put("app", snap.packageName ?: JSONObject.NULL)
            .put("keyboard", snap.keyboardVisible)
            .put("truncated", snap.truncated)
            .put("own_app_in_front", snap.ownAppInFront)
            .put("active_is_system", snap.activeIsSystem)
            .put("size", JSONArray(listOf(snap.displayWidth, snap.displayHeight)))
            .put("nodes", out)
    }

    companion object {
        /** Chat apps whose open conversation is named in the bar at the top. */
        private val CHATS = listOf(
            "com.google.android.apps.messaging", "com.android.messaging", "org.telegram", "com.whatsapp",
            "org.thoughtcrime.securesms", "com.facebook.orca",
        )

        private const val MAX_TEXT = 400

        /** The most text an accessibility node carries (TextUtils.PARCEL_SAFE_TEXT_LENGTH). */
        private const val WHOLE_TEXT = 100_000

        /** How long a tap mark shows before the input it announces. */
        private const val MARK_LEAD_MS = 80L

        /** One dispatcher for the whole process, so both transports share node handles. */
        val shared: AndroidHost by lazy { AndroidHost() }

        fun message(e: Exception): String = when (e) {
            is ServiceUnavailableException -> "accessibility service is off"
            else -> e.message ?: e.toString()
        }
    }
}
