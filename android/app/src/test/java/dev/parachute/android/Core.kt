package dev.parachute.android

import java.util.concurrent.CopyOnWriteArrayList

/** Stands in for the Rust core on the JVM: this class is found before the app's own, which would load the .so. */
object Core {
    @Volatile var run: (Host, String) -> String = { _, _ -> """{"ok":false,"error":"no script"}""" }
    @Volatile var version: () -> String = { "parachute-android test" }
    val cancelled = CopyOnWriteArrayList<Long>()

    @JvmStatic fun nativeVersion(): String = version()
    @JvmStatic fun nativeRun(host: Host, requestJson: String): String = run(host, requestJson)
    @JvmStatic fun nativeCancel(id: Long) { cancelled.add(id) }
}
