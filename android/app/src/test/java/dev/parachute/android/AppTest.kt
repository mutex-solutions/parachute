package dev.parachute.android

import android.Manifest
import android.app.Application
import android.app.NotificationManager
import android.content.Intent
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.os.Bundle
import android.os.Looper
import android.os.SystemClock
import com.phoneuse.service.PhoneUseAccessibilityService
import dev.parachute.android.assist.AssistantService
import dev.parachute.android.assist.PlanCheck
import dev.parachute.android.ui.UiBus
import dev.parachute.android.ui.UiState
import dev.parachute.android.voice.VoiceInput
import org.json.JSONObject
import org.junit.After
import org.junit.Before
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowNetworkCapabilities
import org.robolectric.shadows.ShadowSpeechRecognizer
import java.security.Security
import java.time.Duration
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * The app's real code on the JVM (Robolectric, Android 14), with a scripted core ([Core] of the tests) and a phone
 * that is set up: a key, a network, the microphone allowed, accessibility on. Time on the main thread moves only by
 * [idle]; worker threads run in real time.
 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
abstract class AppTest {
    protected lateinit var app: Application
    protected lateinit var access: PhoneUseAccessibilityService

    /** The scripted task ends when this opens. */
    @Volatile protected var release = CountDownLatch(1)
    @Volatile protected var script: (Host) -> JSONObject = { release.await(20, TimeUnit.SECONDS); done() }

    /** The tasks that reached the core. */
    protected val started = CopyOnWriteArrayList<String>()

    protected fun done(text: String = "Done.") = JSONObject().put("ok", true).put("user_text", text).put("spoken_text", text)
        .put("outcome", JSONObject().put("ok", true).put("summary", text).put("end", "done"))

    @Before fun setUpPhone() {
        app = RuntimeEnvironment.getApplication()
        Security.removeProvider("AndroidKeyStore")
        Security.addProvider(FakeKeystore())
        FakeKeystore.keys.clear(); FakeKeystore.locked = false; FakeKeystore.broken = false
        shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO)
        val cm = app.getSystemService(ConnectivityManager::class.java)
        val caps = ShadowNetworkCapabilities.newInstance()
        shadowOf(caps).addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
        shadowOf(cm).setNetworkCapabilities(cm.activeNetwork, caps)
        ShadowSpeechRecognizer.setIsOnDeviceRecognitionAvailable(true)
        access = Robolectric.buildService(PhoneUseAccessibilityService::class.java).get()
        accessibility(access)
        Core.cancelled.clear()
        Core.run = { host, request ->
            val q = JSONObject(request)
            when (q.getString("op")) {
                "task" -> { started.add(q.getString("task")); script(host).toString() }
                // The core's own answers for the texts used here.
                "turn" -> if (q.getString("text").endsWith(" and")) """{"ok":true,"sense":"incomplete","max_silence_ms":1600}""" else """{"ok":true,"sense":"complete"}"""
                "question" -> """{"ok":true,"say":"$ASKED","again":"Sorry, I didn't catch that. $ASKED","tap":"$TAP"}"""
                "heard" -> meaning(q)
                else -> """{"ok":true}"""
            }
        }
        // The clock starts again with each test, but the last test's voice would still ring in the room.
        setField(Speaker, "lastSaidEndedAt", 0L)
        VoiceInput.openMic = { RoomMic(roomLevel).also { room.add(it) } }
        settings { it }
        UiBus.addStateListener(pill)
    }

    /** The pill's part for a question: its text fits the card, unless [longText]. */
    protected var longText = false
    private val pill = UiBus.StateListener { s -> if (s is UiState.Approval && !longText) UiBus.readable = s.id }

    protected companion object { const val ASKED = "Delete it?"; const val TAP = "A payment needs a tap on the pill." }

    /** The core calls the risky step a payment. */
    protected var payment = false

    @After fun tearDownPhone() {
        release.countDown()
        PlanCheck.answer(false)
        // Also answers a question still open. A task that outlives its test would make every later test in this
        // process fail (TaskRunner runs one at a time), so it fails here, in the test that left it.
        TaskRunner.stop()
        try {
            until("the task ends") { !TaskRunner.running }
        } finally {
            UiBus.removeStateListener(pill)
            Speaker.stop()
            AssistantService.live?.onDestroy()
            idle(12_000)
            UiBus.publish(UiState.Hidden)
            idle()
        }
    }

    /** What the core makes of the few words the tests say (its own tests hold the rules). */
    private fun meaning(q: JSONObject): String {
        val text = q.optString("text")
        val stops = text == "stop" || text == "wait, stop"
        val answer = if (stops || text == "no") "no" else if (text == "yes") "yes" else "unclear"
        val next = when { q.optString("offer").isEmpty() -> "request"; q.optString("offer") == "retry" -> if (text == "try again") "again" else if (answer != "unclear" && text != "stop" || text == "um") "later" else "request"; text == "stop" -> "stopped"; text == "um" -> "later"; q.optString("offer") == "tell" -> "told"; answer == "yes" -> if (q.optString("offer") == "did_it_work") "fine" else "again"; answer == "no" -> "no"; else -> "request" }
        return JSONObject().put("ok", true).put("answer", answer).put("stop", text == "stop").put("goodbye", text == "that's all").put("stops_work", stops).put("only_answer", text in listOf("yes", "no", "um"))
            .put("next", next).put("task", "${q.optString("task")}\nTHE USER ANSWERED: $text").toString()
    }

    /** A task whose script asks about one risky step; [allowed] gets what the app told the core. */
    protected fun riskyStep(allowed: MutableList<Boolean>) {
        script = { host ->
            val yes = JSONObject(host.call("approve", JSONObject().put("what", "click \"Delete\"").put("payment", payment).toString())).getJSONObject("result").getBoolean("approved")
            allowed.add(yes)
            if (yes) done() else JSONObject().put("ok", true).put("user_text", "I stopped before a step that needs your OK.")
                .put("outcome", JSONObject().put("ok", false).put("end", "refused").put("summary", "stopped before a risky action the user did not approve: click \"Delete\""))
        }
    }

    protected fun accessibility(service: PhoneUseAccessibilityService?) =
        PhoneUseAccessibilityService::class.java.getDeclaredField("instance").apply { isAccessible = true }.set(null, service)

    protected fun offline() = shadowOf(app.getSystemService(ConnectivityManager::class.java)).setActiveNetworkInfo(null)

    protected fun online() = app.getSystemService(ConnectivityManager::class.java).let { cm ->
        @Suppress("DEPRECATION")
        shadowOf(cm).setActiveNetworkInfo(org.robolectric.shadows.ShadowNetworkInfo.newInstance(android.net.NetworkInfo.DetailedState.CONNECTED, ConnectivityManager.TYPE_WIFI, 0, true, android.net.NetworkInfo.State.CONNECTED))
    }

    protected fun settings(change: (AppSettings) -> AppSettings) = SettingsStore(app).save(change(AppSettings(key = "k", model = "m", voiceOut = "off")))

    /** Runs the main thread for [ms] of its own time. */
    protected fun idle(ms: Long = 0) = shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(ms))

    protected fun until(what: String, ok: () -> Boolean) {
        val end = System.nanoTime() + 10_000_000_000
        while (!ok()) {
            idle()
            if (System.nanoTime() > end) throw AssertionError("not in 10 s: $what; pill=${UiBus.current}")
            Thread.sleep(5)
        }
    }

    protected fun session(): AssistantService = Robolectric.buildService(AssistantService::class.java).create().get().also { idle() }

    protected fun send(s: AssistantService, action: String, extras: (Intent) -> Unit = {}) {
        s.onStartCommand(Intent(app, AssistantService::class.java).setAction(action).also(extras), 0, 1)
        idle()
    }

    protected fun type(s: AssistantService, text: String) = send(s, AssistantService.ACTION_TASK) { it.putExtra(AssistantService.EXTRA_TEXT, text) }

    protected fun working(s: AssistantService, text: String) {
        type(s, text)
        until("working") { TaskRunner.running && UiBus.current is UiState.Working && text in started }
    }

    protected fun finishTask() {
        release.countDown()
        until("the task ends") { !TaskRunner.running }
        idle()
        release = CountDownLatch(1)
    }

    /** The answers of the core's `plan` call, as a task whose script asks for one. */
    protected fun planFirst(answers: MutableList<JSONObject> = CopyOnWriteArrayList(), then: (Host) -> Unit = {}) {
        script = { host ->
            answers.add(JSONObject(host.call("plan", """{"summary":"I'll open Settings.","question":"Shall I go ahead?"}""")).getJSONObject("result"))
            then(host)
            release.await(20, TimeUnit.SECONDS)
            done()
        }
    }

    protected fun <T> field(o: Any, name: String): T {
        @Suppress("UNCHECKED_CAST")
        return o.javaClass.getDeclaredField(name).apply { isAccessible = true }.get(o) as T
    }

    protected fun setField(o: Any, name: String, value: Any?) = o.javaClass.getDeclaredField(name).apply { isAccessible = true }.set(o, value)

    protected fun voice(s: AssistantService): VoiceInput = field(s, "voice")
    protected fun mic(s: AssistantService) = voice(s).listening

    /** The recognizer returned [text]; [spokenAt] (uptime ms) is when the words ended. */
    protected fun heard(s: AssistantService, text: String, spokenAt: Long = SystemClock.uptimeMillis()) {
        voice(s).cancel() // As the recognizer does before it hands the words over.
        s.javaClass.getDeclaredMethod("onHeard", String::class.java, VoiceTiming::class.java).apply { isAccessible = true }
            .invoke(s, text, VoiceTiming("test", spokenAt, spokenAt, SystemClock.uptimeMillis()))
        idle()
    }

    protected fun voiceState(s: AssistantService, state: VoiceInput.State, text: String) {
        s.javaClass.getDeclaredMethod("onVoiceState", VoiceInput.State::class.java, String::class.java).apply { isAccessible = true }.invoke(s, state, text)
        idle()
    }

    /** The recognizer that listens now returns [text]. */
    protected fun say(text: String) { spoken(); recognizer().triggerOnResults(words(text)); idle() }

    /** Something was said into the microphone that is open now, as loud as [room]. */
    protected fun spoken() {
        room.lastOrNull()?.let { mic -> until("the microphone is heard") { mic.closed || mic.frames > 12 } }
        recognizer().triggerOnRmsChanged(10f) // What the on-device recognizer always says.
    }

    /** A microphone in a room where everything is as loud as [roomLevel] (2000 is -24 dBFS). */
    protected class RoomMic(private val level: Short) : dev.parachute.android.voice.PcmSource {
        @Volatile var frames = 0
        @Volatile var closed = false
        override fun read(frame: ShortArray): Int { Thread.sleep(1); frame.fill(level); frames++; return frame.size }
        override fun close() { closed = true }
    }
    protected var roomLevel: Short = 2000
    protected val room = CopyOnWriteArrayList<RoomMic>()

    protected fun recognizer(): ShadowSpeechRecognizer = shadowOf(ShadowSpeechRecognizer.getLatestSpeechRecognizer())
    protected fun words(text: String) = Bundle().apply { putStringArrayList(android.speech.SpeechRecognizer.RESULTS_RECOGNITION, arrayListOf(text)) }

    /** The notifications on the shade, by id: 1 a task, 2 a result, 3 the open session. */
    protected fun shade(): Map<Int, String> = shadowOf(app.getSystemService(NotificationManager::class.java)).let { m ->
        listOf(1, 2, 3).mapNotNull { id -> m.getNotification(id)?.let { id to "${it.extras.getCharSequence("android.title")}" } }.toMap()
    }
}
