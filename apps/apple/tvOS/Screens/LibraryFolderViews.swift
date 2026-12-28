import PleyModel
import PleyPlayerViews
import PleyScreens
import SwiftUI

/// A level of a mixed library's folders under `header`: the folders in it,
/// then its titles in the app's posters. A folder opens as a page of its
/// own, so Menu goes up one level, to the folder it came from.
struct LibraryFolderGrid: View {
    let app: AppModel
    @ObservedObject var model: LibraryFolderModel
    /// The top of the page, which scrolls away with the titles.
    let header: AnyView

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 32) {
                header
                level
            }
            .padding(.bottom, 60)
        }
    }

    @ViewBuilder private var level: some View {
        switch model.state {
        case .loading:
            StateView(kind: .loading)
                .frame(minHeight: 500)
        case .failed(let why):
            StateView(kind: .failed(title: LibraryModel.failedTitle, why: why) { Task { await model.reload() } })
                .frame(minHeight: 500)
        case .loaded where model.empty:
            StateView(kind: .empty(symbol: "folder", text: LibraryModel.emptyTitle, action: nil))
                .frame(minHeight: 500)
        case .loaded:
            if let notice = model.notice, !model.moreFailed {
                Text(asSentence(notice)).font(.callout).dangerText()
                    .padding(.horizontal, Metrics.gutter)
            }
            if !model.folders.isEmpty { folders }
            // While there is more, a placeholder after the last title.
            TileGrid(app: app, shape: .poster,
                     count: model.tiles.count + (model.more && !model.moreFailed ? 1 : 0),
                     tile: { model.tiles.indices.contains($0) ? model.tiles[$0] : nil },
                     showing: { model.showing(model.folders.count + $0) }) { tile in
                app.shell.open(item: tile.item)
            }
            .focusSection()
            .accessibilityIdentifier("library.folders")
            if model.moreFailed, let notice = model.notice {
                VStack(alignment: .leading, spacing: 20) {
                    Text(asSentence(notice)).font(.callout).dangerText()
                    Button("Try again") { model.readMore() }
                        .accessibilityIdentifier("folder.more")
                }
                .padding(.horizontal, Metrics.gutter)
                .focusSection()
            }
        }
    }

    private var folders: some View {
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 400), spacing: Metrics.tileSpacing)],
                  alignment: .leading, spacing: 24) {
            ForEach(Array(model.folders.enumerated()), id: \.element.id) { index, folder in
                Button {
                    app.shell.open(.folder(libraryId: model.libraryId, folder))
                } label: {
                    HStack(spacing: 20) {
                        Image(systemName: "folder")
                            .accessibilityHidden(true)
                        Text(folder.name)
                            .lineLimit(1)
                        Spacer(minLength: 0)
                    }
                }
                .buttonStyle(.pleyChip)
                .onAppear { model.showing(index) }
                .accessibilityIdentifier("folder.\(folder.name)")
            }
        }
        .padding(.horizontal, Metrics.gutter)
        .focusSection()
    }
}

/// A folder of a mixed library, opened from the level above: its name, and
/// where it is in the library.
struct LibraryFolderView: View {
    let app: AppModel
    @StateObject private var model: LibraryFolderModel
    private let folder: LibraryFolder

    init(app: AppModel, libraryId: Int, folder: LibraryFolder) {
        self.app = app
        self.folder = folder
        _model = StateObject(wrappedValue: LibraryFolderModel(app: app, libraryId: libraryId, folder: folder))
    }

    var body: some View {
        LibraryFolderGrid(app: app, model: model, header: AnyView(header))
            .task { await model.load() }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(folder.name)
                .font(.title2.bold())
                .lineLimit(1)
                .accessibilityAddTraits(.isHeader)
            if folder.path != folder.name {
                Text(folder.path)
                    .font(.callout)
                    .mutedText()
                    .lineLimit(1)
                    .accessibilityIdentifier("folder.path")
            }
        }
        .padding(.horizontal, Metrics.gutter)
        .padding(.top, 20)
    }
}
