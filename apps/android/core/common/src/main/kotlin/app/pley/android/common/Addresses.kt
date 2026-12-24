package app.pley.android.common

import java.net.Inet6Address
import java.net.InetAddress
import java.net.URI
import java.net.URISyntaxException
import java.net.UnknownHostException
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/** Server addresses as the app compares and keeps them. */
object Addresses {
    /** The most other addresses kept for a server (docs/API.md, "The server's other addresses"). */
    const val MAX_KEPT = 16

    /** The networks of the server's other addresses the app knows: others may come later, and are left out. */
    private val NETWORKS = setOf("local", "tailscale")

    /**
     * The origin of [url] as browsers write it (`https://pley.example.com`,
     * `http://nas:7539`): scheme and host in lower case, the port only when
     * it isn't the scheme's own. `null` when [url] has no scheme or host.
     * A server's issuer is its origin, so tokens are matched against this.
     */
    fun origin(url: String): String? {
        val uri = try {
            URI(url)
        } catch (_: URISyntaxException) {
            return null
        }
        val scheme = uri.scheme?.lowercase() ?: return null
        val host = uri.host?.lowercase() ?: return null
        val defaultPort = uri.port == -1 || (scheme == "http" && uri.port == 80) || (scheme == "https" && uri.port == 443)
        return if (defaultPort) "$scheme://$host" else "$scheme://$host:${uri.port}"
    }

    /**
     * Whether [url] is on a Tailscale network: its host in 100.64.0.0/10
     * or fd7a:115c:a1e0::/48, or a name under `ts.net`. Anything else,
     * an address that can't be read included, isn't.
     */
    fun onTailnet(url: String): Boolean {
        val host = try {
            URI(url).host
        } catch (_: URISyntaxException) {
            null
        }?.lowercase() ?: return false
        if (host.startsWith("[")) {
            // A literal, never looked up: its bytes.
            val address = try {
                InetAddress.getByName(host.removePrefix("[").removeSuffix("]"))
            } catch (_: UnknownHostException) {
                return false
            } catch (_: SecurityException) {
                return false
            }
            val b = (address as? Inet6Address)?.address ?: return false
            return TAILNET_V6.indices.all { b[it] == TAILNET_V6[it] }
        }
        val v4 = Regex("""^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$""").find(host)
        if (v4 != null) {
            val parts = v4.groupValues.drop(1).map { it.toInt() }
            return parts.all { it <= 255 } && parts[0] == 100 && parts[1] in 64..127
        }
        return host.endsWith(".ts.net") && host.length > ".ts.net".length
    }

    /**
     * The addresses to keep for the server saved at [saved], from its
     * answer to GET /api/server/addresses: the `url` of each entry whose
     * `network` the app knows, read as an http or https address without
     * user info and kept as its origin, without repeats or [saved] itself,
     * [MAX_KEPT] at most, in the server's order. None from an answer that
     * can't be read.
     */
    fun keep(saved: String, answer: JsonElement?): List<String> {
        val entries = ((answer as? JsonObject)?.get("addresses") as? JsonArray) ?: return emptyList()
        val home = origin(saved) ?: saved
        val kept = LinkedHashSet<String>()
        for (entry in entries) {
            val o = entry as? JsonObject ?: continue
            val url = (o["url"] as? JsonPrimitive)?.takeIf { it.isString }?.content ?: continue
            val network = (o["network"] as? JsonPrimitive)?.takeIf { it.isString }?.content ?: continue
            if (network !in NETWORKS) continue
            val address = originOfAnswer(url) ?: continue
            if (address != home) kept += address
            if (kept.size == MAX_KEPT) break
        }
        return kept.toList()
    }

    /**
     * The order in which to try the server's [kept] addresses once
     * [failed] doesn't answer: those on the other network first, as a home
     * address that doesn't answer usually means the device is away, and a
     * tailnet address that doesn't answer that Tailscale is off on it.
     * Otherwise as they were kept; [failed] itself left out.
     */
    fun tryOrder(failed: String, kept: List<String>): List<String> {
        val from = origin(failed) ?: failed
        val tailnet = onTailnet(from)
        val others = kept.filter { (origin(it) ?: it) != from }
        return others.filter { onTailnet(it) != tailnet } + others.filter { onTailnet(it) == tailnet }
    }

    /**
     * Whether a sign-in may move to [url]: https, or plain http on the home
     * network or the tailnet, as sign-in itself allows (Servers.isLocalHost).
     * The addresses come from the server: one that sign-in would refuse is
     * never tried, and gets nothing, the challenge included.
     */
    fun mayMove(url: String): Boolean {
        val uri = try {
            URI(url)
        } catch (_: URISyntaxException) {
            return false
        }
        val host = uri.host?.takeIf { it.isNotEmpty() } ?: return false
        return when (uri.scheme?.lowercase()) {
            "https" -> true
            "http" -> Servers.isLocalHost(host)
            else -> false
        }
    }

    /** The host of [url], in lower case (an IPv6 literal in brackets); `null` when it has none. */
    fun host(url: String): String? = try {
        URI(url).host?.lowercase()?.takeIf { it.isNotEmpty() }
    } catch (_: URISyntaxException) {
        null
    }

    /** [url] as an origin when it is an absolute http or https address without user info; `null` otherwise. */
    private fun originOfAnswer(url: String): String? {
        val uri = try {
            URI(url)
        } catch (_: URISyntaxException) {
            return null
        }
        val scheme = uri.scheme?.lowercase()
        if (scheme != "http" && scheme != "https") return null
        if (uri.rawUserInfo != null || uri.host.isNullOrEmpty()) return null
        return origin(url)
    }

    /** fd7a:115c:a1e0::/48, Tailscale's IPv6 addresses. */
    private val TAILNET_V6 = byteArrayOf(0xfd.toByte(), 0x7a, 0x11, 0x5c, 0xa1.toByte(), 0xe0.toByte())
}
