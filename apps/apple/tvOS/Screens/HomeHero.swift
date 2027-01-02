import PleyData
import PleyModel
import PleyPlayerViews
import PleyScreens
import SwiftUI

/// The buttons of Home's banner, for the focus.
enum HomeHeroButton: Hashable {
    case play, myList, details
}

/// Home's hero on Apple TV, as the other TV apps draw it (Android TV's,
/// Samsung's): one featured title at a time, over its backdrop behind the
/// whole of Home, with why it is there ("NEW IN MOVIES"), its title, its
/// facts with the rating and quality boxed, its summary, and Play (Resume
/// while part played), Details and My List, with a dash for each title
/// beside them. Home opens with the focus on Play. Right from My List
/// turns to the next title, and Left from Play goes to the rail; it turns
/// by itself every 9 s while it shows, except under Reduce Motion. Once the focus goes down to the rows, the banner
/// gives its room to the info block and its words hide, but its buttons
/// stay where they are, so up from the first row comes back to it. A
/// title with a logo shows it in place of its title in words, and the
/// next title's backdrop and logo are fetched while one shows, so a turn
/// shows them at once.
struct HomeHero: View {
    let app: AppModel
    let titles: [FeaturedTitle]
    /// The title showing: kept by Home, so it stays while the rows have the focus.
    @Binding var index: Int
    /// Whether the banner shows, rather than the info block over the rows.
    let shows: Bool
    var focus: FocusState<HomeHeroButton?>.Binding
    @ObservedObject private var actions: ItemActionsModel
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    /// The theme, whose background the words' shadow is.
    @Environment(\.palette) private var palette
    @Environment(\.displayScale) private var displayScale
    /// As `TitleLogoView` grows the logo's box with the text.
    @ScaledMetric(relativeTo: .title) private var textScale: CGFloat = 1

    init(app: AppModel, titles: [FeaturedTitle], index: Binding<Int>, shows: Bool,
         focus: FocusState<HomeHeroButton?>.Binding) {
        self.app = app
        self.titles = titles
        _index = index
        self.shows = shows
        self.focus = focus
        _actions = ObservedObject(wrappedValue: app.actions)
    }

    /// The banner's height while it shows: the first row peeks out below it.
    /// Its words give up lines rather than push the buttons into the first row.
    static let height: CGFloat = 560

    private var current: FeaturedTitle { titles[min(index, titles.count - 1)] }

    var body: some View {
        let title = current
        VStack(alignment: .leading, spacing: 0) {
            // Gone, not only unseen, while the rows have the focus: the buttons
            // then sit at the bottom of the info block's room, just above the rows.
            if shows { words(title) }
            Spacer(minLength: 0)
            // The dashes beside the buttons, as the other TV apps have them. The buttons
            // and the dashes have their room first; the words take what is left.
            HStack(spacing: 48) {
                buttons(title)
                dashes
                    .opacity(titles.count > 1 ? 1 : 0)
            }
            .opacity(shows ? 1 : 0)
            // While the banner shows, its own padding keeps it a row's spacing above the rows.
            .padding(.bottom, shows ? 0 : 24)
            .layoutPriority(1)
        }
        .padding(.horizontal, Metrics.gutter)
        .padding(.top, 20)
        // As far from the first row's heading as the rows are from each other.
        .padding(.bottom, shows ? Metrics.rowSpacing : 0)
        .frame(maxWidth: .infinity, alignment: .leading)
        .animation(Motion.animation(.easeInOut(duration: 0.35), reduced: reduceMotion), value: index)
        .task(id: "\(index) \(shows) \(titles.map(\.id))") { await turnLater() }
        .task(id: "\(index) \(titles.map(\.id))") { await prefetchNext() }
        .focusSection()
        .accessibilityIdentifier("home.hero")
    }

    private func words(_ title: FeaturedTitle) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(title.kicker)
                .font(.callout.weight(.semibold))
                .textCase(.uppercase)
                .tracking(4)
                .foregroundStyle(palette[.fg].opacity(0.85))
            TitleLogoView(app: app, logo: logo(title), title: title.info.title, maxWidth: Self.logoBox.width,
                          maxHeight: Self.logoBox.height) {
                Text(title.info.title)
                    .font(.system(size: 76, weight: .bold))
                    .lineLimit(2)
                    .minimumScaleFactor(0.6)
            }
            if !title.info.parts.isEmpty {
                FactsLine(parts: title.info.parts)
            }
            if !title.info.summary.isEmpty {
                Text(title.info.summary)
                    .font(.callout)
                    .lineLimit(3)
                    .padding(.top, 4)
            }
        }
        .frame(maxWidth: 1000, alignment: .leading)
        // Readable over the parts of a backdrop the scrim doesn't fade enough.
        .shadow(color: palette[.bg].opacity(0.6), radius: 8)
        // Another title's words fade in, at once under Reduce Motion.
        .id(title.id)
        .transition(.opacity)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("home.hero.title")
    }

    /// The box a title's logo is drawn in.
    private static let logoBox = CGSize(width: 720, height: 200)

    /// `title`'s logo (an episode's show's, as its show's name is the title here), for the theme's
    /// background, which the backdrop fades into behind the words.
    private func logo(_ title: FeaturedTitle) -> TitleLogo? {
        TitleLogo(title.item, dark: !palette.light, show: title.info.namesShow)
    }

    /// The next title's logo and backdrop (Home's, as wide as the screen,
    /// so at the widest a backdrop is asked for).
    private func prefetchNext() async {
        guard titles.count > 1 else { return }
        let next = titles[(min(index, titles.count - 1) + 1) % titles.count]
        if let logo = logo(next) {
            let want = logo.want(maxWidth: Self.logoBox.width, maxHeight: Self.logoBox.height, textScale: textScale,
                                 displayScale: displayScale)
            _ = try? await app.images.image(path: want.path, widthPx: want.pixels)
        }
        guard !Task.isCancelled, !next.backdrop.isEmpty else { return }
        _ = try? await app.images.image(path: next.backdrop, widthPx: ImageLoader.deviceBackdropLimit)
    }

    private func buttons(_ title: FeaturedTitle) -> some View {
        let play: ItemAction = title.inProgress ? .resume : .play
        let listed = actions.listed?.contains(title.id) == true
        let listAction: ItemAction = listed ? .removeFromMyList : .addToMyList
        // Play, Details and My List; Right from My List turns to the next title,
        // and Left from Play goes to the rail.
        return HStack(spacing: 24) {
            Button {
                ItemActionsMenu.run(app, play, on: title.item)
            } label: {
                Label(play.title, systemImage: "play.fill")
            }
            .buttonStyle(.pleyPrimary)
            .focused(focus, equals: .play)
            // VoiceOver says which title Play plays, and which of how many it is.
            .accessibilityValue(Text(verbatim: title.info.title))
            .accessibilityHint(titles.count > 1 ? Text("\(index + 1) of \(titles.count)") : Text(verbatim: ""))
            .accessibilityIdentifier("home.hero.play")
            Button {
                app.shell.open(item: title.item)
            } label: {
                Image(systemName: "info.circle")
            }
            .buttonStyle(.pleyIcon)
            .focused(focus, equals: .details)
            .accessibilityLabel("Details")
            .accessibilityIdentifier("home.hero.details")
            Button {
                ItemActionsMenu.run(app, listAction, on: title.item)
            } label: {
                Image(systemName: listed ? "checkmark" : "plus")
            }
            .buttonStyle(.pleyIcon)
            .focused(focus, equals: .myList)
            .onMoveCommand { if $0 == .right { turn(by: 1) } }
            .accessibilityLabel(listAction.title)
            .accessibilityIdentifier("home.hero.myList")
        }
    }

    /// Which title shows, of how many: a dash each, the one showing longer and in the text's color.
    private var dashes: some View {
        HStack(spacing: 16) {
            ForEach(titles.indices, id: \.self) { at in
                Capsule()
                    .fill(at == index ? palette[.fg] : palette[.subtle].opacity(0.7))
                    .frame(width: at == index ? 72 : 28, height: 6)
            }
        }
        .accessibilityHidden(true)
    }

    private func turn(by step: Int) {
        guard titles.count > 1 else { return }
        index = (index + step + titles.count) % titles.count
    }

    /// The next title after `Featured.turnSeconds` while the banner shows,
    /// except under Reduce Motion. The wait starts over with each turn.
    private func turnLater() async {
        guard shows, !reduceMotion, titles.count > 1 else { return }
        try? await Task.sleep(for: .seconds(Featured.turnSeconds))
        guard !Task.isCancelled else { return }
        turn(by: 1)
    }
}
