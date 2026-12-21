package dev.parachute.android

/** The shared Rust core (libparachute_android.so). One small, batched boundary: JSON strings both ways. */
object Core {
    init { System.loadLibrary("parachute_android") }

    @JvmStatic external fun nativeVersion(): String

    /**
     * Runs one request in the core. Blocks; call it from a worker thread. The core calls back into [host].
     * `{"op":"task","id":7,"task":"...","settings":{...}}` runs the whole agent loop and, besides the device
     * methods, calls `progress {line}` and `approve {what}` on [host].
     */
    @JvmStatic external fun nativeRun(host: Host, requestJson: String): String

    /** Stops task [id] if it is running. Returns at once; the blocked [nativeRun] returns within one step. */
    @JvmStatic external fun nativeCancel(id: Long)
}

/** What the Rust core may ask the platform to do. Called from the thread that called [Core.nativeRun]. */
interface Host {
    fun call(method: String, argsJson: String): String
}
