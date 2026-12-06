import Foundation
import PleyModel
import PleyNetwork
@testable import PleyPlayer
import PleyTesting
import Testing

/// Three 60 s movies, played through a collection or playlist: the second
/// is watched, with a resume point left over from before. Each has
/// `credits` (ms) when asked.
@MainActor
private func queueRig(position: Int = 0, credits: Range<Int>? = nil) async throws -> Rig {
    let server = FixtureServer()
    try await server.start()
    for (n, id) in [51, 52, 53].enumerated() {
        var movie = FixtureServer.Playable(itemId: id, fileId: id * 10, title: "Movie \(n + 1)", container: "mp4",
                                           durationMs: 60_000, positionMs: id == 52 ? 30_000 : 0)
        movie.watched = id == 52
        if let credits {
            movie.markers = [Marker(fileId: id * 10, kind: .credits, startMs: credits.lowerBound,
                                    endMs: credits.upperBound, source: "chapter")]
        }
        server.addPlayable(movie)
    }
    let queue = PlayQueue(kind: .playlist, id: 901, itemIds: [51, 52, 53], position: position)
    return try Rig(server: server, request: PlayRequest(itemId: queue.current ?? 51, queue: queue))
}

@MainActor
private func started(_ rig: Rig, loads: Int = 1) async throws {
    if loads == 1 { rig.controller.start() }
    try await until("the media loaded") { rig.engine.loads.count == loads }
    rig.engine.emit(.ready)
    try await until("it plays") { rig.controller.state.phase == .playing }
}

@Suite("Play queues")
struct PlayQueueTests {
    @Test func aQueueKnowsWhatComesNextAndWhereItEnds() {
        let queue = PlayQueue(kind: .collection, id: 801, itemIds: [105, 104], position: 0)
        #expect(queue.current == 105 && queue.nextId == 104)
        let second = try? #require(queue.advanced())
        #expect(second?.current == 104 && second?.position == 1)
        #expect(second?.nextId == nil && second?.advanced() == nil)
        // A position outside it is brought inside; a queue is 5,000 items at most.
        #expect(PlayQueue(kind: .playlist, id: 1, itemIds: [1, 2], position: 9).position == 1)
        #expect(PlayQueue(kind: .playlist, id: 1, itemIds: Array(1...6_000)).itemIds.count == PlayQueue.maxItems)
        // A movie has something next only through a queue that goes on.
        #expect(!NextUp.hasNext(.movie))
        #expect(NextUp.hasNext(.movie, queue: queue))
        #expect(!NextUp.hasNext(.episode, queue: second))
        #expect(NextUp.hasNext(.episode))
    }

    @Test func aRequestWithItsQueueSurvivesTheMacsWindow() throws {
        let request = PlayRequest(itemId: 104, queue: PlayQueue(kind: .collection, id: 801, itemIds: [105, 104],
                                                                position: 1))
        let data = try JSONEncoder().encode(request)
        #expect(try JSONDecoder().decode(PlayRequest.self, from: data) == request)
        // A show shuffled too.
        let shuffled = PlayRequest(itemId: 205, queue: PlayQueue(kind: .shuffle, id: 201, itemIds: [205, 203, 204]))
        #expect(try JSONDecoder().decode(PlayRequest.self, from: JSONEncoder().encode(shuffled)) == shuffled)
        // Requests from before queues still read.
        let old = try JSONDecoder().decode(PlayRequest.self, from: Data(#"{"itemId":5,"fromStart":false}"#.utf8))
        #expect(old.queue == nil && old.itemId == 5)
    }
}

@Suite("Play queues in the controller")
@MainActor
struct QueueControllerTests {
    @Test func theQueuesNextPlaysFromTheStartWhenWatchedThenTheQueueEnds() async throws {
        let rig = try await queueRig()
        defer { rig.cleanUp() }
        try await started(rig)
        rig.engine.playing(at: 59_000)
        rig.clock.advance(ms: 500)
        rig.controller.tick()
        rig.engine.emit(.ended)
        try await until("the card") { rig.controller.state.upNext != nil }
        let card = try #require(rig.controller.state.upNext)
        #expect(card.itemId == 52)
        #expect(card.title == "Movie 2")
        #expect(card.heading == "Up next")
        // Read fresh, by itself: no next episode is asked for.
        #expect(rig.server.requests("/api/items/52").count >= 1)
        #expect(rig.server.requests("/api/items/51/next").isEmpty)

        rig.controller.playNext()
        try await started(rig, loads: 2)
        #expect(rig.controller.state.itemId == 52)
        // Watched: from the start, not its old resume point.
        #expect(await rig.requests().last?.startMs == 0)
        #expect(rig.engine.loads.last?.startMs == 0)

        // Through the queue still: the third one follows.
        rig.engine.emit(.ended)
        try await until("the third's card") { rig.controller.state.upNext?.itemId == 53 }
        rig.controller.playNext()
        try await started(rig, loads: 3)
        #expect(rig.controller.state.itemId == 53)

        // The end of the queue: no card, and Play Next says nothing follows.
        rig.engine.emit(.ended)
        try await until("the end") { rig.controller.state.phase == .ended }
        #expect(rig.controller.state.upNext == nil)
        rig.controller.playNext()
        try await until("the notice") { rig.controller.state.notice != nil }
        #expect(rig.controller.state.notice == "Nothing plays next")
        #expect(rig.engine.loads.count == 3)
        await rig.controller.close()
    }

    @Test func aMoviesCreditsThatSomethingFollowsLeaveTheNextToTheEnd() async throws {
        // Credits from 30 to 40 s of 60 s: a scene follows them.
        let rig = try await queueRig(credits: 30_000..<40_000)
        defer { rig.cleanUp() }
        try await started(rig)
        rig.engine.playing(at: 31_000)
        rig.clock.advance(ms: 500)
        rig.controller.tick()
        #expect(rig.controller.state.skipLabel == "Skip Credits")
        try await Task.sleep(for: .milliseconds(100))
        #expect(rig.controller.state.upNext == nil)
        #expect(rig.server.requests("/api/items/52").isEmpty)
        rig.engine.emit(.ended)
        try await until("the card") { rig.controller.state.upNext != nil }
        #expect(rig.controller.state.upNext?.itemId == 52)
        await rig.controller.close()
    }

    @Test func shuffleStartsInsideTheQueueAndGoesOnFromThere() async throws {
        let rig = try await queueRig(position: 1)
        defer { rig.cleanUp() }
        try await started(rig)
        #expect(rig.controller.state.itemId == 52)
        rig.engine.emit(.ended)
        try await until("the card") { rig.controller.state.upNext != nil }
        #expect(rig.controller.state.upNext?.itemId == 53)
        await rig.controller.close()
    }
}

/// Episodes `ids` of show `show`'s season 1, 60 s each, each followed by
/// the next (`GET /api/items/{id}/next`); the first plays, through `queue`
/// when given.
@MainActor
private func showRig(_ ids: [Int], show: Int, queue: PlayQueue? = nil) async throws -> Rig {
    let server = FixtureServer()
    try await server.start()
    for (n, id) in ids.enumerated() {
        var episode = FixtureServer.Playable(itemId: id, fileId: id * 10, title: "Episode \(n + 1)", container: "mp4",
                                             durationMs: 60_000)
        episode.episode = (show: "Pley Test Show", season: 1, number: n + 1)
        episode.showId = show
        episode.next = ids.indices.contains(n + 1) ? ids[n + 1] : nil
        server.addPlayable(episode)
    }
    return try Rig(server: server, request: PlayRequest(itemId: queue?.current ?? ids[0], queue: queue))
}

@Suite("Shuffle in the player")
@MainActor
struct ShuffleControllerTests {
    @Test func shuffleOnPlaysTheShowsOthersInTheServersOrderEachOnceThenStops() async throws {
        let rig = try await showRig([61, 62, 63], show: 60)
        defer { rig.cleanUp() }
        rig.server.setShuffledEpisodes(60, [63, 61, 62])
        try await started(rig)
        #expect(rig.controller.state.canShuffle && !rig.controller.state.shuffled)

        rig.controller.setShuffle(true)
        try await until("shuffled") { rig.controller.state.shuffled }
        #expect(rig.server.requests("/api/items/60/episodes").last?.query["shuffle"] == "true")
        // This episode plays on, first; the others follow in the server's order.
        #expect(rig.controller.queue == PlayQueue(kind: .shuffle, id: 60, itemIds: [61, 63, 62]))
        #expect(rig.controller.state.notice == "Shuffle is now on. Episodes will play in a random order.")
        #expect(rig.engine.loads.count == 1)

        rig.engine.emit(.ended)
        try await until("the card") { rig.controller.state.upNext != nil }
        #expect(rig.controller.state.upNext?.itemId == 63)
        #expect(rig.controller.state.upNext?.heading == "Up next · S1 E3")
        #expect(rig.server.requests("/api/items/61/next").isEmpty)
        rig.controller.playNext()
        try await started(rig, loads: 2)
        #expect(rig.controller.state.itemId == 63)
        #expect(rig.controller.state.shuffled && rig.controller.state.canShuffle)

        rig.engine.emit(.ended)
        try await until("the last one's card") { rig.controller.state.upNext?.itemId == 62 }
        rig.controller.playNext()
        try await started(rig, loads: 3)
        #expect(rig.controller.state.itemId == 62)

        // After the last, nothing follows, as at a queue's end.
        rig.engine.emit(.ended)
        try await until("the end") { rig.controller.state.phase == .ended }
        #expect(rig.controller.state.upNext == nil)
        rig.controller.playNext()
        try await until("the notice") { rig.controller.state.notice == "Nothing plays next" }
        #expect(rig.engine.loads.count == 3)
        await rig.controller.close()
    }

    @Test func shuffleOffGoesOnWithTheNextEpisodeInOrder() async throws {
        let rig = try await showRig([61, 62, 63], show: 60)
        defer { rig.cleanUp() }
        rig.server.setShuffledEpisodes(60, [63, 61, 62])
        try await started(rig)
        rig.controller.setShuffle(true)
        try await until("shuffled") { rig.controller.state.shuffled }

        rig.controller.setShuffle(false)
        #expect(!rig.controller.state.shuffled && rig.controller.queue == nil)
        #expect(rig.controller.state.notice == "Shuffle is now off. Episodes will play in order.")
        rig.engine.emit(.ended)
        try await until("the card") { rig.controller.state.upNext != nil }
        #expect(rig.controller.state.upNext?.itemId == 62)
        #expect(!rig.server.requests("/api/items/61/next").isEmpty)
        await rig.controller.close()
    }

    @Test func aShowWithNothingElseSaysSo() async throws {
        let rig = try await showRig([71], show: 70)
        defer { rig.cleanUp() }
        try await started(rig)
        rig.controller.setShuffle(true)
        try await until("the notice") { rig.controller.state.notice != nil }
        #expect(rig.controller.state.notice == "This show has no other episodes to shuffle.")
        #expect(!rig.controller.state.shuffled && rig.controller.queue == nil)
        await rig.controller.close()
    }

    @Test func moviesAndAPlaylistsEpisodesHaveNone() async throws {
        let movies = try await queueRig()
        defer { movies.cleanUp() }
        try await started(movies)
        #expect(!movies.controller.state.canShuffle)
        await movies.controller.close()

        // An episode played through a playlist goes on through it.
        let rig = try await showRig([61, 62], show: 60, queue: PlayQueue(kind: .playlist, id: 901, itemIds: [62, 61]))
        defer { rig.cleanUp() }
        try await started(rig)
        #expect(rig.controller.state.itemId == 62 && !rig.controller.state.canShuffle)
        rig.controller.setShuffle(true)
        try await Task.sleep(for: .milliseconds(100))
        #expect(rig.server.requests("/api/items/60/episodes").isEmpty)
        #expect(rig.controller.queue?.kind == .playlist)
        await rig.controller.close()
    }
}
