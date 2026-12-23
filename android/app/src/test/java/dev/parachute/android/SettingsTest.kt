package dev.parachute.android

import dev.parachute.android.app.SetupCheck
import dev.parachute.android.app.SetupForm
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

    @Test fun theDefaultModelIsTheNewestOfItsFamily() {
        // Gateways list old models first.
        val claude = listOf("claude-sonnet-4-20250514", "claude-sonnet-4-5-20250929", "claude-sonnet-5-6-thinking", "claude-sonnet-5-6", "claude-sonnet-5-5")
        assertEquals("claude-sonnet-5-6", SetupCheck.pickDefault("", claude))
        assertEquals("claude-sonnet-5-5", SetupCheck.pickDefault("claude-sonnet-5-5", claude))
        val gpt = listOf("gpt-5-2025-08-07", "gpt-5.4-mini", "openai/gpt-5.10", "gpt-5.5")
        assertEquals("openai/gpt-5.10", SetupCheck.pickDefault("", gpt))
    }

    @Test fun aLateAnswerDoesNotCertifyAnotherKey() {
        assertTrue("a test of the saved key counts", testThen {})
        assertFalse(testThen { form -> field<EditText>(form, "key").setText("other-key") })
    }

    /** Presses "Save and test", does [meanwhile] while the model thinks, and saves; true when the key counts as tested. */
    private fun testThen(meanwhile: (SetupForm) -> Unit): Boolean {
        val go = CountDownLatch(1); val answered = CountDownLatch(1); val old = Core.run
        Core.run = { h, r -> if (JSONObject(r).getString("op") == "test_model") { go.await(10, TimeUnit.SECONDS); answered.countDown(); """{"ok":true,"ms":900}""" } else old(h, r) }
        // Nobody listens there: the model list fails at once and nothing leaves this computer.
        settings { it.copy(api = "openai", baseUrl = "http://127.0.0.1:9/v1") }
        val a = page("top").setup().get()
        val form = field<SetupForm>(a, "form")
        form.javaClass.getDeclaredMethod("test").apply { isAccessible = true }.invoke(form)
        meanwhile(form); a.javaClass.getDeclaredMethod("save").apply { isAccessible = true }.invoke(a); idle()
        go.countDown()
        assertTrue("the model was not asked", answered.await(10, TimeUnit.SECONDS))
        repeat(20) { Thread.sleep(100); idle() } // The other checks of the form answer too.
        return SettingsStore(app).modelTested
    }

    @Test fun aKeyThatCouldNotBeSavedIsSaidSo() {
        settings { it.copy(api = "openai", baseUrl = "http://127.0.0.1:9/v1") }
        val c = page("top").setup()
        field<EditText>(field<SetupForm>(c.get(), "form"), "key").setText("new-key")
        FakeKeystore.broken = true
        c.pause()
        FakeKeystore.broken = false
        assertEquals("k", SettingsStore(app).load().key)
        assertTrue(org.robolectric.shadows.ShadowToast.getTextOfLatestToast().orEmpty().contains("not saved"))
    }

    @Test fun reduceMotionStillsTheHomeScreen() {
        settings { it.copy(reduceMotion = true) }
        assertTrue(Kit.reduceMotion(app))
        settings { it.copy(reduceMotion = false) }
        assertFalse(Kit.reduceMotion(app))
    }
}
