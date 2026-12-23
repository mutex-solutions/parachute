package dev.parachute.android.assist

import android.Manifest
import android.app.Activity
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.provider.Settings
import com.phoneuse.service.PhoneUseAccessibilityService
import dev.parachute.android.MainActivity
import dev.parachute.android.PermissionActivity
import dev.parachute.android.SettingsStore

/** The one way every entry point opens the assistant, and the checks they share. */
object Entry {
    const val EXTRA_SOURCE = "source"

    /** True when the assistant can open right away: accessibility on (the pill is its window), model set, microphone allowed. */
    fun ready(context: Context): Boolean =
        PhoneUseAccessibilityService.instance != null && SettingsStore(context).load().ready &&
            context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

    /**
     * Like [ready], but the phone may still be connecting the accessibility service, as it does when the app has just
     * been started. [TalkActivity] waits for that.
     */
    fun setUp(context: Context): Boolean =
        (PhoneUseAccessibilityService.instance != null || switchedOn(context)) && SettingsStore(context).load().ready &&
            context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

    /** True when the accessibility switch is on in the phone's settings, connected or not. */
    fun switchedOn(context: Context): Boolean =
        Settings.Secure.getString(context.contentResolver, Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES).orEmpty().split(':')
            .any { ComponentName.unflattenFromString(it)?.packageName == context.packageName }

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
        begin(source, SystemClock.uptimeMillis() + CONNECT_MS)
    }

    private fun begin(source: String, until: Long) {
        if (isDestroyed) return
        val settings = SettingsStore(this).load()
        when {
            !settings.ready -> {
                startActivity(Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                finish()
            }
            // The app was just started again and the phone has not connected the service yet: a moment, not a missing permission.
            PhoneUseAccessibilityService.instance == null && Entry.switchedOn(this) && SystemClock.uptimeMillis() < until ->
                Handler(Looper.getMainLooper()).postDelayed({ begin(source, until) }, 50)
            // Set up, but the phone turned accessibility off again (an update, a crash): say so over the app in front.
            PhoneUseAccessibilityService.instance == null -> { PermissionActivity.show(this, PermissionActivity.ACCESSIBILITY); finish() }
            // A test file needs no microphone.
            AssistantService.testAudio == null && checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED ->
                requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 1)
            else -> go(source)
        }
    }

    /** One instance: a second opening while the permission question is still up lands here. */
    override fun onNewIntent(intent: Intent?) {
        super.onNewIntent(intent)
        val connected = PhoneUseAccessibilityService.instance != null // Else [begin] is still waiting for it.
        if (connected && checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) go("again")
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (grantResults.firstOrNull() == PackageManager.PERMISSION_GRANTED) go("permission")
        else {
            // Refused, now or earlier: never close in silence.
            if (grantResults.isNotEmpty()) PermissionActivity.show(this, PermissionActivity.MICROPHONE)
            finish()
        }
    }

    private fun go(source: String) {
        // Never closes: any app can start this activity. The tile closes the assistant itself.
        AssistantService.open(this, source)
        finish()
        overridePendingTransition(0, 0)
    }

    private companion object {
        /** How long to wait for the phone to connect the accessibility service. */
        const val CONNECT_MS = 3000L
    }
}
