import AVFoundation
import Foundation
import os
import PleyData
import PleyModel
import PleyNetwork
@testable import PleyPlayer
import PleyTesting
import Testing

/// A live engine that does what the test says.
@MainActor
final class FakeLiveEngine: LiveEngine {
    let events: AsyncStream<LiveEngineEvent>
    private let continuation: AsyncStream<LiveEngineEvent>.Continuation
    private(set) var loads: [URL] = []
    private(set) var plays = 0
    private(set) var stops = 0
    private(set) var closed = false
    var video = true
    var arrived = LiveArrival()

    init() {
        (events, continuation) = AsyncStream.makeStream(of: LiveEngineEvent.self)
    }

    func load(url: URL) { loads.append(url) }
    func stop() { stops += 1 }
    func play() { plays += 1 }
    func hasVideo() -> Bool { video }
    func arrival() -> LiveArrival { arrived }

    func close() {
        closed = true
        continuation.finish()
    }

    func send(_ event: LiveEngineEvent) { continuation.yield(event) }
}

/// A clock whose short sleeps end at once: the stall and sound-only waits
/// pass straight away. The time a channel has to start passes as the test
/// says.
final class LiveClock: PlayerClock, @unchecked Sendable {
    // Unchecked Sendable: the time and the waits are behind the lock.
    private let state = OSAllocatedUnfairLock(initialState: (time: Int64(0), waits: Set<UUID>()))

    /// Whether a channel's start is being watched.
    var watching: Bool { state.withLock { !$0.waits.isEmpty } }

    func pass(ms: Int64) { state.withLock { $0.time += ms } }

    func now() -> Int64 { state.withLock { $0.time } }
    func wall() -> Date { Date() }

    func sleep(ms: Int64) async throws {
        guard ms == 1_000 || ms > 5_000 else { return try await Task.sleep(for: .milliseconds(5)) }
        let wait = UUID()
        let end = state.withLock { s in
            s.waits.insert(wait)
            return s.time + ms
        }
        defer { state.withLock { _ = $0.waits.remove(wait) } }
        try await withTaskCancellationHandler {
            while now() < end { try await Task.sleep(for: .milliseconds(5)) }
        } onCancel: {
            state.withLock { _ = $0.waits.remove(wait) }
        }
    }
}

@MainActor
private func eventually(_ condition: @MainActor () -> Bool) async -> Bool {
    for _ in 0..<500 {
        if condition() { return true }
        try? await Task.sleep(for: .milliseconds(10))
    }
    return condition()
}

@MainActor
@Suite struct AVLiveEngineTests {
    /// The address before is kept as the next one opens, and no longer: AVPlayer's connection goes with it.
    @Test func theConnectionOfTheAddressBeforeIsKept() async throws {
        let engine = AVLiveEngine()
        weak var first: AVAsset?
        for path in ["a", "b", "c"] {
            engine.load(url: try #require(URL(string: "http://127.0.0.1:1/\(path)/index.m3u8")))
            if path == "a" { first = engine.player.currentItem?.asset }
            engine.stop()
            try await Task.sleep(for: .milliseconds(300))
            if path != "c" { #expect(first != nil) }
        }
        #expect(await eventually { first == nil })
        engine.close()
    }

    /// What tells an AVPlayer that has gone still: its first answer took
    /// longer than the target duration, and the next ones bring the same.
    @Test func aPlayerWhosePlaylistCameLateHasReadItAndHasNoMedia() async throws {
        let server = try await fixture()
        defer { server.stop() }
        server.setLivePlaylist("""
            #EXTM3U
            #EXT-X-VERSION:3
            #EXT-X-TARGETDURATION:1
            #EXT-X-MEDIA-SEQUENCE:0
            #EXTINF:1.0,
            s0.ts
            #EXTINF:1.0,
            s1.ts

            """)
        let live = LiveTvRepository(api: api(server))
        let (_, url) = try await live.watch(1, clientId: "apple-test", takeOver: nil, controls: nil, deviceName: nil)
        server.hold(path: FixtureServer.livePlaylists, method: "GET")
        let engine = AVLiveEngine()
        engine.load(url: url)
        #expect(engine.arrival() == LiveArrival())
        #expect(await eventually { server.livePlaylistRequests.count == 1 })
        try await Task.sleep(for: .milliseconds(1_500))
        server.release(path: FixtureServer.livePlaylists, method: "GET")
        #expect(await eventually { engine.arrival().listed != nil })
        try await Task.sleep(for: .seconds(3))
        #expect(engine.arrival().listed != nil && !engine.arrival().media)
        engine.close()
    }
}

@MainActor
@Suite struct LivePlaybackTests {
    private func playback(_ server: FixtureServer, engines: [FakeLiveEngine],
                          clock: LiveClock = LiveClock()) -> LivePlayback {
        var made = engines
        return LivePlayback(live: LiveTvRepository(api: api(server)), clientId: "apple-test", clock: clock,
                            engines: { made.removeFirst() })
    }

    /// The trouble `live` ends in, if it does.
    private func trouble(_ live: LivePlayback) async -> LiveTrouble? {
        var found: LiveTrouble?
        _ = await eventually {
            if case .failed(let trouble) = live.state.phase { found = trouble }
            return found != nil
        }
        return found
    }

    /// Long enough for anything that shouldn't happen to have happened.
    private func settle() async throws { try await Task.sleep(for: .milliseconds(150)) }

    @Test func tuningPlaysTheKeyedPlaylistAndZappingLetsTheSessionBeforeGo() async throws {
        let server = try await fixture()
        defer { server.stop() }
        let engine = FakeLiveEngine()
        let live = playback(server, engines: [engine])
        live.tune(1)
        #expect(live.state.phase == .tuning)
        #expect(await eventually { engine.loads.count == 1 })
        #expect(engine.loads[0].path.hasPrefix("/api/live/media/pley_mk_"))
        engine.send(.playing)
        #expect(await eventually { live.state.phase == .playing })
        let first = try #require(live.sessionId)

        live.tune(2)
        #expect(await eventually { engine.loads.count == 2 })
        // The same engine plays on; the first session is left.
        #expect(!engine.closed)
        #expect(await eventually { server.liveSessions[first] == nil })
        #expect(server.liveSessions.values.sorted() == [2])
        let body = try #require(server.liveWatchRequests.last)
        let sent = try #require(try JSONSerialization.jsonObject(with: body) as? [String: Any])
        #expect(sent["client_id"] as? String == "apple-test" && sent["keyed_urls"] as? Bool == true)
        #expect(sent["caps"] == nil)
    }

    @Test func aPauseFromAnywherePlaysOn() async throws {
        let server = try await fixture()
        defer { server.stop() }
        let engine = FakeLiveEngine()
        let live = playback(server, engines: [engine])
        live.tune(1)
        #expect(await eventually { engine.loads.count == 1 })
        engine.send(.playing)
        #expect(await eventually { live.state.phase == .playing })
        engine.send(.paused)
        #expect(await eventually { engine.plays == 1 })
    }

    @Test func aStallShowsAfterAWhileAndSoundOnlyIsSaid() async throws {
        let server = try await fixture()
        defer { server.stop() }
        let engine = FakeLiveEngine()
        engine.video = false
        let live = playback(server, engines: [engine])
        live.tune(1)
        #expect(await eventually { engine.loads.count == 1 })
        engine.send(.playing)
        #expect(await eventually { live.state.audioOnly })
        engine.send(.waiting)
        #expect(await eventually { live.state.buffering })
        engine.send(.playing)
        #expect(await eventually { !live.state.buffering })
        engine.send(.video(true))
        #expect(await eventually { !live.state.audioOnly })
    }

    @Test func everyConnectionInUseCanBeTakenOver() async throws {
        let server = try await fixture()
        defer { server.stop() }
        server.holdLiveConnection(2)
        let engine = FakeLiveEngine()
        let live = playback(server, engines: [engine])
        live.tune(1)
        #expect(await eventually {
            if case .failed(let trouble) = live.state.phase { return trouble.kind == .busy }
            return false
        })
        guard case .failed(let trouble) = live.state.phase else { return }
        #expect(trouble.connections.first?.canTakeOver == true)
        #expect(trouble.connections[0].offersTakeOver && trouble.connections[0].holder == nil)
        #expect(trouble.joinHint == nil)
        #expect(trouble.title(channel: "News") == "All connections are in use")
        live.retry(takeOver: trouble.connections[0].channelId)
        #expect(await eventually { engine.loads.count == 1 })
        #expect(server.liveSessions.values.sorted() == [1])
    }

    @Test func aRecordingsConnectionSaysSoAndIsNeverOffered() async throws {
        let server = try await fixture()
        defer { server.stop() }
        server.holdLiveConnection(2, recording: true)
        let live = playback(server, engines: [FakeLiveEngine()])
        live.tune(1)
        #expect(await eventually {
            if case .failed(let trouble) = live.state.phase { return trouble.kind == .busy }
            return false
        })
        guard case .failed(let trouble) = live.state.phase else { return }
        let connection = try #require(trouble.connections.first)
        #expect(connection.recording && connection.holder == "Recording" && !connection.offersTakeOver)
        #expect(trouble.joinHint
                    == "A channel already being watched can be joined, or try again once one is stopped.")
        // Whatever the server says, a recording's connection isn't offered; another one still is.
        let recorded = BusyConnection(channelId: 2, channelName: "Sport", recording: true, canTakeOver: true)
        let watched = BusyConnection(channelId: 3, channelName: "News", canTakeOver: true)
        let mixed = LiveTrouble(kind: .busy, message: "", connections: [recorded, watched])
        #expect(mixed.connections.map(\.offersTakeOver) == [false, true] && mixed.joinHint == nil)
        // Who watches the channel too, where the server names them.
        let joined = BusyConnection(channelId: 2, channelName: "Sport", watchers: ["anna", "ben"], people: 2,
                                    recording: true)
        #expect(joined.holder == "Recording · anna, ben")
        #expect(recorded.holder == "Recording" && watched.holder == nil)
        #expect(LiveTrouble(kind: .stopped, message: "").joinHint == nil)
    }

    @Test func troubleHasAndroidsKinds() {
        #expect(LiveTrouble.kind(of: 409) == .busy)
        #expect(LiveTrouble.kind(of: 410) == .stopped)
        #expect(LiveTrouble.kind(of: 404) == .missing)
        #expect(LiveTrouble.kind(of: 403) == .notAllowed)
        for status in [502, 503, 504] { #expect(LiveTrouble.kind(of: status) == .unavailable) }
        #expect(LiveTrouble.of(PleyError.offline).kind == .offline)
        #expect(LiveTrouble.of(PleyError.unreachable("x")).kind == .offline)
        #expect(LiveTrouble.of(PleyError.timedOut) == LiveTrouble(kind: .offline, message: "No answer in time."))
        #expect(!LiveTrouble(kind: .missing, message: "").canRetry)
        #expect(LiveTrouble(kind: .unavailable, message: "").title(channel: "BBC One") == "BBC One isn't playing")
        // VoiceOver reads the title alone when there is nothing more to say.
        #expect(LiveTrouble(kind: .other, message: "").spoken(channel: "BBC One") == "BBC One didn't start")
        #expect(LiveTrouble(kind: .unavailable, message: "The provider sent nothing.").spoken(channel: "BBC One")
                    == "BBC One isn't playing. The provider sent nothing.")
    }

    @Test func aMissingChannelIsSaidAndNotRetried() async throws {
        let server = try await fixture()
        defer { server.stop() }
        let live = playback(server, engines: [FakeLiveEngine()])
        live.tune(999)
        #expect(await eventually { live.state.phase != .tuning })
        guard case .failed(let trouble) = live.state.phase else {
            Issue.record("it played")
            return
        }
        #expect(trouble.kind == .missing && !trouble.canRetry)
    }

    @Test func aStreamStoppedAtTheServerSaysWhyAndOneThatBrokeOffTunesAgain() async throws {
        let server = try await fixture()
        defer { server.stop() }
        let engine = FakeLiveEngine()
        let live = playback(server, engines: [engine])
        live.tune(1)
        #expect(await eventually { engine.loads.count == 1 })
        engine.send(.playing)
        #expect(await eventually { live.state.phase == .playing })
        // Broke off: its plan answers, so it tunes again.
        engine.send(.failed(.network(detail: "gone")))
        #expect(await eventually { engine.loads.count == 2 })
        engine.send(.playing)
        #expect(await eventually { live.state.phase == .playing })
        // Stopped at the server: its plan says 410.
        let session = try #require(live.sessionId)
        server.stopLiveSession(session, message: "Someone took this connection")
        engine.send(.failed(.http(status: 410, detail: "gone")))
        #expect(await eventually {
            if case .failed(let trouble) = live.state.phase { return trouble.kind == .stopped }
            return false
        })
        guard case .failed(let trouble) = live.state.phase else { return }
        #expect(trouble.message == "Someone took this connection.")
        #expect(engine.closed)
    }

    @Test func stoppedFromElsewhereItStopsAtOnceAndStaysStopped() async throws {
        let server = try await fixture()
        defer { server.stop() }
        let first = FakeLiveEngine()
        let second = FakeLiveEngine()
        let live = playback(server, engines: [first, second])
        live.tune(1)
        #expect(await eventually { first.loads.count == 1 })
        first.send(.playing)
        #expect(await eventually { live.state.phase == .playing })
        // Another session's stop isn't this one's.
        live.stoppedElsewhere("someone-else", message: nil, byAdmin: false)
        #expect(live.state.phase == .playing)
        let session = try #require(live.sessionId)
        live.stoppedElsewhere(session, message: nil, byAdmin: false)
        #expect(live.state.phase == .failed(LiveTrouble(kind: .stopped, message: "Live TV was stopped from another device.")))
        #expect(first.closed && live.sessionId == nil)
        // Back from the background it stays stopped; Watch again tunes it.
        live.stop()
        live.resume()
        if case .failed(let trouble) = live.state.phase { #expect(trouble.kind == .stopped) } else { Issue.record("not stopped") }
        #expect(second.loads.isEmpty)
        live.retry()
        #expect(await eventually { second.loads.count == 1 })
        live.close()
    }

    @Test func anAdministratorsStopOrATakenConnectionSaysWhy() async throws {
        let server = try await fixture()
        defer { server.stop() }
        let first = FakeLiveEngine()
        let second = FakeLiveEngine()
        let live = playback(server, engines: [first, second])
        live.tune(1)
        #expect(await eventually { first.loads.count == 1 })
        live.stoppedElsewhere(try #require(live.sessionId), message: " Bedtime ", byAdmin: true)
        #expect(live.state.phase == .failed(LiveTrouble(kind: .stopped,
                                                        message: "Live TV was stopped by the server's administrator.\nBedtime.")))
        live.retry()
        #expect(await eventually { second.loads.count == 1 })
        live.takenOver(try #require(live.sessionId), message: "someone else needed the connection")
        #expect(live.state.phase == .failed(LiveTrouble(kind: .stopped, message: "Someone else needed the connection.")))
        #expect(second.closed)
        live.close()
    }

    @Test func aStopHeardWhileTuningEndsItWhenTheAnswerComes() async throws {
        let server = try await fixture()
        defer { server.stop() }
        let first = FakeLiveEngine()
        let second = FakeLiveEngine()
        let live = playback(server, engines: [first, second])
        // The fixture numbers its sessions: the first is 1.
        live.tune(1)
        live.takenOver(String(format: "%032x", 1), message: "")
        #expect(await eventually {
            if case .failed = live.state.phase { return true }
            return false
        })
        #expect(live.state.phase == .failed(LiveTrouble(kind: .stopped, message: "Watching was stopped.")))
        #expect(first.loads.isEmpty && live.sessionId == nil)
        // Another session's stop heard while tuning doesn't touch this one.
        live.retry()
        live.stoppedElsewhere("someone-else", message: nil, byAdmin: false)
        #expect(await eventually { first.loads.count == 1 })
        #expect(live.sessionId == String(format: "%032x", 2))
        live.close()
    }

    @Test func anyFailureStaysAfterTheBackground() async throws {
        let server = try await fixture()
        defer { server.stop() }
        server.refuseLiveWatch(status: 404)
        let live = playback(server, engines: [])
        live.tune(1)
        #expect(await eventually {
            if case .failed = live.state.phase { return true }
            return false
        })
        live.stop()
        live.resume()
        guard case .failed(let trouble) = live.state.phase else {
            Issue.record("tuned again")
            return
        }
        #expect(trouble.kind == .missing)
        live.close()
    }

    @Test func goingToTheBackgroundLetsGoAndComingBackTunesAgain() async throws {
        let server = try await fixture()
        defer { server.stop() }
        let first = FakeLiveEngine()
        let second = FakeLiveEngine()
        let live = playback(server, engines: [first, second])
        live.tune(1)
        #expect(await eventually { first.loads.count == 1 })
        first.send(.playing)
        #expect(await eventually { live.state.phase == .playing })
        live.stop()
        #expect(first.closed && live.engine == nil)
        #expect(live.state == LiveState(channelId: 1))
        #expect(await eventually { server.liveSessions.isEmpty })
        live.resume()
        #expect(await eventually { second.loads.count == 1 })
        #expect(server.liveSessions.values.sorted() == [1])
        live.close()
        #expect(second.closed)
        #expect(await eventually { server.liveSessions.isEmpty })
        live.tune(2)
        #expect(live.state.phase == .idle)
    }

    // MARK: The playlist, asked for before the player opens it

    @Test func thePlayerOpensAChannelOnceItsPlaylistHasCome() async throws {
        let server = try await fixture()
        defer { server.stop() }
        server.hold(path: FixtureServer.livePlaylists, method: "GET")
        let engine = FakeLiveEngine()
        let live = playback(server, engines: [engine])
        live.tune(1)
        #expect(await eventually { server.livePlaylistRequests.count == 1 })
        try await settle()
        #expect(engine.loads.isEmpty && live.state.phase == .tuning)
        server.release(path: FixtureServer.livePlaylists, method: "GET")
        #expect(await eventually { engine.loads.count == 1 })
        #expect(engine.loads.map(\.path) == server.livePlaylistRequests.map(\.path))
        live.close()
    }

    @Test func aPlaylistRefusedSaysWhyAndIsNotTunedAgainByItself() async throws {
        let server = try await fixture()
        defer { server.stop() }
        server.refuseLivePlaylist(status: 503, message: "the provider sent nothing")
        let engine = FakeLiveEngine()
        let live = playback(server, engines: [engine])
        live.tune(1)
        let trouble = await trouble(live)
        #expect(trouble == LiveTrouble(kind: .unavailable, message: "The provider sent nothing."))
        #expect(trouble?.canRetry == true && engine.loads.isEmpty)
        #expect(await eventually { server.liveSessions.isEmpty })
        try await settle()
        #expect(server.liveWatchRequests.count == 1 && server.timesLeft(String(format: "%032x", 1)) == 1)
        // Try again does.
        server.refuseLivePlaylist(status: nil)
        live.retry()
        #expect(await eventually { engine.loads.count == 1 })
        live.close()
    }

    @Test func aServerThatGoesAwayBeforeThePlaylistComesIsSaid() async throws {
        let server = try await fixture()
        let watch = "/api/live/channels/1/watch"
        server.hold(path: watch)
        let engine = FakeLiveEngine()
        let live = playback(server, engines: [engine])
        live.tune(1)
        #expect(await eventually { server.liveSessions.count == 1 })
        server.stop()
        server.release(path: watch)
        let trouble = await trouble(live)
        #expect(trouble?.kind == .offline && trouble?.message.isEmpty == false && engine.loads.isEmpty)
        live.close()
    }

    @Test func aChannelStoppedBeforeItsPlaylistIsAskedForSaysWhy() async throws {
        let server = try await fixture()
        defer { server.stop() }
        // Stopped once the server has opened the session, before the app hears of it.
        let watch = "/api/live/channels/1/watch"
        server.hold(path: watch)
        let engine = FakeLiveEngine()
        let live = playback(server, engines: [engine])
        live.tune(1)
        #expect(await eventually { server.liveSessions.count == 1 })
        let session = try #require(server.liveSessions.keys.first)
        server.stopLiveSession(session, message: "someone else needed the connection")
        server.release(path: watch)
        #expect(await trouble(live) == LiveTrouble(kind: .stopped, message: "Someone else needed the connection."))
        // Gone at the server already: nothing to let go, and not tuned again.
        try await settle()
        #expect(engine.loads.isEmpty && server.liveWatchRequests.count == 1 && server.timesLeft(session) == 0)
        live.close()
    }

    /// What a channel's connection being stopped makes of its playlist: only the session's plan says so.
    @Test(arguments: [(500, LiveTrouble(kind: .other, message: "Internal server error.")),
                      (503, LiveTrouble(kind: .unavailable, message: "The channel stopped."))], [true, false])
    func aServerErrorForAPlaylistSaysWhenTheChannelWasStopped(refusal: (status: Int, trouble: LiveTrouble),
                                                              stopped: Bool) async throws {
        let server = try await fixture()
        defer { server.stop() }
        server.refuseLivePlaylist(status: refusal.status, message: refusal.trouble.message)
        server.hold(path: FixtureServer.livePlaylists, method: "GET")
        let live = playback(server, engines: [FakeLiveEngine()])
        live.tune(1)
        #expect(await eventually { server.livePlaylistRequests.count == 1 })
        let session = try #require(live.sessionId)
        if stopped { server.stopLiveSession(session, message: "this channel isn't being watched any more") }
        server.release(path: FixtureServer.livePlaylists, method: "GET")
        #expect(await trouble(live) == (stopped
            ? LiveTrouble(kind: .stopped, message: "This channel isn't being watched any more.") : refusal.trouble))
        try await settle()
        #expect(server.liveWatchRequests.count == 1 && server.timesLeft(session) == (stopped ? 0 : 1))
        live.close()
    }

    @Test func changingChannelWhileAPlaylistIsAwaitedOpensOnlyTheNewOne() async throws {
        let server = try await fixture()
        defer { server.stop() }
        server.hold(path: FixtureServer.livePlaylists, method: "GET")
        let engine = FakeLiveEngine()
        let live = playback(server, engines: [engine])
        live.tune(1)
        #expect(await eventually { server.livePlaylistRequests.count == 1 })
        let first = try #require(live.sessionId)
        live.tune(2)
        #expect(await eventually { server.livePlaylistRequests.count == 2 })
        server.release(path: FixtureServer.livePlaylists, method: "GET")
        #expect(await eventually { engine.loads.count == 1 })
        try await settle()
        #expect(engine.loads.map(\.path) == [server.livePlaylistRequests[1].path])
        #expect(server.timesLeft(first) == 1 && server.liveSessions.values.sorted() == [2])
        live.close()
    }

    @Test(arguments: [false, true])
    func leavingWhileAPlaylistIsAwaitedOpensNothing(forGood: Bool) async throws {
        let server = try await fixture()
        defer { server.stop() }
        server.hold(path: FixtureServer.livePlaylists, method: "GET")
        let engine = FakeLiveEngine()
        let live = playback(server, engines: [engine])
        live.tune(1)
        #expect(await eventually { server.livePlaylistRequests.count == 1 })
        let session = try #require(live.sessionId)
        if forGood { live.close() } else { live.stop() }
        #expect(await eventually { server.liveSessions.isEmpty })
        server.release(path: FixtureServer.livePlaylists, method: "GET")
        try await settle()
        #expect(engine.loads.isEmpty && live.state == LiveState(channelId: 1) && server.timesLeft(session) == 1)
        // Back from the background it tunes again; left for good, it doesn't.
        live.resume()
        #expect(live.state.phase == (forGood ? .idle : .tuning))
        live.close()
    }

    @Test func aStopHeardWhileAPlaylistIsAwaitedEndsItAtOnce() async throws {
        let server = try await fixture()
        defer { server.stop() }
        server.hold(path: FixtureServer.livePlaylists, method: "GET")
        let engine = FakeLiveEngine()
        let live = playback(server, engines: [engine])
        live.tune(1)
        #expect(await eventually { server.livePlaylistRequests.count == 1 })
        let session = try #require(live.sessionId)
        live.takenOver(session, message: "someone else needed the connection")
        let stopped = LivePhase.failed(LiveTrouble(kind: .stopped, message: "Someone else needed the connection."))
        #expect(live.state.phase == stopped)
        // The playlist's answer, come after, changes nothing.
        server.release(path: FixtureServer.livePlaylists, method: "GET")
        try await settle()
        #expect(live.state.phase == stopped && engine.loads.isEmpty && server.timesLeft(session) == 0)
        live.close()
    }

    @Test func theChannelBeforeStopsAtOnceAndItsLastEventsAreNotTheNewOnes() async throws {
        let server = try await fixture()
        defer { server.stop() }
        let engine = FakeLiveEngine()
        let live = playback(server, engines: [engine])
        live.tune(1)
        #expect(await eventually { engine.loads.count == 1 })
        engine.send(.playing)
        #expect(await eventually { live.state.phase == .playing })
        server.hold(path: FixtureServer.livePlaylists, method: "GET")
        let stops = engine.stops
        live.tune(2)
        #expect(engine.stops == stops + 1)
        #expect(await eventually { server.livePlaylistRequests.count == 2 })
        // What it had still to say.
        engine.send(.playing)
        try await settle()
        #expect(live.state == LiveState(channelId: 2, phase: .tuning))
        engine.send(.failed(.http(status: 410, detail: "gone")))
        try await settle()
        #expect(server.liveWatchRequests.count == 2 && live.state.phase == .tuning)
        server.release(path: FixtureServer.livePlaylists, method: "GET")
        #expect(await eventually { engine.loads.count == 2 })
        engine.send(.playing)
        #expect(await eventually { live.state.phase == .playing })
        live.close()
    }

    // MARK: The time a channel has to start

    @Test(arguments: [false, true])
    func aChannelThatNeverStartsIsTunedAgainOnceThenSaysSo(thenFails: Bool) async throws {
        let server = try await fixture()
        defer { server.stop() }
        let (first, second, clock) = (FakeLiveEngine(), FakeLiveEngine(), LiveClock())
        let live = playback(server, engines: [first, second], clock: clock)
        live.tune(1)
        #expect(await eventually { first.loads.count == 1 && clock.watching })
        clock.pass(ms: 30_000)
        #expect(await eventually { first.loads.count == 2 && clock.watching })
        // Its playlist asked for again, in a session of its own.
        #expect(server.livePlaylistRequests.count == 2 && live.state.phase == .tuning)
        if thenFails { first.send(.failed(.network(detail: "gone"))) } else { clock.pass(ms: 30_000) }
        let trouble = await trouble(live)
        #expect(trouble == LiveTrouble(kind: .other, message: "") && trouble?.canRetry == true)
        #expect(trouble?.title(channel: "News") == "News didn't start")
        #expect(first.closed && server.liveWatchRequests.count == 2)
        #expect(await eventually { server.liveSessions.isEmpty })
        live.retry()
        #expect(await eventually { second.loads.count == 1 })
        live.close()
    }

    @Test func aChannelThatFailsThenNeverStartsIsNotTunedAThirdTime() async throws {
        let server = try await fixture()
        defer { server.stop() }
        let (engine, clock) = (FakeLiveEngine(), LiveClock())
        let live = playback(server, engines: [engine], clock: clock)
        live.tune(1)
        #expect(await eventually { clock.watching })
        engine.send(.failed(.network(detail: "gone")))
        #expect(await eventually { engine.loads.count == 2 && clock.watching })
        #expect(server.livePlaylistRequests.count == 2)
        clock.pass(ms: 30_000)
        #expect(await trouble(live)?.kind == .other)
        #expect(server.liveWatchRequests.count == 2)
        live.close()
    }

    @Test func aChannelStoppedBeforeItStartedSaysWhyOnceItsTimeIsUp() async throws {
        let server = try await fixture()
        defer { server.stop() }
        let clock = LiveClock()
        let live = playback(server, engines: [FakeLiveEngine()], clock: clock)
        live.tune(1)
        #expect(await eventually { clock.watching })
        server.stopLiveSession(try #require(live.sessionId), message: "bedtime")
        clock.pass(ms: 30_000)
        #expect(await trouble(live) == LiveTrouble(kind: .stopped, message: "Bedtime."))
        #expect(server.liveWatchRequests.count == 1)
        live.close()
    }

    @Test func theTimeOfTheChannelBeforeIsNotTheNewOnes() async throws {
        let server = try await fixture()
        defer { server.stop() }
        let (engine, clock) = (FakeLiveEngine(), LiveClock())
        let live = playback(server, engines: [engine], clock: clock)
        live.tune(1)
        #expect(await eventually { clock.watching })
        server.hold(path: FixtureServer.livePlaylists, method: "GET")
        live.tune(2)
        #expect(await eventually { server.livePlaylistRequests.count == 2 })
        clock.pass(ms: 30_000)
        try await settle()
        #expect(live.state.phase == .tuning && server.liveWatchRequests.count == 2)
        server.release(path: FixtureServer.livePlaylists, method: "GET")
        #expect(await eventually { engine.loads.count == 2 && clock.watching })
        live.close()
    }

    @Test func aPlayerThatHasGoneStillOpensTheSameAddressAgainOnce() async throws {
        let server = try await fixture()
        defer { server.stop() }
        let (engine, clock) = (FakeLiveEngine(), LiveClock())
        let live = playback(server, engines: [engine], clock: clock)
        live.tune(1)
        #expect(await eventually { engine.loads.count == 1 && clock.watching })
        // Connecting still: nothing to open again.
        clock.pass(ms: 9_000)
        try await settle()
        #expect(engine.loads.count == 1)
        // It read the playlist, and then nothing.
        engine.arrived = LiveArrival(listed: 2)
        clock.pass(ms: 1_000)
        try await settle()
        #expect(engine.loads.count == 1)
        clock.pass(ms: 8_000)
        #expect(await eventually { engine.loads.count == 2 })
        try #require(engine.loads.count == 2)
        #expect(engine.loads[0] == engine.loads[1] && live.state.phase == .tuning)
        clock.pass(ms: 9_000)
        try await settle()
        #expect(engine.loads.count == 2)
        // In the same session, its playlist not asked for again.
        #expect(server.liveWatchRequests.count == 1 && server.livePlaylistRequests.count == 1)
        engine.send(.playing)
        #expect(await eventually { live.state.phase == .playing })
        live.close()
    }

    @Test(arguments: [false, true])
    func aPlayerAtWorkIsNotOpenedAgain(withMedia: Bool) async throws {
        let server = try await fixture()
        defer { server.stop() }
        let (engine, clock) = (FakeLiveEngine(), LiveClock())
        let live = playback(server, engines: [engine], clock: clock)
        live.tune(1)
        #expect(await eventually { engine.loads.count == 1 && clock.watching })
        // Its first segment comes slowly, as it reads the playlist again; or media came, and it waits for more.
        for second in stride(from: 6, through: 24, by: 6) {
            engine.arrived = LiveArrival(listed: withMedia ? 2 : Double(second), media: withMedia)
            clock.pass(ms: 6_000)
            try await settle()
        }
        #expect(engine.loads.count == 1 && live.state.phase == .tuning)
        live.close()
    }

    @Test func aChannelWhoseMediaComesSlowlyHasLongerAndThenSaysSo() async throws {
        let server = try await fixture()
        defer { server.stop() }
        let (engine, clock) = (FakeLiveEngine(), LiveClock())
        let live = playback(server, engines: [engine], clock: clock)
        live.tune(1)
        #expect(await eventually { engine.loads.count == 1 && clock.watching })
        engine.arrived = LiveArrival(listed: 4, media: true)
        clock.pass(ms: 59_000)
        try await settle()
        #expect(live.state.phase == .tuning && engine.loads.count == 1 && server.liveWatchRequests.count == 1)
        clock.pass(ms: 1_000)
        // A link too slow for the channel is no faster in another session.
        #expect(await trouble(live) == LiveTrouble(kind: .other, message: ""))
        #expect(server.liveWatchRequests.count == 1)
        live.close()
    }

    @Test func aChannelThatShowsAsItsTimeIsUpPlaysOn() async throws {
        let server = try await fixture()
        defer { server.stop() }
        let (engine, clock) = (FakeLiveEngine(), LiveClock())
        let live = playback(server, engines: [engine], clock: clock)
        live.tune(1)
        #expect(await eventually { clock.watching })
        let plan = "/api/live/sessions/\(try #require(live.sessionId))/plan"
        server.hold(path: plan, method: "GET")
        clock.pass(ms: 30_000)
        #expect(await eventually { server.requests(plan).count == 1 })
        engine.send(.playing)
        try await settle()
        #expect(live.state.phase == .playing)
        server.release(path: plan, method: "GET")
        try await settle()
        #expect(live.state.phase == .playing && engine.loads.count == 1 && server.liveWatchRequests.count == 1)
        live.close()
    }

    @Test func aChannelWhoseFirstMediaComesAsItsTimeIsUpHasLonger() async throws {
        let server = try await fixture()
        defer { server.stop() }
        let (engine, clock) = (FakeLiveEngine(), LiveClock())
        let live = playback(server, engines: [engine], clock: clock)
        live.tune(1)
        #expect(await eventually { clock.watching })
        let plan = "/api/live/sessions/\(try #require(live.sessionId))/plan"
        server.hold(path: plan, method: "GET")
        clock.pass(ms: 30_000)
        #expect(await eventually { server.requests(plan).count == 1 })
        engine.arrived = LiveArrival(listed: 4, media: true)
        server.release(path: plan, method: "GET")
        try await settle()
        #expect(live.state.phase == .tuning && engine.loads.count == 1 && server.liveWatchRequests.count == 1)
        clock.pass(ms: 30_000)
        #expect(await trouble(live) == LiveTrouble(kind: .other, message: ""))
        #expect(server.liveWatchRequests.count == 1)
        live.close()
    }

    @Test func aChannelThatStartsInTimePlaysOn() async throws {
        let server = try await fixture()
        defer { server.stop() }
        let (engine, clock) = (FakeLiveEngine(), LiveClock())
        let live = playback(server, engines: [engine], clock: clock)
        live.tune(1)
        #expect(await eventually { clock.watching })
        engine.send(.playing)
        #expect(await eventually { live.state.phase == .playing })
        clock.pass(ms: 30_000)
        try await settle()
        #expect(live.state.phase == .playing && !engine.closed && server.liveWatchRequests.count == 1)
        live.close()
    }
}

private func fixture() async throws -> FixtureServer {
    let server = FixtureServer()
    try await server.start()
    return server
}
