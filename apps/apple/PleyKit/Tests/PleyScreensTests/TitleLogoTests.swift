import Foundation
import PleyModel
import PleyScreens
import Testing

/// Title logos are sized, asked for and shown as on the web and the other apps.
@Suite struct TitleLogoTests {
    private func item(_ kind: ItemKind, logo: String? = "/api/items/1/images/logo?v=50",
                      aspect: Double? = 3.2) -> ItemSummary {
        var item = ItemSummary(id: 1, libraryId: 1, kind: kind, title: "Heat")
        item.logoUrl = logo
        item.logoAspect = aspect
        return item
    }

    private func close(_ size: (width: Double, height: Double), _ width: Double, _ height: Double) -> Bool {
        abs(size.width - width) < 0.01 && abs(size.height - height) < 0.01
    }

    @Test func aMoviesAndAShowsLogoIsAskedForTheScreensTone() {
        #expect(TitleLogo(item(.movie), dark: true)?.path == "/api/items/1/images/logo?v=50&on=dark")
        #expect(TitleLogo(item(.show), dark: false)?.path == "/api/items/1/images/logo?v=50&on=light")
        #expect(TitleLogo(item(.movie), dark: true)?.aspect == 3.2)
        #expect(TitleLogo(item(.movie, aspect: nil), dark: true)?.aspect == nil)
        #expect(TitleLogo.path("/api/items/1/images/logo", dark: true) == "/api/items/1/images/logo?on=dark")
    }

    @Test func episodesSeasonsAndTitlesWithoutOneShowTheirTitleInWords() {
        // An episode and a season carry their show's logo, but their pages are headed by their own titles.
        #expect(TitleLogo(item(.episode), dark: true) == nil)
        #expect(TitleLogo(item(.season), dark: true) == nil)
        #expect(TitleLogo(item(.movie, logo: nil), dark: true) == nil)
        #expect(TitleLogo(item(.movie, logo: ""), dark: true) == nil)
    }

    @Test func anEpisodeShowsItsShowsLogoWhereItsShowsNameIsTheTitle() {
        // Home's banner: an episode is named by its show, whose logo the episode carries.
        var episode = item(.episode, logo: "/api/items/7/images/logo?v=2")
        episode.grandparentTitle = "Severance"
        let info = HomeInfo(episode, detail: nil)
        #expect(info.namesShow && info.title == "Severance")
        #expect(TitleLogo(episode, dark: true, show: info.namesShow)?.path == "/api/items/7/images/logo?v=2&on=dark")
        #expect(TitleLogo(item(.season), dark: false, show: true) != nil)
        // An episode without its show's name keeps its own title, in words.
        let bare = item(.episode)
        #expect(!HomeInfo(bare, detail: nil).namesShow)
        #expect(TitleLogo(bare, dark: true, show: HomeInfo(bare, detail: nil).namesShow) == nil)
        #expect(!HomeInfo(item(.movie), detail: nil).namesShow)
        // Only a title's own kinds carry a show's logo.
        #expect(TitleLogo(item(.track), dark: true, show: true) == nil)
    }

    @Test func anEmblemAndAWordmarkWeighAboutTheSame() {
        // The phone's page, 300 × 96: a wordmark as wide as the box, an emblem as tall.
        #expect(close(TitleLogo.size(aspect: 8, maxWidth: 300, maxHeight: 96), 300, 37.5))
        #expect(close(TitleLogo.size(aspect: 1, maxWidth: 300, maxHeight: 96), 96, 96))
        // A usual one, held to half the box's area at its shape: √(0.5 · 300 · 96 · 3).
        #expect(close(TitleLogo.size(aspect: 3, maxWidth: 300, maxHeight: 96), 207.85, 69.28))
        // Apple TV's, 720 × 200.
        #expect(close(TitleLogo.size(aspect: 4, maxWidth: 720, maxHeight: 200), 536.66, 134.16))
    }

    @Test func anUnmeasuredLogoIsTakenAsThreeToOneAndShapesAreHeldInRange() {
        #expect(close(TitleLogo.size(aspect: nil, maxWidth: 420, maxHeight: 132), 288.38, 96.13))
        #expect(close(TitleLogo.size(aspect: 20, maxWidth: 300, maxHeight: 96), 300, 37.5))
        #expect(close(TitleLogo.size(aspect: 0.2, maxWidth: 300, maxHeight: 96), 76.8, 96))
        // Less room makes it smaller, never taller than the box.
        #expect(close(TitleLogo.size(aspect: 8, maxWidth: 200, maxHeight: 96), 200, 25))
        #expect(close(TitleLogo.size(aspect: 3, maxWidth: 0, maxHeight: 96), 0, 0))
    }

    @Test func aCachedLogoShowsAtOnceAndOneThatFailedShowsTheWords() {
        #expect(TitleLogo.start(cached: true, missed: false) == .logo)
        #expect(TitleLogo.start(cached: true, missed: true) == .logo)
        #expect(TitleLogo.start(cached: false, missed: true) == .words)
        #expect(TitleLogo.start(cached: false, missed: false) == .waiting)
    }

    @Test func aLateLogoKeepsItsSlotUnderTheWordsAndAFailedOneLetsItGo() {
        #expect(TitleLogo.phase(here: false, late: false, missed: false) == .waiting)
        // Late: the words, in the slot's height, until it comes.
        #expect(TitleLogo.phase(here: false, late: true, missed: false) == .late)
        #expect(TitleLogo.phase(here: true, late: true, missed: false) == .logo)
        // Failed after it was late: the words alone.
        #expect(TitleLogo.phase(here: false, late: true, missed: true) == .words)
    }
}
