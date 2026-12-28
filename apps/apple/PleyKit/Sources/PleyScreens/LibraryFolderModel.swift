import Combine
import Foundation
import PleyData
import PleyModel
import PleyNetwork

/// A level of a mixed library's folders: its top, under the Folders tab, or
/// a folder opened from there, which is a page of its own. Its folders come
/// first, then its titles, read a page at a time as they scroll, and it is
/// read again when the server says the library changed.
@MainActor
public final class LibraryFolderModel: ObservableObject {
    public enum State: Equatable {
        case loading, loaded
        case failed(String)
    }

    /// The next page is read this far from the end of what was read.
    public static let ahead = 60

    @Published public private(set) var state: State = .loading
    @Published public private(set) var folders: [LibraryFolder] = []
    @Published public private(set) var tiles: [Tile] = []
    /// The server has more after what shows.
    @Published public private(set) var more = false
    /// Why the last read failed while something still shows.
    @Published public private(set) var notice: String?
    /// It was the next page that failed: said after the last title, with a way to ask again.
    @Published public private(set) var moreFailed = false

    public let app: AppModel
    public let libraryId: Int
    /// The folder; `nil` at the library's top.
    public let folder: LibraryFolder?
    /// What was read so far.
    private var page = LibraryFolderPage()
    /// Counts the reads from the start: what an earlier one was still reading is dropped.
    private var turn = 0
    private var reading = false
    /// The last position that showed.
    private var shown = 0
    private var listener: AnyCancellable?

    public init(app: AppModel, libraryId: Int, folder: LibraryFolder? = nil) {
        self.app = app
        self.libraryId = libraryId
        self.folder = folder
        listener = app.$change.dropFirst().compactMap { $0 }.sink { [weak self] change in
            guard let self, self.follows(change) else { return }
            Task { await self.reload() }
        }
    }

    public var empty: Bool { page.count == 0 }

    /// Reads it, unless it was: coming back to it keeps what shows, and its place.
    public func load() async {
        if state != .loaded { await reload() }
    }

    /// Reads it again from the start, as far as it was read.
    public func reload() async {
        self.turn += 1
        let turn = self.turn
        reading = true
        let libraryId = libraryId
        let key = folder?.key
        do {
            var fresh = try await app.cached(SnapshotKeys.libraryFolder(libraryId, key ?? "")) {
                try await $0.libraryFolder(libraryId, key: key)
            }
            while fresh.more, fresh.count < page.count {
                let next = try await read(after: fresh.count)
                fresh.add(next)
            }
            guard turn == self.turn else { return }
            show(fresh)
            state = .loaded
        } catch {
            failed(error, turn)
        }
        guard turn == self.turn else { return }
        reading = false
        if state == .loaded, notice == nil { readOn() }
    }

    /// The cell at `position`, counted over the folders then the titles, shows.
    public func showing(_ position: Int) {
        shown = position
        readOn()
    }

    /// Asks again for the page that failed.
    public func readMore() {
        shown = max(shown, page.count)
        readOn()
    }

    // MARK: Inside

    /// Reads the next page once what shows is near the end of what was read.
    private func readOn() {
        guard more, !reading, !app.offline, shown >= page.count - Self.ahead else { return }
        reading = true
        let turn = turn
        Task {
            do {
                let next = try await read(after: page.count)
                guard turn == self.turn else { return }
                var longer = page
                longer.add(next)
                show(longer)
            } catch {
                failed(error, turn)
                if turn == self.turn { moreFailed = notice != nil }
            }
            guard turn == self.turn else { return }
            reading = false
            if notice == nil { readOn() }
        }
    }

    private func read(after count: Int) async throws -> LibraryFolderPage {
        guard let api = await app.session.api else { throw PleyError.signedOut }
        return try await api.libraryFolder(libraryId, key: folder?.key, offset: count)
    }

    private func show(_ page: LibraryFolderPage) {
        self.page = page
        folders = page.folders
        tiles = page.items.map { Tile($0, shape: .poster) }
        more = page.more
        notice = nil
        moreFailed = false
    }

    private func failed(_ error: any Error, _ turn: Int) {
        guard turn == self.turn, !(error is CancellationError) else { return }
        if state == .loaded { notice = describe(error) } else { state = .failed(describe(error)) }
    }

    /// Whether `change` touches what shows, once something does: the library,
    /// or a title, which for an episode may be its season or show marked as a whole.
    private func follows(_ change: ServerChange) -> Bool {
        guard state != .loading else { return false }
        return change.touches(library: libraryId) || change.libraries || tiles.contains { tile in
            change.names(tile.id, parent: tile.item.parentId)
                || change.names(tile.id, parent: tile.item.grandparentId)
        }
    }
}
