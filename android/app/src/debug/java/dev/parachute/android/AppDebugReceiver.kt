package dev.parachute.android

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.util.Log
import dev.parachute.android.assist.PlanCheck
import dev.parachute.android.ui.UiAction
import dev.parachute.android.ui.UiBus
import kotlin.concurrent.thread

/**
 * Debug builds only: test hooks of the app shell, next to [DebugReceiver] and behind the same DUMP permission.
 *
 *   adb shell am broadcast -n dev.parachute.android/.AppDebugReceiver -a dev.parachute.android.debug.ACT --es action Dismiss
 *       what the pill's buttons do: TapToTalk, Stop, Dismiss, OpenSettings, PlanYes, PlanNo
 *   ... -a dev.parachute.android.debug.PLAN --es summary "..."     show a plan as plan-check mode would; logs the answer
 *   ... -a dev.parachute.android.debug.SCREEN --es name selftest [--ez run true]   (settings: [--es page model|checker|voice|turn|look|calling])
 *       opens a screen: home, welcome, settings, selftest, help (the app must be in front)
 */
class AppDebugReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        when (intent.action?.substringAfterLast('.')) {
            "ACT" -> when (intent.getStringExtra("action")) {
                "TapToTalk" -> UiBus.act(UiAction.TapToTalk)
                "Stop" -> UiBus.act(UiAction.Stop)
                "Dismiss" -> UiBus.act(UiAction.Dismiss)
                "OpenSettings" -> UiBus.act(UiAction.OpenSettings)
                "PlanYes" -> UiBus.act(UiAction.PlanAnswer(true))
                "PlanNo" -> UiBus.act(UiAction.PlanAnswer(false))
            }
            // Words as if the recognizer had just delivered them (for the smart end of turn).
            "HEARD" -> dev.parachute.android.assist.AssistantService.live?.heardForTest(intent.getStringExtra("text") ?: "")
            "PLAN" -> thread {
                val yes = PlanCheck.askBlocking(intent.getStringExtra("summary") ?: "Open Settings and turn on Dark theme.")
                Log.i("ParachuteDebug", "plan answered: $yes")
            }
            "SCREEN" -> {
                val screen = when (intent.getStringExtra("name")) {
                    "welcome" -> OnboardingActivity::class.java
                    "settings" -> SettingsActivity::class.java
                    "selftest" -> SelfTestActivity::class.java
                    "help" -> HelpActivity::class.java
                    else -> MainActivity::class.java
                }
                val from = MainActivity.current ?: return Log.w("ParachuteDebug", "open the app first").let { }
                from.startActivity(Intent(from, screen).putExtra("run", intent.getBooleanExtra("run", false)).putExtra("step", intent.getIntExtra("step", -1)).putExtra("page", intent.getStringExtra("page")))
            }
        }
    }
}
