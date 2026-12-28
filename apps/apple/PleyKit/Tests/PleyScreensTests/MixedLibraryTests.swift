import Foundation
import PleyAuth
import PleyCommon
import PleyData
import PleyModel
import PleyNetwork
@testable import PleyScreens
import PleyTesting
import Testing

/// A signed-in app on `server`, at Home, with its event stream.
@MainActor
private func signedIn(_ server: FixtureServer) async throws -> AppModel {
    let store = MemoryTokenStore()
    try await keepSignIn(server, in: store)
    let app = app(store, servers: [SavedServer(origin: server.origin, name: "Living Room", lastUsed: Date())])
    await app.start()
    try #require(app.root == .signedIn)
    return app
}

/// Libraries of movies and shows together: their page's tabs, their folders
/// and playlists, and their words.
@MainActor
@Suite struct MixedLibraryTests {
    @Test func onlyAMixedLibraryHasFoldersAndPlaylists() {
        #expect(LibraryParams.tabs(for: .mixed) == [.folders, .recommended, .library, .collections, .playlists])
        #expect(LibraryParams.tabs(for: .shows) == [.recommended, .library, .collections])
        let folders = LibraryParams.parse("tab=folders&sort=duration")
        #expect(folders == LibraryParams(tab: .folders, sort: .duration))
        #expect(folders.queryString == "tab=folders&sort=duration")
        // The sorts stay those of the kind it was made as.
        #expect(folders.valid(for: .movies, mixed: true) == folders)
        #expect(folders.valid(for: .shows, mixed: true) == LibraryParams(tab: .folders))
        // A tab a library doesn't have: its usual one.
        #expect(folders.valid(for: .movies) == LibraryParams(sort: .duration))
        #expect(LibraryParams(tab: .playlists).valid(for: .music) == LibraryParams())
    }

    @Test func itsSymbolAndCountAreItsOwn() {
        let library = Library(id: 9, name: "Documentaries", kind: .shows, itemCount: 34, mixed: true)
        #expect(LibraryEntry.symbol(library.category) == "books.vertical")
        let entries = LibraryPicker.entries(libraries: [library], liveTv: nil)
        #expect(entries.map(\.symbol) == ["books.vertical"])
        #expect(entries.map(\.detail) == ["34 titles"])
        #expect(LibraryPicker.label(showing: .library(9), last: nil, libraries: [library])
            == ("Documentaries", "books.vertical"))
        #expect(LibraryAdmin.kindName(library.category) == "Mixed library")
        #expect(LibraryAdmin.count(library) == "34 titles")
    }

    @Test func itsPageHasFiveTabsAndRemembersTheOneShown() async throws {
        let server = try await fixture()
        defer { server.stop() }
        server.addMixedLibrary(id: 9, name: "Documentaries", count: 4,
                               folders: ["": .init(folders: ["Nature"], titles: [0, 1])])
        let app = try await signedIn(server)
        let model = LibraryModel(app: app, libraryId: 9)
        await model.load()
        #expect(model.tabs.map { model.title(of: $0) }
            == ["Folders", "Recommended", "Movies and shows", "Collections", "Playlists"])
        // It opens where the others do, with movies and shows in one list.
        #expect(model.params.tab == .library)
        #expect(model.grid?.total == 4)
        #expect(model.grid?.tile(at: 0)?.item.kind == .movie && model.grid?.tile(at: 1)?.item.kind == .show)
        #expect(server.requests("/api/libraries/9/folders").isEmpty)

        model.select(.folders)
        #expect(await eventually { model.folders.state == .loaded })
        #expect(model.folders.folders == [LibraryFolder(name: "Nature", key: "0/Nature")])
        #expect(model.folders.tiles.map(\.item.kind) == [.movie, .show])

        let again = LibraryModel(app: app, libraryId: 9)
        await again.load()
        #expect(again.params.tab == .folders && again.folders.state == .loaded)

        // An ordinary library keeps its own, and is never asked for folders.
        let movies = LibraryModel(app: app, libraryId: 1, view: "tab=folders")
        await movies.load()
        #expect(movies.params.tab == .library && movies.title(of: .library) == "Library")
        #expect(movies.tabs == [.recommended, .library, .collections])
        await movies.reload()
        #expect(server.requests("/api/libraries/1/folders").isEmpty)
    }

    @Test func comingBackToAPageKeepsItsTab() async throws {
        let server = try await fixture()
        defer { server.stop() }
        server.addMixedLibrary(id: 9, name: "Documentaries", count: 4, folders: ["": .init(folders: ["Nature"])])
        let app = try await signedIn(server)
        // Opened by See all, then a folder opened from its Folders tab.
        let model = LibraryModel(app: app, libraryId: 9, view: "sort=added&order=desc")
        await model.load()
        #expect(model.params.tab == .library && model.params.sort == .added)
        model.select(.folders)
        #expect(await eventually { model.folders.state == .loaded })
        await model.load()
        #expect(model.params.tab == .folders && model.params.sort == .added)
        // Its folders show as they were, not read again.
        #expect(server.requests("/api/libraries/9/folders").count == 1)
    }

    @Test func aFolderReadsOnAsItScrolls() async throws {
        let server = try await fixture()
        defer { server.stop() }
        server.addMixedLibrary(id: 9, name: "Documentaries", count: 450, folders: [
            "0/C++ & More": .init(folders: ["One", "Two"], titles: Array(0..<450)),
        ])
        let app = try await signedIn(server)
        let folder = LibraryFolder(name: "C++ & More", key: "0/C++ & More")
        let model = LibraryFolderModel(app: app, libraryId: 9, folder: folder)
        await model.load()
        // Folders first, and 200 of both together.
        #expect(model.folders.map(\.key) == ["0/C++ & More/One", "0/C++ & More/Two"])
        #expect(model.tiles.count == 198 && model.more)

        // Far from the end nothing is read; near it, the next page.
        model.showing(100)
        try await Task.sleep(for: .milliseconds(100))
        #expect(model.tiles.count == 198)
        model.showing(150)
        #expect(await eventually { model.tiles.count == 398 })
        #expect(model.more)
        model.showing(399)
        #expect(await eventually { model.tiles.count == 450 })
        #expect(!model.more)
        let asked = server.requests("/api/libraries/9/folders")
        #expect(asked.map { $0.query["offset"] } == [nil, "200", "400"])
        #expect(asked.allSatisfy { $0.query["folder"] == folder.key })

        // Read again as far as it was, so the list keeps its place.
        await model.reload()
        #expect(model.tiles.count == 450 && model.folders.count == 2)
    }

    @Test func aPageThatFailsIsTriedAgain() async throws {
        let server = try await fixture()
        defer { server.stop() }
        server.addMixedLibrary(id: 9, name: "Documentaries", count: 250, folders: ["": .init(titles: Array(0..<250))])
        let app = try await signedIn(server)
        let model = LibraryFolderModel(app: app, libraryId: 9)
        let path = "/api/libraries/9/folders"
        server.answer(path: path, status: 500, json: #"{"code":"oops","message":"disk full"}"#)
        await model.load()
        guard case .failed = model.state else {
            Issue.record("expected a failure, got \(model.state)")
            return
        }
        server.clearAnswer(path: path)
        await model.reload()
        #expect(model.state == .loaded && model.tiles.count == 200)

        // A later one: what was read stays, and scrolling asks again.
        server.answer(path: path, status: 500, json: #"{"code":"oops","message":"disk full"}"#)
        model.showing(199)
        #expect(await eventually { model.notice != nil })
        #expect(model.state == .loaded && model.tiles.count == 200 && model.moreFailed)
        server.clearAnswer(path: path)
        model.showing(200)
        #expect(await eventually { model.tiles.count == 250 })
        #expect(model.notice == nil && !model.moreFailed && !model.more)
    }

    @Test func aPageThatFailedHasAWayToAskAgain() async throws {
        let server = try await fixture()
        defer { server.stop() }
        server.addMixedLibrary(id: 9, name: "Documentaries", count: 250, folders: ["": .init(titles: Array(0..<250))])
        let app = try await signedIn(server)
        let model = LibraryFolderModel(app: app, libraryId: 9)
        await model.load()
        let path = "/api/libraries/9/folders"
        server.answer(path: path, status: 500, json: #"{"code":"oops","message":"disk full"}"#)
        model.showing(150)
        #expect(await eventually { model.moreFailed })
        #expect(model.notice != nil && model.more && model.tiles.count == 200)
        // Pressed without scrolling on.
        server.clearAnswer(path: path)
        model.readMore()
        #expect(await eventually { model.tiles.count == 250 })
        #expect(model.notice == nil && !model.moreFailed && !model.more)

        // The whole list read again and failing isn't the next page.
        server.answer(path: path, status: 500, json: #"{"code":"oops","message":"disk full"}"#)
        await model.reload()
        #expect(model.notice != nil && !model.moreFailed && model.tiles.count == 250)
    }

    @Test func anEpisodeFollowsItsShowMarkedAsAWhole() async throws {
        let server = try await fixture()
        defer { server.stop() }
        server.addMixedLibrary(id: 9, name: "Documentaries", count: 4)
        let app = try await signedIn(server)
        let path = "/api/libraries/9/folders"
        func answer(watched: Bool) {
            server.answer(path: path, status: 200, json: #"""
                {"folders": [], "parent": null, "more": false, "items": [
                    {"id": 73, "library_id": 9, "kind": "episode", "title": "Pilot", "index": 1, "parent_index": 1,
                     "parent_id": 72, "grandparent_id": 71, "grandparent_title": "Rivers",
                     "user_state": {"position_ms": 0, "watched": \#(watched), "play_count": 0}}]}
                """#)
        }
        answer(watched: false)
        let model = LibraryFolderModel(app: app, libraryId: 9)
        await model.load()
        #expect(model.tiles.map(\.watched) == [false])
        #expect(await eventually { server.openEventStreams == 1 })
        // The show is named, and that its episodes changed too, not each of them.
        answer(watched: true)
        server.pushEvent(#"{"type":"user_state_changed","item_ids":[71],"children":true}"#)
        #expect(await eventually { model.tiles.map(\.watched) == [true] })
        // Its season.
        answer(watched: false)
        server.pushEvent(#"{"type":"user_state_changed","item_ids":[72,71],"children":true}"#)
        #expect(await eventually { model.tiles.map(\.watched) == [false] })
        // Another show, and one of this show's other episodes: nothing here changed.
        let asked = server.requests(path).count
        server.pushEvent(#"{"type":"user_state_changed","item_ids":[81],"children":true}"#)
        server.pushEvent(#"{"type":"user_state_changed","item_ids":[74,72,71],"children":false}"#)
        try await Task.sleep(for: .milliseconds(600))
        #expect(server.requests(path).count == asked)
    }

    @Test func aFolderFollowsTheServer() async throws {
        let server = try await fixture()
        defer { server.stop() }
        server.addMixedLibrary(id: 9, name: "Documentaries", count: 4, folders: ["": .init(folders: ["Nature"])])
        let app = try await signedIn(server)
        let model = LibraryFolderModel(app: app, libraryId: 9)
        await model.load()
        #expect(model.folders.map(\.name) == ["Nature"] && model.tiles.isEmpty)
        #expect(await eventually { server.openEventStreams == 1 })
        server.setMixedFolder("", of: 9, .init(folders: ["Nature", "Space"], titles: [0]))
        server.pushEvent(#"{"type":"library_changed","library_id":9}"#)
        #expect(await eventually { model.folders.map(\.name) == ["Nature", "Space"] })
        #expect(model.tiles.count == 1)
    }

    @Test func backGoesUpOneFolder() {
        let shell = ShellModel(settings: freshSettings(), tv: false)
        shell.setLibraries([Library(id: 9, name: "Documentaries", kind: .shows, mixed: true)])
        shell.select(.library(9))
        let nature = LibraryFolder(name: "Nature", key: "0/Nature")
        let water = LibraryFolder(name: "Water", key: "0/Nature/Water")
        shell.open(.folder(libraryId: 9, nature))
        shell.open(.folder(libraryId: 9, water))
        shell.back()
        #expect(shell.path(for: .library(9)) == [.folder(libraryId: 9, nature)])
        shell.back()
        #expect(shell.path(for: .library(9)).isEmpty)
    }

    @Test func itsPlaylistsAreThoseWithItsVideos() async throws {
        let server = try await fixture()
        defer { server.stop() }
        server.addMixedLibrary(id: 9, name: "Documentaries", count: 4)
        let app = try await signedIn(server)
        let model = LibraryModel(app: app, libraryId: 9, view: "tab=playlists")
        await model.load()
        #expect(model.playlists.state == .loaded && model.playlists.cards.isEmpty)

        server.addPlaylist(id: 970, title: "Rainy Sunday", itemIds: [900_000], firstEntry: 9_900)
        await model.reload()
        #expect(model.playlists.cards.map(\.title) == ["Rainy Sunday"])
        #expect(server.requests("/api/playlists").last?.query["library_id"] == "9")
        // The profile's own page has every one.
        let all = PlaylistsModel(app: app)
        await all.load()
        #expect(all.cards.count > 1)
    }

    @Test func itsCollectionsCountTitles() async throws {
        let server = try await fixture()
        defer { server.stop() }
        server.addMixedLibrary(id: 9, name: "Documentaries", count: 4)
        server.addCollection(id: 811, libraryId: 9, title: "Space", itemIds: [900_000, 900_001])
        let app = try await signedIn(server)
        await LibrariesModel(app: app).reload()
        let model = LibraryModel(app: app, libraryId: 9, view: "tab=collections")
        await model.load()
        #expect(model.collections.cards.map(\.subtitle) == ["2 titles"])
        let page = CollectionModel(app: app, collectionId: 811)
        await page.load()
        #expect(page.count == "2 titles")
    }
}
