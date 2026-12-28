import PleyModel
import PleyPlayerViews
import PleyScreens
import SwiftUI

/// A level of a mixed library's folders: the folders in it, then its titles
/// in the app's posters. A folder opens as a page of its own, so Back goes
/// up one level and finds it as it was left.
struct LibraryFolderGrid: View {
    let app: AppModel
    @ObservedObject var model: LibraryFolderModel
    private let layout = WideLayout()
    @ScaledMetric(relativeTo: .body) private var typeScale: CGFloat = 1

    var body: some View {
        switch model.state {
        case .loading:
            StateView(kind: .loading)
        case .failed(let why):
            StateView(kind: .failed(title: LibraryModel.failedTitle, why: why) { Task { await model.reload() } })
        case .loaded where model.empty:
            StateView(kind: .empty(symbol: "folder", text: LibraryModel.emptyTitle, action: nil))
        case .loaded:
            ScrollView {
                VStack(alignment: .leading, spacing: 20) {
                    if let notice = model.notice, !model.moreFailed {
                        Text(asSentence(notice)).font(.footnote).dangerText()
                            .padding(.horizontal, Metrics.gutter(regular: layout.wide))
                    }
                    if let folder = model.folder, folder.path != folder.name {
                        Text(folder.path).font(.footnote).mutedText()
                            .padding(.horizontal, Metrics.gutter(regular: layout.wide))
                            .accessibilityIdentifier("folder.path")
                    }
                    if !model.folders.isEmpty { folders }
                    // While there is more, a placeholder after the last title.
                    TileGrid(app: app, shape: .poster,
                             count: model.tiles.count + (model.more && !model.moreFailed ? 1 : 0),
                             tile: { model.tiles.indices.contains($0) ? model.tiles[$0] : nil },
                             showing: { model.showing(model.folders.count + $0) }) { tile in
                        app.shell.open(item: tile.item)
                    }
                    if model.moreFailed, let notice = model.notice {
                        VStack(alignment: .leading, spacing: 8) {
                            Text(asSentence(notice)).font(.footnote).dangerText()
                            Button("Try again") { model.readMore() }
                                .accessibilityIdentifier("folder.more")
                        }
                        .padding(.horizontal, Metrics.gutter(regular: layout.wide))
                    }
                }
                .padding(.vertical)
            }
            .refreshable { await model.reload() }
            .accessibilityIdentifier("library.folders")
        }
    }

    /// One under the other on iPhone, where names need the width.
    private var columns: [GridItem] {
        guard layout.wide else { return [GridItem(.flexible())] }
        let width = 240 * min(max(typeScale, 1), Metrics.maxTileScale)
        return [GridItem(.adaptive(minimum: width), spacing: Metrics.tileSpacing)]
    }

    private var folders: some View {
        LazyVGrid(columns: columns, alignment: .leading, spacing: layout.wide ? Metrics.tileSpacing : 8) {
            ForEach(Array(model.folders.enumerated()), id: \.element.id) { index, folder in
                Button {
                    app.shell.open(.folder(libraryId: model.libraryId, folder))
                } label: {
                    HStack(spacing: 12) {
                        Image(systemName: "folder")
                            .foregroundStyle(Color.accentColor)
                            .accessibilityHidden(true)
                        Text(folder.name)
                            .lineLimit(layout.wide ? 1 : 2)
                            .multilineTextAlignment(.leading)
                        Spacer(minLength: 0)
                    }
                    .padding(12)
                    .background(Color.secondary.opacity(0.15),
                                in: RoundedRectangle(cornerRadius: Metrics.corner, style: .continuous))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .onAppear { model.showing(index) }
                .accessibilityIdentifier("folder.\(folder.name)")
            }
        }
        .padding(.horizontal, Metrics.gutter(regular: layout.wide))
    }
}

/// A folder of a mixed library, opened from the level above.
struct LibraryFolderView: View {
    @ObservedObject private var app: AppModel
    @StateObject private var model: LibraryFolderModel
    private let folder: LibraryFolder

    init(app: AppModel, libraryId: Int, folder: LibraryFolder) {
        self.app = app
        self.folder = folder
        _model = StateObject(wrappedValue: LibraryFolderModel(app: app, libraryId: libraryId, folder: folder))
    }

    var body: some View {
        LibraryFolderGrid(app: app, model: model)
            .navigationTitle(folder.name)
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .task { await model.load() }
            .reloads(app) { await model.reload() }
    }
}
