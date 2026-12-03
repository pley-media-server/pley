import PleyModel
import PleyPlayerViews
import SwiftUI

/// Focus as the other TV apps show it (Android TV, Samsung, Roku): a ring
/// in the theme's accent around the tile with the focus, a little away
/// from it, in place of tvOS's lift and shine. It comes in over 150 ms,
/// eased out, and goes over 120 ms, eased in (at once under Reduce Motion).
struct OutlineCardStyle: ButtonStyle {
    /// The tile's corner; the ring follows it.
    var corner: CGFloat = Metrics.corner
    /// A round tile (a person's photo): the ring is round too.
    var round = false

    func makeBody(configuration: Configuration) -> some View {
        Look(configuration: configuration, corner: corner, round: round)
    }

    /// How far the ring sits outside the tile, and how wide it is.
    static let gap: CGFloat = 6
    static let ring: CGFloat = 5

    private struct Look: View {
        let configuration: Configuration
        let corner: CGFloat
        let round: Bool
        @Environment(\.isFocused) private var focused
        @Environment(\.palette) private var palette
        @Environment(\.accessibilityReduceMotion) private var reduceMotion

        var body: some View {
            let outset = OutlineCardStyle.gap + OutlineCardStyle.ring
            configuration.label
                .clipShape(shape(corner))
                .overlay {
                    // Stroked inside its edge, so the ring is all outside the tile.
                    shape(corner + outset)
                        .inset(by: OutlineCardStyle.ring / 2)
                        .stroke(palette[.accent], lineWidth: OutlineCardStyle.ring)
                        .padding(-outset)
                        .opacity(focused ? 1 : 0)
                }
                .scaleEffect(configuration.isPressed ? 0.97 : 1)
                .animation(reduceMotion ? nil : focused ? .easeOut(duration: 0.15) : .easeIn(duration: 0.12),
                           value: focused)
        }

        private func shape(_ radius: CGFloat) -> RoundedRectangle {
            // A circle is a square rounded all the way.
            RoundedRectangle(cornerRadius: round ? 10_000 : radius, style: .continuous)
        }
    }
}

extension ButtonStyle where Self == OutlineCardStyle {
    /// A tile, ringed in the accent while it has the focus.
    static var outlineCard: OutlineCardStyle { OutlineCardStyle() }
    /// A round tile (a person's photo), ringed in the accent while it has the focus.
    static var outlineCircle: OutlineCardStyle { OutlineCardStyle(round: true) }
}
