package com.phoneuse.service

import com.phoneuse.screen.Bounds
import com.phoneuse.screen.UiNode
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Test

/** What is typed in a password field never leaves the read of the screen, whether or not the field can be edited. */
class PasswordTextTest {
    private val secret = "hunter2-marker"

    private fun node(password: Boolean, editable: Boolean = false, desc: String? = null, showingHint: Boolean = false) = UiNode(
        windowId = 1, path = listOf(0), className = "android.widget.TextView", text = secret, contentDescription = desc,
        hint = "Password", viewId = null, bounds = Bounds(0, 0, 10, 10), editable = editable, password = password, showingHint = showingHint,
    )

    @Test fun passwordTextIsDropped() {
        for (editable in listOf(true, false)) for (desc in listOf(null, secret, " $secret ")) {
            val n = node(password = true, editable = editable, desc = desc).withoutPasswordText()
            assertNull(n.text)
            assertFalse(n.toString().contains(secret))
            assertEquals("Password", n.hint)
        }
    }

    @Test fun aLabelAndAShownHintStay() {
        assertEquals("Wi-Fi password", node(password = true, desc = "Wi-Fi password").withoutPasswordText().contentDescription)
        assertEquals(secret, node(password = true, showingHint = true).withoutPasswordText().text)
    }

    @Test fun otherNodesAreUntouched() = node(password = false, desc = secret).let { assertEquals(it, it.withoutPasswordText()) }
}
