package dev.parachute.android.assist

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import com.phoneuse.service.PhoneUseAccessibilityService
import dev.parachute.android.MainActivity
import dev.parachute.android.SettingsStore

/** The one way every entry point opens the assistant, and the checks they share. */
object Entry {
    const val EXTRA_SOURCE = "source"

    /** True when the assistant can open right away: accessibility on (the pill is its window), model set, microphone allowed. */
    fun ready(context: Context): Boolean =
        PhoneUseAccessibilityService.instance != null && SettingsStore(context).load().ready &&
            context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

    fun intent(context: Context, source: String): Intent =
        Intent(context, TalkActivity::class.java).putExtra(EXTRA_SOURCE, source)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_NO_ANIMATION)
}

/**
 * An activity with nothing on screen. The Quick Settings tile, the launcher shortcut and the assist intents land
 * here: being an activity, it may ask for the microphone and start the foreground service, then it finishes at
 * once and the app the user was in is back in front with the pill over it. If the setup is incomplete it opens
 * the app instead, which shows what is missing.
 */
class TalkActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val source = intent?.getStringExtra(Entry.EXTRA_SOURCE) ?: intent?.action?.substringAfterLast('.')?.lowercase() ?: "shortcut"
        val settings = SettingsStore(this).load()
        when {
            PhoneUseAccessibilityService.instance == null || !settings.ready -> {
                startActivity(Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                finish()
            }
            // A test file needs no microphone.
            AssistantService.testAudio == null && checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED ->
                requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 1)
            else -> go(source)
        }
    }

    /** One instance: a second opening while the permission question is still up lands here. */
    override fun onNewIntent(intent: Intent?) {
        super.onNewIntent(intent)
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) go("again")
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) go("permission") else finish()
    }

    private fun go(source: String) {
        // Never closes: any app can start this activity. The tile closes the assistant itself.
        AssistantService.open(this, source)
        finish()
        overridePendingTransition(0, 0)
    }
}
