// The menus are UIKit's: these run on the iOS and tvOS simulators
// (`xcodebuild test -scheme PleyKit-Package`), and are empty on the Mac.
#if os(iOS) || os(tvOS)
import AVKit
import PleyData
import PleyPlayer
@testable import PleyPlayerViews
import Testing
import UIKit

@MainActor
@Suite struct PlayerMenusTests {
    private var qualities: [MenuChoice] {
        [MenuChoice(id: MenuChoice.original, label: "Original", detail: "The file as it is", selected: true),
         MenuChoice(id: "auto", label: "Automatic", detail: "Up to 1080p"),
         MenuChoice(id: "720p", label: "720p", detail: "4 Mbps")]
    }

    @Test func theCheckedQualityKeepsItsSecondLine() throws {
        var picked: [String] = []
        var actions = PlayerMenus.Actions()
        actions.quality = { picked.append($0) }
        let menu = PlayerMenus.quality(qualities, actions)
        let rows = try #require(menu.children as? [UIAction])
        #expect(rows.map(\.title) == ["Original", "Automatic", "720p"])
        #expect(rows.allSatisfy { $0.subtitle != nil })
        // No row is `.on`: a checked row would lose its second line.
        #expect(rows.allSatisfy { $0.state == .off })
        #expect(rows[0].image != nil)
        #expect(rows[1].image == nil && rows[2].image == nil)
        #expect(rows[0].accessibilityLabel == "Original, The file as it is, selected")
        #expect(rows[1].accessibilityLabel == nil)
    }

    @Test func audioAndSubtitlesAreCheckedTheSameWay() throws {
        var state = PlayerState()
        state.audio = [MenuChoice(id: "1", label: "English (AAC Stereo)", selected: true),
                       MenuChoice(id: "2", label: "French (AC3 5.1)")]
        state.subtitles = [MenuChoice(id: MenuChoice.off, label: "Off"),
                           MenuChoice(id: "3", label: "English (SRT)", detail: "Drawn by Pley", selected: true)]
        var subtitle: [Int?] = []
        var actions = PlayerMenus.Actions()
        actions.subtitle = { subtitle.append($0) }
        let audio = try #require(PlayerMenus.audio(state.audio, actions).children as? [UIAction])
        #expect(audio.allSatisfy { $0.state == .off })
        #expect(audio.map { $0.image != nil } == [true, false])
        let menu = PlayerMenus.subtitles(state, actions)
        let tracks = try #require((menu.children.first as? UIMenu)?.children as? [UIAction])
        #expect(tracks.allSatisfy { $0.state == .off })
        #expect(tracks[1].subtitle == "Drawn by Pley")
        #expect(tracks.map { $0.image != nil } == [false, true])
    }

    @Test func speedChecksTheOnePlayingAndSaysItBeside() throws {
        var state = PlayerState()
        state.speed = 1.5
        var picked: [Double] = []
        var actions = PlayerMenus.Actions()
        actions.speed = { picked.append($0) }
        let menu = PlayerMenus.speed(state, actions)
        #expect(menu.title == "Speed")
        #expect(menu.subtitle == "1.5×")
        let rows = try #require(menu.children as? [UIAction])
        #expect(rows.map(\.title) == ["0.5×", "0.75×", "1×", "1.25×", "1.5×", "2×"])
        #expect(rows.map { $0.image != nil } == [false, false, false, false, true, false])
    }

    @Test func findSubtitlesIsLastInSubtitlesWhileItStreams() throws {
        var state = PlayerState()
        state.subtitles = [MenuChoice(id: MenuChoice.off, label: "Off", selected: true)]
        var opened = 0
        var actions = PlayerMenus.Actions()
        actions.findSubtitles = { opened += 1 }
        // Not streamed from the server (or nothing playing yet): no search.
        #expect(PlayerMenus.findSubtitles(state, actions) == nil)
        state.canFindSubtitles = true
        let menu = PlayerMenus.subtitles(state, actions)
        let find = try #require(menu.children.last as? UIAction)
        #expect(find.title == "Find Subtitles…")
        // Without a screen to open the search, it isn't offered.
        #expect(PlayerMenus.findSubtitles(state, PlayerMenus.Actions()) == nil)
    }

    @Test func theStyleIsInSubtitlesWhileTextSubtitlesShow() throws {
        var state = PlayerState()
        state.subtitles = [MenuChoice(id: MenuChoice.off, label: "Off"), MenuChoice(id: "2", label: "English",
                                                                                     selected: true)]
        state.subtitleStyle = SubtitleOverrides(size: .p125)
        let actions = PlayerMenus.Actions()
        // Pictures, or Off: no style.
        #expect(PlayerMenus.subtitleStyle(state, actions) == nil)
        state.textSubtitles = true
        let style = try #require(PlayerMenus.subtitleStyle(state, actions))
        #expect((PlayerMenus.subtitles(state, actions).children.last as? UIMenu)?.title == "Subtitle style")
        let menus = style.children.compactMap { $0 as? UIMenu }
        #expect(menus.map(\.title) == ["Size", "Background", "Font", "Position"])
        #expect(menus.map(\.subtitle) == ["125 %", "System", "System", "Bottom"])
        let sizes = try #require(menus.first?.children as? [UIAction])
        #expect(sizes.filter { $0.image != nil }.map(\.title) == ["125 %"])
        let position = try #require(menus.last?.children as? [UIAction])
        #expect(position.map(\.title) == ["Bottom", "Raised 5 %", "Raised 10 %", "Raised 15 %"])
    }

    @Test func shuffleIsAToggleForAShowsEpisode() throws {
        var state = PlayerState()
        let actions = PlayerMenus.Actions()
        // A movie, or an episode of a collection or a playlist: none.
        #expect(PlayerMenus.shuffle(state, actions) == nil)
        state.canShuffle = true
        let off = try #require(PlayerMenus.shuffle(state, actions))
        #expect(off.title == "Shuffle" && off.state == .off)
        state.shuffled = true
        let on = try #require(PlayerMenus.shuffle(state, actions))
        #expect(on.state == .on)
    }

    #if os(tvOS)
    @Test func skipIsAContextualActionByItselfThenOnlyWithTheTransportBar() {
        var state = PlayerState()
        state.skipLabel = "Skip Intro"
        state.skipAlone = true
        // Its first 8 seconds: there without the transport bar, so it has the focus and OK skips.
        #expect(PlayerSurface.contextualActions(state, nil, transportBar: false).list.map(\.title) == ["Skip Intro"])
        // Then nothing over the video, so the remote acts on it; with the transport bar, Skip is back.
        state.skipAlone = false
        #expect(PlayerSurface.contextualActions(state, nil, transportBar: false).list.isEmpty)
        #expect(PlayerSurface.contextualActions(state, nil, transportBar: true).list.map(\.title) == ["Skip Intro"])
        // Up Next's buttons show whatever Skip's time.
        state.upNext = UpNextCard(itemId: 2, title: "Two", heading: "Up next", secondsLeft: 8)
        #expect(PlayerSurface.contextualActions(state, nil, transportBar: false).list.map(\.title)
            == ["Play Next (8)", "Cancel"])
    }

    @Test func theTransportBarBringsSkipBackAndTakesItAway() {
        let controller = AVPlayerViewController()
        let coordinator = PlayerSurface.Coordinator()
        coordinator.state.skipLabel = "Skip Credits"
        coordinator.state.skipAlone = true
        coordinator.showActions(on: controller)
        #expect(controller.contextualActions.map(\.title) == ["Skip Credits"])
        // The 8 seconds end with the transport bar hidden: Skip goes, and the focus with it.
        coordinator.state.skipAlone = false
        coordinator.showActions(on: controller)
        #expect(controller.contextualActions.isEmpty)
        coordinator.transportBarChanged(true, on: controller)
        #expect(controller.contextualActions.map(\.title) == ["Skip Credits"])
        coordinator.transportBarChanged(false, on: controller)
        #expect(controller.contextualActions.isEmpty)
    }
    #endif

    #if os(iOS)
    @Test func theOptionsMenuHoldsEverySection() {
        var state = PlayerState()
        state.qualities = qualities
        state.audio = [MenuChoice(id: "1", label: "English", selected: true), MenuChoice(id: "2", label: "French")]
        state.subtitles = [MenuChoice(id: MenuChoice.off, label: "Off", selected: true)]
        state.chapters = [ChapterChoice(index: 0, title: "Prologue", startMs: 0, current: true)]
        let menu = PlayerMenus.options(state, PlayerMenus.Actions())
        let titles = menu.children.compactMap { ($0 as? UIMenu)?.title }
        #expect(titles == ["Quality", "Audio", "Subtitles", "Speed", "Chapters", "Details"])
        // Text subtitles add their style after them.
        state.textSubtitles = true
        let styled = PlayerMenus.options(state, PlayerMenus.Actions()).children.compactMap { ($0 as? UIMenu)?.title }
        #expect(styled == ["Quality", "Audio", "Subtitles", "Subtitle style", "Speed", "Chapters", "Details"])
        // An episode of a show: Shuffle after Speed.
        state.canShuffle = true
        let shuffle = PlayerMenus.options(state, PlayerMenus.Actions()).children.map(\.title)
        #expect(shuffle.firstIndex(of: "Shuffle") == shuffle.firstIndex(of: "Speed").map { $0 + 1 })
        let quality = menu.children.first as? UIMenu
        #expect(quality?.options.contains(.displayInline) == true)
        #expect((quality?.children as? [UIAction])?.allSatisfy { $0.subtitle != nil && $0.state == .off } == true)
    }
    #endif
}
#endif
