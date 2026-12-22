package dev.parachute.android

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.util.Log

/**
 * The foreground service that is up while a task runs. It keeps the process in the foreground when the user is
 * in another app and carries the notification with the Stop action. The task itself runs in [TaskRunner].
 */
class AgentService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    /** True when this run holds the session's notification instead of its own. */
    private var shared = false

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            dev.parachute.android.assist.PlanCheck.answer(false) // A waiting plan is refused by Stop too.
            TaskRunner.stop()
            return START_NOT_STICKY
        }
        // Every start must reach startForeground, also one that is about to stop.
        try {
            val type = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE else 0
            // With the assistant session open there is one notification: the session's, which mirrors the pill.
            val session = dev.parachute.android.assist.AssistantService.sharedNotification()
            shared = session != null
            if (session != null) startForeground(session.first, session.second, type)
            else startForeground(RUNNING_ID, running(this, "Starting…"), type)
        } catch (e: Exception) {
            Log.w(TAG, "foreground refused: ${e.javaClass.simpleName}")
        }
        live = this
        if (!TaskRunner.running) end()
        return START_NOT_STICKY
    }

    private fun end() {
        live = null
        // The session's notification stays with the session; closed meanwhile, nobody else would take it away.
        val keep = shared && dev.parachute.android.assist.AssistantService.isOpen
        stopForeground(if (keep) STOP_FOREGROUND_DETACH else STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    override fun onDestroy() {
        if (live === this) live = null
        super.onDestroy()
    }

    companion object {
        private const val TAG = "ParachuteService"
        private const val CHANNEL = "task"
        private const val RUNNING_ID = 1
        private const val RESULT_ID = 2
        const val ACTION_STOP = "dev.parachute.android.STOP"

        @Volatile private var live: AgentService? = null

        fun start(context: Context) {
            channel(context)
            // The last result would otherwise fold the running notification, and its Stop action, into a group.
            runCatching { manager(context).cancel(RESULT_ID) }
            try {
                context.startForegroundService(Intent(context, AgentService::class.java))
            } catch (e: Exception) {
                // Started from the background without leave to: the task still runs, with the overlay's Stop.
                Log.w(TAG, "service not started: ${e.javaClass.simpleName}")
            }
        }

        /** The latest progress line, shown in the notification. */
        fun update(line: String) {
            val s = live ?: return
            // With the assistant session open, its own notification mirrors the pill; this one stays still.
            // A run that held the session's notification has none of its own to update, also once the session is closed.
            if (s.shared || dev.parachute.android.assist.AssistantService.isOpen) return
            runCatching { manager(s).notify(RUNNING_ID, running(s, line)) }
        }

        /** Ends the service and leaves the result as a normal notification: [title] says how it ended. */
        fun finish(context: Context, title: String, result: String) {
            live?.end()
            runCatching { manager(context).cancel(RUNNING_ID) }
            // The open session's notification already shows the result (one notification, not a log of them).
            if (dev.parachute.android.assist.AssistantService.isOpen) return
            runCatching {
                manager(context).notify(
                    RESULT_ID,
                    Notification.Builder(context, CHANNEL).setSmallIcon(R.drawable.ic_parachute_small).setColor(context.getColor(R.color.primary))
                        .setContentTitle(title).setContentText(result).setStyle(Notification.BigTextStyle().bigText(result))
                        .setContentIntent(open(context)).setAutoCancel(true).build(),
                )
            }
        }

        private fun manager(c: Context) = c.getSystemService(NotificationManager::class.java)

        private fun channel(c: Context) = manager(c).createNotificationChannel(
            NotificationChannel(CHANNEL, "Tasks", NotificationManager.IMPORTANCE_LOW).apply { description = "The running task and its result" },
        )

        private fun open(c: Context): PendingIntent =
            PendingIntent.getActivity(c, 0, Intent(c, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)

        private fun running(c: Context, line: String): Notification {
            val stop = PendingIntent.getService(
                c, 1, Intent(c, AgentService::class.java).setAction(ACTION_STOP), PendingIntent.FLAG_IMMUTABLE,
            )
            return Notification.Builder(c, CHANNEL).setSmallIcon(R.drawable.ic_parachute_small).setColor(c.getColor(R.color.primary))
                .apply { if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE) }
                .setContentTitle("Working").setContentText(line.take(120))
                .setOngoing(true).setOnlyAlertOnce(true).setContentIntent(open(c))
                .addAction(Notification.Action.Builder(null, "Stop", stop).build())
                .build()
        }
    }
}
