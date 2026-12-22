package dev.parachute.android

import android.content.Intent
import android.view.View
import android.view.ViewGroup
import android.widget.EditText
import android.widget.TextView
import dev.parachute.android.app.Kit
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.robolectric.Robolectric
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** Keys survive a failing Keystore, and "Works" belongs to what was tested. */
class SettingsTest : AppTest() {
    private fun page(name: String) = Robolectric.buildActivity(SettingsActivity::class.java, Intent(app, SettingsActivity::class.java).putExtra("page", name))

    @Test fun aLockedKeystoreDoesNotCostTheKeys() {
        settings { it.copy(jevKey = "j", elevenKey = "e") }
        FakeKeystore.locked = true
        page("look").setup().pause()
        FakeKeystore.locked = false
        val s = SettingsStore(app).load()
        assertEquals(listOf("k", "j", "e"), listOf(s.key, s.jevKey, s.elevenKey))
    }

    @Test fun aFailingKeystoreDoesNotCrashAPage() {
        val look = page("look").setup()
        FakeKeystore.broken = true
        look.pause()
        FakeKeystore.broken = false
        assertEquals("k", SettingsStore(app).load().key)
    }

    @Test fun aFailingKeystoreKeepsTheOldKey() {
        FakeKeystore.broken = true
        settings { it.copy(key = "new", theme = "dark") }
        FakeKeystore.broken = false
        val s = SettingsStore(app).load()
        assertEquals("k", s.key)
        assertEquals("dark", s.theme)
    }

    @Test fun aClearedKeyIsCleared() {
        settings { it.copy(key = "") }
        assertEquals("", SettingsStore(app).load().key)
    }

    @Test fun aLateAnswerDoesNotCertifyAnotherKey() {
        assertTrue("a test of the saved key counts", testThen {})
        assertFalse(testThen { a -> field<Map<String, EditText>>(a, "fields")["key"]!!.setText("other-key") })
    }

    /** Presses "Save and test", does [meanwhile] while the model thinks, and saves; true when the key counts as tested. */
    private fun testThen(meanwhile: (SettingsActivity) -> Unit): Boolean {
        val go = CountDownLatch(1); val answered = CountDownLatch(1); val old = Core.run
        Core.run = { h, r -> if (JSONObject(r).getString("op") == "test_model") { go.await(10, TimeUnit.SECONDS); answered.countDown(); """{"ok":true,"ms":900}""" } else old(h, r) }
        val a = page("model").setup().get()
        fun call(name: String) = a.javaClass.getDeclaredMethod(name).apply { isAccessible = true }.invoke(a)
        call("test")
        meanwhile(a); call("save"); idle()
        val before = field<Kit.Status>(a, "status").view.visibility
        go.countDown()
        assertTrue("the model was not asked", answered.await(10, TimeUnit.SECONDS))
        Thread.sleep(500); idle()
        if (before == View.GONE) assertEquals("the verdict comes back", View.GONE, field<Kit.Status>(a, "status").view.visibility)
        return SettingsStore(app).modelTested
    }

    @Test fun anotherProviderTakesTheVerdictAway() {
        settings { it.copy(model = "my-own-model") }
        val a = page("model").setup().get()
        val line = field<Kit.Status>(a, "status")
        line.ok("Works · 0.8 s"); idle()
        assertEquals(View.VISIBLE, line.view.visibility)
        find(a.window.decorView) { it is TextView && it.text.toString() == "OpenAI-compatible" }!!.performClick(); idle()
        assertEquals(View.GONE, line.view.visibility)
    }

    @Test fun reduceMotionStillsTheHomeScreen() {
        settings { it.copy(reduceMotion = true) }
        assertTrue(Kit.reduceMotion(app))
        settings { it.copy(reduceMotion = false) }
        assertFalse(Kit.reduceMotion(app))
    }

    private fun find(v: View, ok: (View) -> Boolean): View? =
        if (ok(v)) v else (v as? ViewGroup)?.let { g -> (0 until g.childCount).firstNotNullOfOrNull { find(g.getChildAt(it), ok) } }
}
