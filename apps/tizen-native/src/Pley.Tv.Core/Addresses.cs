using System;
using System.Collections.Generic;
using System.Linq;
using System.Text.Json;
using System.Text.RegularExpressions;

namespace Pley.Tv.Core;

/// <summary>
/// Server addresses as people type them and as the app keeps them: the Android app's
/// <c>Servers</c> and <c>Addresses</c>, which the web TV app's <c>auth/addresses.ts</c> answers
/// the same in most cases (packages/tv/test/fixtures/addresses.json).
/// </summary>
public static class Addresses
{
    /// <summary>Pley's web port, for addresses typed without one.</summary>
    public const int DefaultPort = 7539;

    /// <summary>What a TV can't sign in over (the Android app's words).</summary>
    public static string Unencrypted => Strings.T("signin.errors.unencrypted");

    // Digits are spelled [0-9]: .NET's \d takes every script's digits, and `\z` ends the text where JavaScript's `$` does.
    // A user name before the host is passed over, as Java's URI does for the Android app; a host
    // name is ASCII letters, digits, dots and hyphens, so `my_nas` isn't one there either.
    static readonly Regex Absolute = new Regex(
        @"^([a-zA-Z][a-zA-Z0-9+.-]*)://(?:[^/?#@\s\[\]]*@)?(\[[0-9a-fA-F:.]+\]|[a-zA-Z0-9.-]+)(?::([0-9]{1,5}))?(?:[/?#].*)?\z",
        RegexOptions.CultureInvariant);

    static readonly Regex Scheme = new Regex(@"^[a-zA-Z][a-zA-Z0-9+.-]*://", RegexOptions.CultureInvariant);
    static readonly Regex TypedPort = new Regex(@"^[^/]*:[0-9]+\z", RegexOptions.CultureInvariant);
    static readonly Regex Whitespace = new Regex(@"\s", RegexOptions.CultureInvariant);
    static readonly Regex LocalSuffix = new Regex(@"\.(local|lan|home|internal|localdomain|home\.arpa|ts\.net)\z", RegexOptions.CultureInvariant);
    static readonly Regex IPv4 = new Regex(@"^([0-9]+)\.([0-9]+)\.[0-9]+\.[0-9]+\z", RegexOptions.CultureInvariant);
    static readonly Regex UniqueLocal = new Regex(@"^f[cd][0-9a-f]{0,2}:", RegexOptions.CultureInvariant);
    static readonly Regex LinkLocal = new Regex(@"^fe[89ab][0-9a-f]?:", RegexOptions.CultureInvariant);

    sealed class Parsed
    {
        public string Scheme = "";
        public string Host = "";
        public int? Port;
    }

    /// <summary>Scheme, host and port of an absolute http(s) address; null otherwise.</summary>
    static Parsed? Parse(string url)
    {
        var m = Absolute.Match(url.Trim());
        if (!m.Success) return null;
        var scheme = m.Groups[1].Value.ToLowerInvariant();
        if (scheme != "http" && scheme != "https") return null;
        int? port = m.Groups[3].Success ? int.Parse(m.Groups[3].Value) : null;
        if (port != null && (port < 1 || port > 65535)) return null;
        return new Parsed { Scheme = scheme, Host = m.Groups[2].Value.ToLowerInvariant(), Port = port };
    }

    /// <summary>An IPv6 host without its brackets ("[::1]" is "::1").</summary>
    static string Unbracket(string host)
    {
        if (host.StartsWith("[", StringComparison.Ordinal)) host = host.Substring(1);
        return host.EndsWith("]", StringComparison.Ordinal) ? host.Substring(0, host.Length - 1) : host;
    }

    static string Write(Parsed p)
    {
        var defaultPort = p.Port == null || (p.Scheme == "http" && p.Port == 80) || (p.Scheme == "https" && p.Port == 443);
        return defaultPort ? $"{p.Scheme}://{p.Host}" : $"{p.Scheme}://{p.Host}:{p.Port}";
    }

    /// <summary>
    /// The origin of <paramref name="url"/> as browsers write it (<c>https://pley.example.com</c>,
    /// <c>http://nas:7539</c>): scheme and host in lower case, the port only when it isn't the
    /// scheme's own. A server's issuer is its origin, so tokens are matched against this.
    /// </summary>
    public static string? Origin(string url)
    {
        var p = Parse(url);
        return p == null ? null : Write(p);
    }

    /// <summary>
    /// <c>nas</c>, <c>nas:8080</c>, <c>192.168.1.20</c> or <c>https://pley.example.com/</c> as a
    /// server's address; null when it can't be one. Without a scheme it's http, and without a
    /// port Pley's.
    /// </summary>
    public static string? NormalizeServer(string input)
    {
        var text = input.Trim();
        if (text.Length == 0 || Whitespace.IsMatch(text)) return null;
        var hasScheme = Scheme.IsMatch(text);
        var p = Parse(hasScheme ? text : "http://" + text);
        if (p == null) return null;
        if (p.Port == null && !hasScheme) p.Port = DefaultPort;
        return Write(p);
    }

    /// <summary>
    /// Whether <paramref name="host"/> is this device, on its local network (a private address,
    /// a name without dots, <c>.local</c>…) or a Tailscale name: where plain http is how Pley is
    /// reached, and the network itself is trusted.
    /// </summary>
    public static bool IsLocalHost(string host)
    {
        var h = Unbracket(host.ToLowerInvariant());
        if (h == "localhost" || (h.IndexOf('.') < 0 && h.IndexOf(':') < 0)) return true;
        if (LocalSuffix.IsMatch(h)) return true;
        var v4 = IPv4.Match(h);
        if (v4.Success)
        {
            // Numbers too long for an int aren't private addresses, as Number() makes them in JavaScript.
            var a = double.Parse(v4.Groups[1].Value, System.Globalization.CultureInfo.InvariantCulture);
            var b = double.Parse(v4.Groups[2].Value, System.Globalization.CultureInfo.InvariantCulture);
            return a == 10 || a == 127 || (a == 172 && b >= 16 && b <= 31) || (a == 192 && b == 168) || (a == 169 && b == 254) ||
                (a == 100 && b >= 64 && b <= 127);
        }
        return h == "::1" || UniqueLocal.IsMatch(h) || LinkLocal.IsMatch(h);
    }

    /// <summary>
    /// Whether <paramref name="url"/>'s server is on the home network itself (a private address,
    /// a name without dots, <c>.local</c>…), which accepts a connection at once or never: not a
    /// Tailscale address, which may be far away, nor this device (the Android app's
    /// LocalRoute.isHomeHost).
    /// </summary>
    public static bool AtHome(string url)
    {
        var p = Parse(url);
        if (p == null) return false;
        var h = Unbracket(p.Host);
        if (h.Length == 0) return false;
        var literal = h.IndexOf(':') >= 0 || h.All(c => (c >= '0' && c <= '9') || c == '.');
        if (!literal) return h != "localhost" && !h.EndsWith(".ts.net", StringComparison.Ordinal) && IsLocalHost(h);
        if (!System.Net.IPAddress.TryParse(h, out var address) || System.Net.IPAddress.IsLoopback(address)) return false;
        var b = address.GetAddressBytes();
        if (address.AddressFamily == System.Net.Sockets.AddressFamily.InterNetwork)
            return b[0] == 10 || (b[0] == 172 && b[1] >= 16 && b[1] <= 31) || (b[0] == 192 && b[1] == 168) || (b[0] == 169 && b[1] == 254);
        // Link-local (fe80::/10), the old site-local (fec0::/10) and unique local (fc00::/7), as Java reads them.
        return address.IsIPv6LinkLocal || address.IsIPv6SiteLocal || (b[0] & 0xfe) == 0xfc;
    }

    /// <summary>Whether a connection to <paramref name="url"/> would travel unencrypted beyond the local network.</summary>
    public static bool IsUnencrypted(string url)
    {
        var p = Parse(url);
        return p != null && p.Scheme == "http" && !IsLocalHost(p.Host);
    }

    /// <summary>
    /// Whether the server may move to <paramref name="url"/>, one of the addresses it told: an
    /// http or https address, never plain http beyond the home network or the tailnet, where
    /// sign-in itself wouldn't go (<see cref="IsUnencrypted"/>).
    /// </summary>
    public static bool MayMove(string url) => Parse(url) != null && !IsUnencrypted(url);

    /// <summary>The host of an http or https address, in lower case ("nas", "[fd7a::1]"); null otherwise.</summary>
    public static string? Host(string url) => Parse(url)?.Host;

    /// <summary>The address to show for a server: its host and, unless it's Pley's, its port.</summary>
    public static string DisplayAddress(string url)
    {
        var p = Parse(url);
        if (p == null) return url;
        return p.Port == null || (p.Scheme == "http" && p.Port == DefaultPort) ? p.Host : $"{p.Host}:{p.Port}";
    }

    /// <summary>
    /// The addresses to try, in turn, for what someone typed: a name on the internet typed
    /// without <c>http://</c> is tried with https first (Pley behind a proxy with a
    /// certificate), then with plain http on Pley's port. So is a tailnet name (under
    /// <c>ts.net</c>): https is the address Tailscale Serve gives the server.
    /// </summary>
    public static IReadOnlyList<string> Candidates(string input)
    {
        var url = NormalizeServer(input);
        if (url == null) return new string[0];
        var text = input.Trim();
        var typedScheme = Scheme.IsMatch(text);
        var typedPort = TypedPort.IsMatch(text.Split('/')[0]);
        var p = Parse(url)!;
        if (typedScheme || typedPort || (IsLocalHost(p.Host) && !TailnetName(p.Host))) return new[] { url };
        return new[] { $"https://{p.Host}", url };
    }

    /// <summary>The most addresses kept of a server's others (docs/API.md, "The server's other addresses").</summary>
    public const int MostKept = 16;

    /// <summary>A name under <c>ts.net</c>, Tailscale's MagicDNS (<paramref name="host"/> in lower case); not <c>ts.net</c> itself.</summary>
    static bool TailnetName(string host) => host.EndsWith(".ts.net", StringComparison.Ordinal);

    /// <summary>
    /// Whether <paramref name="url"/> is on a tailnet (Tailscale's network): its host is in
    /// 100.64.0.0/10 or fd7a:115c:a1e0::/48, or a name under <c>ts.net</c>. Anything else,
    /// what can't be read among it, is not.
    /// </summary>
    public static bool OnTailnet(string url)
    {
        var p = Parse(url);
        if (p == null) return false;
        var h = Unbracket(p.Host);
        if (TailnetName(h)) return true;
        var literal = h.IndexOf(':') >= 0 || IPv4.IsMatch(h);
        if (!literal || !System.Net.IPAddress.TryParse(h, out var address)) return false;
        var b = address.GetAddressBytes();
        if (address.AddressFamily == System.Net.Sockets.AddressFamily.InterNetwork) return b[0] == 100 && (b[1] & 0xc0) == 64;
        return b.Length == 16 && b[0] == 0xfd && b[1] == 0x7a && b[2] == 0x11 && b[3] == 0x5c && b[4] == 0xa1 && b[5] == 0xe0;
    }

    /// <summary>
    /// The server's other addresses to keep from its answer to <c>/api/server/addresses</c>:
    /// the <c>url</c> of each entry whose <c>network</c> is <c>local</c> or <c>tailscale</c>
    /// (other kinds may come later), an http or https address without a user name, as its
    /// origin; each once, never <paramref name="saved"/>'s own, at most <see cref="MostKept"/>,
    /// in the server's order. An answer that can't be read keeps none.
    /// </summary>
    public static IReadOnlyList<string> Keep(string saved, JsonElement? answer)
    {
        var kept = new List<string>();
        if (answer is not { ValueKind: JsonValueKind.Object } o || !o.TryGetProperty("addresses", out var list) || list.ValueKind != JsonValueKind.Array) return kept;
        var own = Origin(saved);
        foreach (var entry in list.EnumerateArray())
        {
            if (kept.Count == MostKept) break;
            if (entry.ValueKind != JsonValueKind.Object) continue;
            if (!entry.TryGetProperty("network", out var network) || network.ValueKind != JsonValueKind.String || network.GetString() is not ("local" or "tailscale")) continue;
            if (!entry.TryGetProperty("url", out var url) || url.ValueKind != JsonValueKind.String) continue;
            var origin = KeptOrigin(url.GetString()!);
            if (origin != null && origin != own && !kept.Contains(origin)) kept.Add(origin);
        }
        return kept;
    }

    /// <summary>The origin of an address the server gave: absolute http or https, and no user name before its host.</summary>
    static string? KeptOrigin(string url)
    {
        var text = url.Trim();
        var start = text.IndexOf("://", StringComparison.Ordinal);
        if (start < 0) return null;
        var authority = text.Substring(start + 3);
        var end = authority.IndexOfAny(new[] { '/', '?', '#' });
        if ((end < 0 ? authority : authority.Substring(0, end)).IndexOf('@') >= 0) return null;
        return Origin(text);
    }

    /// <summary>
    /// The order to try the server's <paramref name="kept"/> addresses in when
    /// <paramref name="failed"/> doesn't answer: all but it, those on another network first. A
    /// home address that doesn't answer usually means the TV is away, and a tailnet address
    /// that doesn't answer that Tailscale is off; otherwise in the order kept.
    /// </summary>
    public static IReadOnlyList<string> TryOrder(string failed, IReadOnlyList<string> kept)
    {
        var from = Origin(failed) ?? failed;
        var tailnet = OnTailnet(failed);
        var others = kept.Where(k => (Origin(k) ?? k) != from).ToList();
        return others.Where(k => OnTailnet(k) != tailnet).Concat(others.Where(k => OnTailnet(k) == tailnet)).ToList();
    }
}
