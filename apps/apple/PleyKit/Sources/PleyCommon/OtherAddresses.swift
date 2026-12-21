import Foundation
import Network

/// The server's other addresses (docs/API.md, "The server's other
/// addresses"): those on the home network and on the tailnet, which the
/// server tells signed-in apps. When the saved address stops answering,
/// the app tries them, and moves to the first where the server proves it
/// is the one signed in to. The rules every app follows, pinned by
/// packages/tv/test/fixtures/other-addresses.json.
extension Servers {
    /// The most other addresses kept for a server.
    public static let maxOthers = 16

    /// Whether `url` is on a tailnet: a host in 100.64.0.0/10 or
    /// fd7a:115c:a1e0::/48, or a name under `ts.net`.
    public static func onTailnet(_ url: String) -> Bool {
        guard let parts = URLParts(url) else { return false }
        let host = parts.bareHost
        if tailnetName(host) { return true }
        if host.contains(":") {
            guard let v6 = IPv6Address(host) else { return false }
            let b = [UInt8](v6.rawValue)
            return b.count == 16 && b[0] == 0xfd && b[1] == 0x7a && b[2] == 0x11 && b[3] == 0x5c && b[4] == 0xa1
                && b[5] == 0xe0
        }
        // Four dotted numbers only, as `PrivateAddress` reads them.
        guard host.split(separator: ".", omittingEmptySubsequences: false).count == 4,
              let v4 = IPv4Address(host)
        else { return false }
        let b = [UInt8](v4.rawValue)
        return b.count == 4 && b[0] == 100 && b[1] & 0xc0 == 64
    }

    /// The addresses to keep from `/api/server/addresses`' answer, for the
    /// server saved at `saved`: entries with a `url` and a `network` the app
    /// knows (`local`, `tailscale`), each an http or https address without
    /// a user, written as its origin; the saved address and repeats left
    /// out, at most 16, in the server's order. Anything unreadable keeps none.
    public static func keep(saved: String, answer: Data) -> [String] {
        guard let object = (try? JSONSerialization.jsonObject(with: answer)) as? [String: Any],
              let entries = object["addresses"] as? [Any]
        else { return [] }
        let home = Addresses.origin(saved) ?? saved
        var kept: [String] = []
        for entry in entries {
            guard let fields = entry as? [String: Any], let url = fields["url"] as? String,
                  let network = fields["network"] as? String, network == "local" || network == "tailscale",
                  let origin = otherOrigin(url), origin != home, !kept.contains(origin)
            else { continue }
            kept.append(origin)
            if kept.count == maxOthers { break }
        }
        return kept
    }

    /// The order to try `kept` in when `failed` didn't answer: without
    /// `failed`, and those on the same network as it last. A home address
    /// that doesn't answer usually means the device is away from home, and
    /// a tailnet address that Tailscale is off on the device.
    public static func tryOrder(failed: String, kept: [String]) -> [String] {
        let home = Addresses.origin(failed) ?? failed
        let rest = kept.filter { (Addresses.origin($0) ?? $0) != home }
        let tailnet = onTailnet(home)
        return rest.filter { onTailnet($0) != tailnet } + rest.filter { onTailnet($0) == tailnet }
    }

    /// `others` once the server moved from `old` to `new`: `old` first.
    public static func othersAfterMove(_ others: [String], from old: String, to new: String) -> [String] {
        var moved = [old]
        for other in others where other != new && !moved.contains(other) { moved.append(other) }
        return Array(moved.prefix(maxOthers))
    }

    /// A name under `ts.net`, as Tailscale's MagicDNS gives them; `ts.net` itself isn't one.
    static func tailnetName(_ host: String) -> Bool {
        let name = host.lowercased()
        return name.hasSuffix(".ts.net") && name.count > ".ts.net".count
    }

    /// The origin of `url`, an http or https address without a user.
    private static func otherOrigin(_ url: String) -> String? {
        guard let components = URLComponents(string: url), components.user == nil, components.password == nil,
              let parts = URLParts(url), parts.scheme == "http" || parts.scheme == "https"
        else { return nil }
        return parts.origin
    }
}
