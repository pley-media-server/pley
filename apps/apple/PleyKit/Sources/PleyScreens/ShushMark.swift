import CoreGraphics

/// A finger to the lips: the mark of a title whose spoilers are hidden,
/// Pley's own drawing, as the web draws it (apps/web
/// `components/ShushIcon.tsx`) on a 24 grid, stroked `strokeWidth` wide
/// with round caps and joins and never filled. The SVG's arcs and relative
/// curves are written out as absolute points, so the screens stroke one
/// path built once.
public enum ShushMark {
    /// The side of the grid it is drawn on.
    public static let grid: CGFloat = 24
    /// Its stroke's width on the grid.
    public static let strokeWidth: CGFloat = 2

    /// The mark on its grid, for the screens to scale and stroke.
    public static var path: CGPath { built.path }

    private static let built = BuiltPath(path: make())

    private static func make() -> CGPath {
        func at(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: x, y: y) }
        let path = CGMutablePath()

        // The finger, its tip a half circle over the top, and the fist under
        // it, knuckles out: `M10 21V5a2 2 0 0 1 4 0v8h2.5`, three
        // `a1.33 1.33 0 0 1 0 2.67` (the last 2.66), then `Z`. An SVG arc
        // too small for its chord grows to span it, so each knuckle is a
        // half circle across its own height. `clockwise: false` is a rising
        // angle, which runs clockwise on a screen, y down, as the SVG's
        // sweep flag 1 does.
        path.move(to: at(10, 21))
        path.addLine(to: at(10, 5))
        path.addArc(center: at(12, 5), radius: 2, startAngle: .pi, endAngle: 2 * .pi, clockwise: false)
        path.addLine(to: at(14, 13))
        path.addLine(to: at(16.5, 13))
        let knuckles: [(top: CGFloat, bottom: CGFloat)] = [(13, 15.67), (15.67, 18.34), (18.34, 21)]
        for knuckle in knuckles {
            path.addArc(center: at(16.5, (knuckle.top + knuckle.bottom) / 2),
                        radius: (knuckle.bottom - knuckle.top) / 2,
                        startAngle: -.pi / 2, endAngle: .pi / 2, clockwise: false)
        }
        path.closeSubpath()
        // Between the knuckles: `M14 15.67h2.5M14 18.33h2.5`.
        path.move(to: at(14, 15.67))
        path.addLine(to: at(16.5, 15.67))
        path.move(to: at(14, 18.33))
        path.addLine(to: at(16.5, 18.33))

        // The lips either side of it:
        // `M10 7.6C8.9 6.6 8 5.8 6.7 5.8c-1.8 0-3.4 2-4.95 4.7c1.6 3.2 4.6 5.4 8.25 5.6`
        path.move(to: at(10, 7.6))
        path.addCurve(to: at(6.7, 5.8), control1: at(8.9, 6.6), control2: at(8, 5.8))
        path.addCurve(to: at(1.75, 10.5), control1: at(4.9, 5.8), control2: at(3.3, 7.8))
        path.addCurve(to: at(10, 16.1), control1: at(3.35, 13.7), control2: at(6.35, 15.9))
        // `M14 7.6c1.1-1 2-1.8 3.3-1.8c1.8 0 3.4 2 4.95 4.7c-1.2 1.75-2.65 2.9-4.5 3.4`
        path.move(to: at(14, 7.6))
        path.addCurve(to: at(17.3, 5.8), control1: at(15.1, 6.6), control2: at(16, 5.8))
        path.addCurve(to: at(22.25, 10.5), control1: at(19.1, 5.8), control2: at(20.7, 7.8))
        path.addCurve(to: at(17.75, 13.9), control1: at(21.05, 12.25), control2: at(19.6, 13.4))
        // And the line between them: `M5.5 11.1q2.25.3 4.5.25M14 11.35q2.25-.05 4.5-.3`.
        path.move(to: at(5.5, 11.1))
        path.addQuadCurve(to: at(10, 11.35), control: at(7.75, 11.4))
        path.move(to: at(14, 11.35))
        path.addQuadCurve(to: at(18.5, 11.05), control: at(16.25, 11.3))
        return path
    }
}

/// `ShushMark`'s path, kept for every draw.
private struct BuiltPath: @unchecked Sendable {
    // Unchecked Sendable: its path is built once and never changed.
    let path: CGPath
}
