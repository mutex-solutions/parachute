package dev.parachute.android

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.provider.Settings
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import kotlin.concurrent.thread

/** Setup screen: turn the accessibility service on, and check that the Rust core in the app can read the screen. */
class MainActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val out = TextView(this).apply { text = Core.nativeVersion() }
        val enable = Button(this).apply {
            text = "Enable accessibility service"
            setOnClickListener { startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)) }
        }
        val observe = Button(this).apply {
            text = "Read the screen (through the Rust core)"
            setOnClickListener {
                thread { val r = Core.nativeRun(AndroidHost.shared, """{"op":"tree"}"""); runOnUiThread { out.text = r } }
            }
        }
        setContentView(LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            // Android 15+ draws apps edge to edge; keep the content out from under the bars.
            fitsSystemWindows = true
            addView(enable); addView(observe); addView(out)
        })
    }
}
