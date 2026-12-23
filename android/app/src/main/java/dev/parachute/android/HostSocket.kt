package dev.parachute.android

import android.net.LocalServerSocket
import android.net.LocalSocket
import android.net.LocalSocketAddress
import android.os.Process
import android.util.Log
import org.json.JSONObject
import java.io.IOException
import kotlin.concurrent.thread

/**
 * Host mode: the Rust core on a computer reaches [AndroidHost] through
 * `adb forward localfilesystem:SOCKET localabstract:parachute`.
 *
 * Wire format, one JSON object per line:
 *   -> {"id": 7, "method": "click", "args": {"gen": 3, "id": 12}}
 *   <- {"id": 7, "ok": true, "result": {...}}   or   {"id": 7, "ok": false, "error": "why"}
 *
 * Only two peers are let in, by the kernel's peer credentials: adb's shell user (the forwarded connection) and
 * this app itself. Any other app on the phone that connects is closed without an answer. There is no TCP port, on the phone or on the computer.
 */
class HostSocket(private val host: AndroidHost) {
    @Volatile private var server: LocalServerSocket? = null
    @Volatile private var closed = false

    /** The open connections: they end with the service, not only the listening socket. */
    private val clients = java.util.concurrent.ConcurrentHashMap.newKeySet<LocalSocket>()

    fun start() {
        thread(name = "parachute-host-accept", isDaemon = true) {
            val s = try {
                LocalServerSocket(NAME)
            } catch (e: IOException) {
                Log.w(TAG, "cannot listen on localabstract:$NAME: $e")
                return@thread
            }
            server = s
            if (closed) { s.close(); return@thread }
            while (!closed) {
                val client = try { s.accept() } catch (_: IOException) { break }
                clients.add(client)
                if (closed) { client.close(); break }
                thread(name = "parachute-host-client", isDaemon = true) { serve(client) }
            }
            try { s.close() } catch (_: IOException) {}
        }
    }

    fun stop() {
        closed = true
        // accept() does not return when the server socket is closed from another thread; wake it with a connection.
        try { LocalSocket().use { it.connect(LocalSocketAddress(NAME)) } } catch (_: IOException) {}
        try { server?.close() } catch (_: IOException) {}
        for (c in clients) {
            // shutdown wakes the thread that waits for the next line; close alone does not.
            runCatching { c.shutdownInput() }
            runCatching { c.close() }
        }
    }

    private fun serve(client: LocalSocket) {
        try {
            client.use { c ->
                val uid = c.peerCredentials.uid
                if (uid != SHELL_UID && uid != Process.myUid()) {
                    Log.w(TAG, "refused a connection from uid $uid")
                    return
                }
                val reader = c.inputStream.bufferedReader(Charsets.UTF_8)
                val out = c.outputStream
                while (true) {
                    val line = reader.readLine() ?: break
                    if (line.isBlank()) continue
                    out.write((answer(line) + "\n").toByteArray(Charsets.UTF_8))
                    out.flush()
                }
            }
        } catch (_: IOException) {
            // The computer went away; nothing to clean up.
        } finally {
            clients.remove(client)
        }
    }

    /** Runs on the client's own thread, never the main thread. */
    private fun answer(line: String): String {
        val reply = JSONObject()
        try {
            val req = JSONObject(line)
            reply.put("id", req.opt("id") ?: JSONObject.NULL)
            val result = host.invoke(req.getString("method"), req.optJSONObject("args") ?: JSONObject())
            reply.put("ok", true).put("result", result)
        } catch (e: Exception) {
            reply.put("ok", false).put("error", AndroidHost.message(e))
            reply.remove("result")
        }
        return reply.toString()
    }

    companion object {
        const val NAME = "parachute"
        private const val TAG = "ParachuteHost"
        private const val SHELL_UID = 2000
    }
}
