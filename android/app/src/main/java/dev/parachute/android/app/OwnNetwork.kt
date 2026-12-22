package dev.parachute.android.app

import android.net.InetAddresses
import java.io.IOException
import java.net.HttpURLConnection
import java.net.Inet6Address
import java.net.InetAddress
import java.net.URL

/**
 * The one way Kotlin code opens an address the user typed (the model list, your own speech server): https anywhere,
 * plain http only to a host on the user's own network. The same rule as `cleartext_allowed` in
 * crates/parachute-android/src/ondevice.rs, which guards the model calls. Android's own cleartext switch cannot name
 * address ranges, so res/xml/network_security_config.xml leaves http open and this is the guard.
 */
object OwnNetwork {
    class PublicHttp : IOException("plain http is only allowed on your own network")

    /** Redirects are not followed: a key must reach only the address that was typed. */
    fun open(address: String): HttpURLConnection {
        val url = URL(address)
        val ok = url.userInfo == null && (url.protocol == "https" || url.protocol == "http" && own(url.host))
        if (!ok) throw PublicHttp()
        return (url.openConnection() as HttpURLConnection).apply { instanceFollowRedirects = false }
    }

    fun own(hostName: String): Boolean {
        val host = hostName.lowercase().removePrefix("[").removeSuffix("]")
        if (InetAddresses.isNumericAddress(host)) return ownIp(InetAddresses.parseNumericAddress(host))
        // A bare name must start with a letter: "134744072" is another way to write 8.8.8.8.
        return host == "localhost" || ('.' !in host && host.firstOrNull()?.isLetter() == true) ||
            listOf(".local", ".lan", ".internal", ".home.arpa", ".ts.net").any { host.endsWith(it) }
    }

    private fun ownIp(ip: InetAddress): Boolean {
        if (ip.isLoopbackAddress || ip.isLinkLocalAddress) return true
        val b = ip.address.map { it.toInt() and 0xff }
        return if (ip is Inet6Address) b[0] and 0xfe == 0xfc else ip.isSiteLocalAddress || (b[0] == 100 && b[1] in 64..127)
    }
}
