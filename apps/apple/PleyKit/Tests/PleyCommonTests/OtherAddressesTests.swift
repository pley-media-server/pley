import Foundation
import PleyCommon
import Testing

/// The server's other addresses, as every app keeps and tries them: every
/// case of packages/tv/test/fixtures/other-addresses.json, and the typed
/// addresses' candidates of addresses.json.
@Suite struct OtherAddressesTests {
    private static func fixture(_ name: String) throws -> [String: Any] {
        let url = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
            .appendingPathComponent("packages/tv/test/fixtures/\(name)")
        return try #require(try JSONSerialization.jsonObject(with: Data(contentsOf: url)) as? [String: Any])
    }

    private static func cases(_ name: String, _ section: String) throws -> [[String: Any]] {
        let cases = try #require(try fixture(name)[section] as? [[String: Any]])
        #expect(!cases.isEmpty)
        return cases
    }

    @Test func whichAddressesAreOnTheTailnet() throws {
        for c in try Self.cases("other-addresses.json", "onTailnet") {
            let input = try #require(c["in"] as? String)
            let out = try #require(c["out"] as? Bool)
            #expect(Servers.onTailnet(input) == out, "\(input)")
        }
    }

    @Test func whatTheServerSaysIsKept() throws {
        for c in try Self.cases("other-addresses.json", "keep") {
            let saved = try #require(c["saved"] as? String)
            let out = try #require(c["out"] as? [String])
            // The answer as the server sends it: an object, or anything else.
            let answer = try JSONSerialization.data(withJSONObject: c["answer"] ?? NSNull(),
                                                    options: [.fragmentsAllowed])
            #expect(Servers.keep(saved: saved, answer: answer) == out, "\(String(decoding: answer, as: UTF8.self))")
        }
    }

    @Test func theOtherNetworkIsTriedFirst() throws {
        for c in try Self.cases("other-addresses.json", "tryOrder") {
            let failed = try #require(c["failed"] as? String)
            let kept = try #require(c["kept"] as? [String])
            let out = try #require(c["out"] as? [String])
            #expect(Servers.tryOrder(failed: failed, kept: kept) == out, "\(failed)")
        }
    }

    @Test func aServerNeverMovesToPlainHttpBeyondHomeOrTheTailnet() throws {
        for c in try Self.cases("other-addresses.json", "mayMove") {
            let to = try #require(c["to"] as? String)
            let out = try #require(c["out"] as? Bool)
            #expect(Servers.mayMove(to: to) == out, "\(to)")
        }
    }

    @Test func aServerNeverMovesOntoAnotherServersHost() {
        let failed = "http://192.168.1.20:7539"
        let kept = ["http://10.0.0.5:7539", "http://pley.example.com", "https://nas.tail1234.ts.net",
                    "http://100.101.102.103:7539", "http://[fd7a:115c:a1e0::1]:7539"]
        #expect(Servers.moveOrder(failed: failed, kept: kept, elsewhere: []) == [
            "https://nas.tail1234.ts.net", "http://100.101.102.103:7539", "http://[fd7a:115c:a1e0::1]:7539",
            "http://10.0.0.5:7539",
        ])
        // Other servers on the same name with another port and scheme, and
        // on the same IPv6 address written out in full.
        let elsewhere = ["http://NAS.tail1234.ts.net:8096", "http://[fd7a:115c:a1e0:0:0:0:0:1]:7539"]
        #expect(Servers.moveOrder(failed: failed, kept: kept, elsewhere: elsewhere)
            == ["http://100.101.102.103:7539", "http://10.0.0.5:7539"])
    }

    @Test func typedAddressesAreTriedAsEveryAppTriesThem() throws {
        for c in try Self.cases("addresses.json", "candidates") {
            let input = try #require(c["in"] as? String)
            let out = try #require(c["out"] as? [String])
            #expect(Servers.candidates(input) == out, "\(input)")
        }
    }

    @Test func anUnreadableAnswerKeepsNone() {
        #expect(Servers.keep(saved: "http://192.168.1.20:7539", answer: Data()) == [])
        #expect(Servers.keep(saved: "http://192.168.1.20:7539", answer: Data("<html>".utf8)) == [])
    }

    @Test func theAddressMovedFromComesFirst() {
        let others = ["https://nas.tail1234.ts.net", "http://100.101.102.103:7539"]
        #expect(Servers.othersAfterMove(others, from: "http://192.168.1.20:7539", to: "https://nas.tail1234.ts.net")
            == ["http://192.168.1.20:7539", "http://100.101.102.103:7539"])
        let many = (1...20).map { "http://10.0.0.\($0):7539" }
        #expect(Servers.othersAfterMove(many, from: "http://192.168.1.20:7539", to: "http://10.0.0.1:7539").count
            == Servers.maxOthers)
    }

    @Test func aServerSavedBeforeOtherAddressesReadsWithNone() throws {
        let old = #"{"origin":"http://nas:7539","name":"NAS","lastUsed":0}"#
        let read = try JSONDecoder().decode(SavedServer.self, from: Data(old.utf8))
        #expect(read.origin == "http://nas:7539" && read.others.isEmpty)
        let kept = SavedServer(origin: "http://nas:7539", name: "NAS", lastUsed: Date(timeIntervalSince1970: 0),
                               others: ["http://100.101.102.103:7539"])
        #expect(try JSONDecoder().decode(SavedServer.self, from: JSONEncoder().encode(kept)) == kept)
    }
}
