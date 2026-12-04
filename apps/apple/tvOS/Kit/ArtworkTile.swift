import PleyModel
import PleyScreens
import SwiftUI

/// One tile: its picture in its shape as a card that lifts when focused
/// (without one, its title's gradient with Pley's mark and its library's
/// glyph, the caption naming it), and below it a caption of one or two
/// lines. Over the picture, the progress while in progress, a check once
/// watched, or a show's unwatched episodes, and the shh mark of a show
/// whose spoilers are hidden. One element for VoiceOver
/// ("Arrival, 2016", "watched"). A long press on Select opens its title's
/// actions, and Play/Pause plays it; a mark made there shows at once.
struct ArtworkTile: View {
    let app: AppModel
    @ObservedObject private var actions: ItemActionsModel
    private let given: Tile
    let width: CGFloat
    /// From a Continue Watching row: its actions offer to leave it.
    let continueWatching: Bool
    let remove: (() async -> Void)?
    /// The focus came to it (Home's info block).
    let focused: (() -> Void)?
    /// Its row's focus, by tile: the row puts the focus back on the tile it last had.
    let rowFocus: FocusState<Int?>.Binding?
    let open: () -> Void
    @FocusState private var hasFocus: Bool

    init(app: AppModel, tile: Tile, width: CGFloat, continueWatching: Bool = false,
         remove: (() async -> Void)? = nil, focused: (() -> Void)? = nil,
         rowFocus: FocusState<Int?>.Binding? = nil, open: @escaping () -> Void) {
        self.app = app
        _actions = ObservedObject(wrappedValue: app.actions)
        given = tile
        self.width = width
        self.continueWatching = continueWatching
        self.remove = remove
        self.focused = focused
        self.rowFocus = rowFocus
        self.open = open
    }

    /// The tile with the marks made here.
    private var tile: Tile { actions.shown(given) }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Button(action: open) {
                picture
            }
            .buttonStyle(.card)
            .focused($hasFocus)
            .modifier(RowFocus(focus: rowFocus, id: tile.id))
            .onChange(of: hasFocus) { _, now in if now { focused?() } }
            .accessibilityLabel(tile.spokenLabel)
            .accessibilityValue(tile.spokenValue)
            .itemActions(app, tile.item, continueWatching: continueWatching, remove: remove)
            .accessibilityIdentifier("tile.item.\(tile.id)")
            caption
                .accessibilityHidden(true)
        }
        .frame(width: width, alignment: .leading)
    }

    private var picture: some View {
        ServerImage(app: app, paths: tile.pictures, width: width, title: tile.title, kind: tile.item.kind)
            .frame(width: width, height: Metrics.pictureHeight(tile.shape, width: width))
            .overlay(alignment: .bottom) {
                if tile.progress > 0 {
                    ProgressBar(fraction: tile.progress)
                }
            }
            .overlay(alignment: .topTrailing) { badge }
            .overlay(alignment: .bottomLeading) {
                if tile.spoilersHidden {
                    spoilersMark
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: Metrics.corner))
    }

    /// White on a dark fill: the accent color is white on Apple TV.
    @ViewBuilder private var badge: some View {
        if tile.unwatched > 0 {
            Text(verbatim: "\(tile.unwatched)")
                .font(.caption.bold().monospacedDigit())
                .foregroundStyle(.white)
                .padding(.horizontal, 10)
                .padding(.vertical, 4)
                .background(.black.opacity(0.75), in: Capsule())
                .padding(10)
        } else if tile.watched {
            Image(systemName: "checkmark.circle.fill")
                .symbolRenderingMode(.palette)
                .foregroundStyle(.white, .black.opacity(0.75))
                .font(.title3)
                .padding(10)
        }
    }

    /// A show whose spoilers are hidden: the shh mark alone in a tag, white
    /// on a dark fill, where the web puts its quality tags, clear of the
    /// progress bar. VoiceOver hears "Spoilers hidden" in the tile's value.
    private var spoilersMark: some View {
        ShushIcon(size: 24, weight: 2.25)
            .foregroundStyle(.white)
            .padding(.horizontal, 6)
            .padding(.vertical, 2)
            .background(.black.opacity(0.75), in: RoundedRectangle(cornerRadius: 6))
            .padding(.leading, 10)
            .padding(.bottom, 14)
    }

    private var caption: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(tile.title)
                .font(.callout)
                .lineLimit(1)
            if !tile.subtitle.isEmpty {
                Text(tile.subtitle)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
        }
    }
}

/// Ties a tile's focus to its row's, when it is in one.
private struct RowFocus: ViewModifier {
    let focus: FocusState<Int?>.Binding?
    let id: Int

    func body(content: Content) -> some View {
        if let focus {
            content.focused(focus, equals: id)
        } else {
            content
        }
    }
}

/// A tile not loaded yet: its shape, empty.
struct PlaceholderTile: View {
    let shape: RowShape
    let width: CGFloat

    var body: some View {
        RoundedRectangle(cornerRadius: Metrics.corner)
            .fill(.quaternary)
            .frame(width: width, height: Metrics.pictureHeight(shape, width: width))
            .accessibilityHidden(true)
    }
}

/// How much has been played, along a picture's bottom edge.
struct ProgressBar: View {
    let fraction: Double

    var body: some View {
        GeometryReader { geometry in
            ZStack(alignment: .leading) {
                Rectangle().fill(.black.opacity(0.45))
                Rectangle().fill(Color.accentColor)
                    .frame(width: geometry.size.width * min(1, max(0, fraction)))
            }
        }
        .frame(height: 8)
        .accessibilityHidden(true)
    }
}
