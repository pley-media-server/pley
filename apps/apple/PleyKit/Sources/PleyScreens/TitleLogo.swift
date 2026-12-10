import Foundation
import PleyModel

/// A movie's or show's title drawn as a picture, shown in place of its
/// title in words on its page and in Home's banner, as on the web and the
/// other apps (docs/APPLE.md, "Title logos"). The title in words stays
/// the fallback: when there is no logo, while one is slow, and when one
/// fails.
public struct TitleLogo: Hashable, Sendable {
    /// Server path of the picture, for a screen of the tone it was made with.
    public let path: String
    /// Width ÷ height as the server measured it; `nil` until it has.
    public let aspect: Double?

    /// The width ÷ height assumed for a logo not measured yet.
    public static let assumedAspect = 3.0
    /// The shapes a logo's slot takes, from a square emblem to a long wordmark.
    public static let aspects = 0.8...8.0
    /// How long the slot waits, empty, for a logo that isn't in the cache
    /// before the title shows in words.
    public static let waitSeconds = 0.4
    /// A logo's fade in, and the cross-fade from the words to one that came late.
    public static let fadeSeconds = 0.2
    /// The same on Apple TV.
    public static let tvFadeSeconds = 0.15
    /// How much larger text makes the box, at most.
    public static let maxTextScale = 1.3

    /// `item`'s logo where its name is shown, for a screen that is `dark`
    /// or light: a movie's or a show's own. An episode and a season carry
    /// their show's, so theirs only where `show` says the show's name is
    /// what is shown, as Home's banner shows for an episode
    /// (`HomeInfo.namesShow`); their pages are headed by their own title,
    /// with the show's name in the line above it, which stays in words.
    public init?(_ item: ItemSummary, dark: Bool, show: Bool = false) {
        let names = switch item.kind {
        case .movie, .show: true
        case .season, .episode: show
        default: false
        }
        guard names, let url = item.logoUrl, !url.isEmpty else { return nil }
        self.init(path: Self.path(url, dark: dark), aspect: item.logoAspect)
    }

    public init(path: String, aspect: Double?) {
        self.path = path
        self.aspect = aspect
    }

    /// `url` asked for a screen that is `dark` or light: the server turns
    /// a logo around that would vanish on it (black on dark, white on light).
    public static func path(_ url: String, dark: Bool) -> String {
        url + (url.contains("?") ? "&" : "?") + "on=" + (dark ? "dark" : "light")
    }

    /// The logo's size in a box `maxWidth` × `maxHeight`: as wide as the
    /// box allows, as tall, and no larger in area than half the box at its
    /// shape, so a square emblem and a long wordmark weigh about the same.
    public static func size(aspect: Double?, maxWidth: Double, maxHeight: Double) -> (width: Double, height: Double) {
        let a = min(max(aspect ?? assumedAspect, aspects.lowerBound), aspects.upperBound)
        let width = max(0, min(maxWidth, maxHeight * a, (0.5 * maxWidth * maxHeight * a).squareRoot()))
        return (width, width / a)
    }

    /// The size of this logo in a box `maxWidth` × `maxHeight`.
    public func size(maxWidth: Double, maxHeight: Double) -> (width: Double, height: Double) {
        Self.size(aspect: aspect, maxWidth: maxWidth, maxHeight: maxHeight)
    }

    /// What the title's place shows.
    public enum Phase: Hashable, Sendable {
        /// The logo's slot, empty, while it comes (`waitSeconds` at most).
        case waiting
        /// The logo.
        case logo
        /// The title in words, for a logo that is late: held to the slot's
        /// height, so the page doesn't move when the logo comes.
        case late
        /// The title in words, alone: there is no logo, or it failed.
        case words
    }

    /// What shows first: the logo at once when it is in the cache, the
    /// words at once when it failed before, else the empty slot.
    public static func start(cached: Bool, missed: Bool) -> Phase {
        phase(here: cached, late: false, missed: missed)
    }

    /// What shows: the logo once it is `here`, the words alone once it
    /// `missed` (failed, now or before), the words in its slot's height
    /// once it is `late`, else the empty slot.
    public static func phase(here: Bool, late: Bool, missed: Bool) -> Phase {
        here ? .logo : missed ? .words : late ? .late : .waiting
    }
}
