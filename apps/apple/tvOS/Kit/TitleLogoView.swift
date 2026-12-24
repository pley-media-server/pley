import PleyData
import PleyScreens
import SwiftUI

/// A title's logo in place of its title in `words` (`TitleLogo`), drawn
/// in a box `maxWidth` × `maxHeight` (no wider than the room it is given),
/// at the bottom left of it, where the title's last line sat. The box
/// grows with larger text, up to `TitleLogo.maxTextScale`.
///
/// A logo already in the cache shows at once. Otherwise its slot, sized
/// from its shape, stays empty up to `TitleLogo.waitSeconds`: one that
/// comes by then fades in; one that doesn't leaves the words, held to the
/// slot's height so the page doesn't move when it comes, and fades in over
/// them. One that fails leaves the words alone at once, and isn't asked
/// for again (`ImageLoader.miss`). No fades under Reduce
/// Motion. VoiceOver reads the title, whichever shows. Fades take
/// `TitleLogo.tvFadeSeconds`, a touch quicker than on the other apps.
struct TitleLogoView<Words: View>: View {
    let app: AppModel
    let logo: TitleLogo?
    let title: String
    let maxWidth: CGFloat
    let maxHeight: CGFloat
    var fade = TitleLogo.tvFadeSeconds
    @ViewBuilder let words: () -> Words
    /// The logo once it is here, kept by the view: the cache may let it go
    /// (for room, on a memory warning, in the background) while it shows.
    @State private var loaded: Loaded?
    /// The logo that is late: the words show, in its slot's height.
    @State private var late: LogoWant?
    /// The logo that failed: the words show alone.
    @State private var failed: LogoWant?
    @ScaledMetric(relativeTo: .title) private var textScale: CGFloat = 1
    @Environment(\.displayScale) private var displayScale
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private struct Loaded {
        let want: LogoWant
        let image: CGImage
    }

    private var boxHeight: CGFloat { maxHeight * min(textScale, TitleLogo.maxTextScale) }

    private var want: LogoWant? {
        logo?.want(maxWidth: maxWidth, maxHeight: maxHeight, textScale: textScale, displayScale: displayScale)
    }

    var body: some View {
        let want = want
        let (phase, image) = shown(want)
        ZStack(alignment: .bottomLeading) {
            switch phase {
            case .waiting:
                LogoSlot(aspect: logo?.aspect, maxWidth: maxWidth, maxHeight: boxHeight) { Color.clear }
            case .late:
                // The slot keeps its height under the words, so nothing moves when the logo comes.
                LogoSlot(aspect: logo?.aspect, maxWidth: maxWidth, maxHeight: boxHeight) { Color.clear }
                words()
                    .transition(.opacity)
            case .logo:
                if let image {
                    // Its own shape once it has come, where the server hadn't measured it.
                    LogoSlot(aspect: logo?.aspect ?? Double(image.width) / Double(max(1, image.height)),
                             maxWidth: maxWidth, maxHeight: boxHeight) {
                        Image(decorative: image, scale: 1)
                            .resizable()
                            .scaledToFit()
                            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomLeading)
                    }
                    .transition(.opacity)
                }
            case .words:
                words()
                    .transition(.opacity)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(verbatim: title))
        .task(id: want) { await load(want) }
    }

    /// What shows for `want` (`TitleLogo.phase`): the logo once it is here
    /// (from the cache at once), the words when there is none or it failed,
    /// the words in the slot's height once it is late, else the empty slot.
    private func shown(_ want: LogoWant?) -> (TitleLogo.Phase, CGImage?) {
        guard let want else { return (.words, nil) }
        if let loaded, loaded.want == want { return (.logo, loaded.image) }
        if let hit = app.images.cached(path: want.path, widthPx: want.pixels) { return (.logo, hit) }
        let missed = failed == want || app.images.missed(path: want.path)
        return (TitleLogo.phase(here: false, late: late == want, missed: missed), nil)
    }

    private func load(_ want: LogoWant?) async {
        guard let want, loaded?.want != want else { return }
        // One drawn from the cache is kept too, so it stays when the cache lets it go.
        if let hit = app.images.cached(path: want.path, widthPx: want.pixels) {
            loaded = Loaded(want: want, image: hit)
            return
        }
        guard !app.images.missed(path: want.path) else { return }
        let images = app.images
        let timer = Task { @MainActor in
            try? await Task.sleep(for: .seconds(TitleLogo.waitSeconds))
            if !Task.isCancelled { late = want }
        }
        defer { timer.cancel() }
        do {
            let image = try await images.image(path: want.path, widthPx: want.pixels)
            timer.cancel()
            withAnimation(reduceMotion ? nil : .easeOut(duration: fade)) { loaded = Loaded(want: want, image: image) }
        } catch {
            if Task.isCancelled || error is CancellationError { return }
            images.miss(path: want.path)
            failed = want
        }
    }
}

/// The picture a logo is asked for: its path, at the pixels its box needs.
struct LogoWant: Hashable {
    let path: String
    let pixels: Int
}

extension TitleLogo {
    /// The picture asked for in a box `maxWidth` × `maxHeight` (`maxHeight`
    /// grown with the text by `textScale`, up to `maxTextScale`), on a
    /// screen of `displayScale`: what `TitleLogoView` draws, and what a
    /// banner fetches ahead of its turn.
    func want(maxWidth: CGFloat, maxHeight: CGFloat, textScale: CGFloat, displayScale: CGFloat) -> LogoWant {
        let height = maxHeight * min(textScale, TitleLogo.maxTextScale)
        let drawn = size(maxWidth: Double(maxWidth), maxHeight: Double(height))
        return LogoWant(path: path, pixels: ImageLoader.pixels(points: drawn.width, scale: Double(displayScale)))
    }
}

/// A logo's slot: `TitleLogo.size` of its shape in a box `maxWidth` ×
/// `maxHeight`, no wider than the room offered, `content` filling it.
private struct LogoSlot<Content: View>: View {
    let aspect: Double?
    let maxWidth: CGFloat
    let maxHeight: CGFloat
    @ViewBuilder let content: () -> Content

    var body: some View {
        SlotLayout(aspect: aspect, maxWidth: maxWidth, maxHeight: maxHeight).callAsFunction(content)
    }
}

private struct SlotLayout: Layout {
    let aspect: Double?
    let maxWidth: CGFloat
    let maxHeight: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let room = min(maxWidth, proposal.width ?? maxWidth)
        let size = TitleLogo.size(aspect: aspect, maxWidth: Double(room), maxHeight: Double(maxHeight))
        return CGSize(width: size.width, height: size.height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for subview in subviews {
            subview.place(at: bounds.origin, proposal: ProposedViewSize(bounds.size))
        }
    }
}
