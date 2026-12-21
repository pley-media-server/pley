import CryptoKit
import Foundation
import PleyCommon
import PleyModel
import PleyNetwork

/// `paused` and `stopped` reports that couldn't reach the server, kept to
/// send once it answers again, each with its `age_ms` (docs/API.md,
/// "Reporting"): the server then keeps whatever happened to the item since.
///
/// One file per server and profile in `Application Support/Pley`, named by
/// a hash of the two: `late-reports-<sha256>.json`. It holds the item, the
/// position, the duration, the state and when the report was made, never a
/// token or a session. The newest report per item is kept, for at most 100
/// items and 90 days.
public actor LateReports {
    /// One report kept.
    public struct Entry: Codable, Hashable, Sendable {
        public var itemId: Int
        public var positionMs: Int
        public var durationMs: Int?
        public var state: ProgressState
        /// When it was made, unix ms.
        public var madeAt: Int64
    }

    public static let maxItems = 100
    public static let maxAgeMs: Int64 = 90 * 24 * 3600 * 1000

    private let file: URL
    private let clock: any PlayerClock
    private var entries: [Entry]?
    /// A `send` is under way: another one at the same time returns at once,
    /// so no report goes twice.
    private var sending = false

    /// The reports of `origin` and `profileId`, in `directory` (the app's
    /// `Application Support/Pley` by default).
    public init(origin: String, profileId: Int?, directory: URL? = nil, clock: any PlayerClock = SystemPlayerClock()) {
        file = Self.file(origin: origin, profileId: profileId, directory: directory)
        self.clock = clock
    }

    /// The server at `old` moved to `new`, another of its addresses: the
    /// reports of `profileId` kept for it wait for it there, unless some
    /// are kept there already.
    public static func move(from old: String, to new: String, profileId: Int?, directory: URL? = nil) {
        let from = file(origin: old, profileId: profileId, directory: directory)
        let to = file(origin: new, profileId: profileId, directory: directory)
        let fm = FileManager.default
        guard old != new, fm.fileExists(atPath: from.path), !fm.fileExists(atPath: to.path) else { return }
        try? fm.moveItem(at: from, to: to)
    }

    private static func file(origin: String, profileId: Int?, directory: URL?) -> URL {
        let base = directory ?? FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Pley", isDirectory: true)
        return base.appendingPathComponent("late-reports-\(key(origin: origin, profileId: profileId)).json")
    }

    /// The SHA-256 of the server and profile, in hex: the file's name, and
    /// the key of the one queue the app keeps for them.
    public static func key(origin: String, profileId: Int?) -> String {
        SHA256.hash(data: Data("\(origin)\n\(profileId.map(String.init) ?? "")".utf8))
            .map { String(format: "%02x", $0) }.joined()
    }

    /// The reports kept, oldest first.
    public func pending() -> [Entry] { load() }

    /// Keeps `report` of `itemId` to send later, made now.
    public func keep(itemId: Int, _ report: ProgressReport) {
        var all = load().filter { $0.itemId != itemId }
        all.append(Entry(itemId: itemId, positionMs: report.positionMs, durationMs: report.durationMs,
                         state: report.state, madeAt: Int64(clock.wall().timeIntervalSince1970 * 1000)))
        if all.count > Self.maxItems { all.removeFirst(all.count - Self.maxItems) }
        save(all)
    }

    /// Sends what is kept, oldest first, without a session and with its
    /// age. A report the server answered (2xx, or a 4xx refusal) is done;
    /// one that can't reach it stays, with the rest after it.
    /// One send at a time: a second while one runs returns at once (the
    /// first sends what is kept). A report kept meanwhile stays for the next.
    public func send(using api: PleyAPI) async {
        guard !sending, !load().isEmpty else { return }
        sending = true
        defer { sending = false }
        var sent: [Entry] = []
        for entry in load() {
            let age = max(Int64(clock.wall().timeIntervalSince1970 * 1000) - entry.madeAt, 0)
            let report = ProgressReport(positionMs: entry.positionMs, durationMs: entry.durationMs, state: entry.state,
                                        ageMs: Int(age))
            do {
                try await api.reportProgress(itemId: entry.itemId, report)
            } catch let error where !Self.answered(error) {
                break
            } catch {}
            sent.append(entry)
        }
        // The actor runs `keep` between the reports: only what went is taken out.
        let left = load().filter { !sent.contains($0) }
        save(left)
        Log.player.info("late reports sent; \(left.count, privacy: .public) left")
    }

    /// Whether `error` means the server wasn't reached (as opposed to an answer).
    public static func unreachable(_ error: any Error) -> Bool {
        switch error as? PleyError {
        case .offline, .timedOut, .unreachable, .localNetworkBlocked: true
        default: false
        }
    }

    /// Whether the server answered with 2xx or a 4xx refusal: the report is done with.
    static func answered(_ error: any Error) -> Bool {
        switch error as? PleyError {
        case .api(let status, _, _), .unreadable(let status): (400..<500).contains(status)
        case .sessionStopped, .insufficientScope: true
        default: false
        }
    }

    private func load() -> [Entry] {
        if let entries { return entries }
        let now = Int64(clock.wall().timeIntervalSince1970 * 1000)
        let read = (try? Data(contentsOf: file)).flatMap { try? JSONDecoder().decode([Entry].self, from: $0) } ?? []
        let fresh = read.filter { now - $0.madeAt <= Self.maxAgeMs }.sorted { $0.madeAt < $1.madeAt }
        entries = fresh
        return fresh
    }

    private func save(_ all: [Entry]) {
        entries = all
        do {
            if all.isEmpty {
                try? FileManager.default.removeItem(at: file)
                return
            }
            try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try JSONEncoder().encode(all).write(to: file, options: [.atomic])
        } catch {
            Log.player.error("late reports couldn't be kept")
        }
    }
}
