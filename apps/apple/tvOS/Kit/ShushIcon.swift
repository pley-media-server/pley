import PleyModel
import PleyScreens
import SwiftUI

/// A finger to the lips, the mark of a title whose spoilers are hidden
/// (`ShushMark`, the web's `ShushIcon`): `size` points square, stroked in
/// the foreground style with round caps and joins. VoiceOver skips it:
/// what holds it says "Spoilers hidden".
struct ShushIcon: View {
    let size: CGFloat
    /// The stroke on the mark's 24 grid; the web's tags draw it at 2.25.
    var weight: CGFloat = ShushMark.strokeWidth

    var body: some View {
        ShushShape()
            .stroke(style: StrokeStyle(lineWidth: weight * size / ShushMark.grid, lineCap: .round, lineJoin: .round))
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }
}

/// `ShushMark`'s path, scaled from its grid to the largest square that
/// fits, in the middle.
struct ShushShape: Shape {
    func path(in rect: CGRect) -> Path {
        let scale = min(rect.width, rect.height) / ShushMark.grid
        let side = ShushMark.grid * scale
        let place = CGAffineTransform(translationX: rect.midX - side / 2, y: rect.midY - side / 2)
            .scaledBy(x: scale, y: scale)
        return Path(ShushMark.path).applying(place)
    }
}

/// "Spoilers hidden" after a title's quality tags, its mark first; the
/// line of facts gives it their tag.
struct SpoilersHiddenLabel: View {
    var body: some View {
        HStack(spacing: 6) {
            ShushIcon(size: 26, weight: 2.25)
            Text(Words.spoilersHidden)
        }
    }
}
