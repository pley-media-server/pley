import PleyModel
import PleyPlayerViews
import PleyScreens
import SwiftUI

extension SettingsSections {
    /// Appearance (docs/THEMES.md, "In every app"): the nine themes, each a
    /// small preview with its name and caption, in the picker's order; then
    /// the accents, Default (the theme's own) first, each a swatch in its
    /// color over the theme picked. A pick shows at once, everywhere, and
    /// is kept for this profile on this device.
    struct Appearance: View {
        @ObservedObject var app: AppModel

        var body: some View {
            let palette = app.palette
            Section {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(alignment: .top, spacing: 12) {
                        ForEach(PleyTheme.allCases, id: \.self) { theme in
                            ThemeCard(theme: theme, accent: palette.accent, picked: theme == palette.theme) {
                                app.pick(Palette(theme: theme, accent: palette.accent))
                            }
                        }
                    }
                    .padding(.vertical, 6)
                }
                .accessibilityElement(children: .contain)
                .accessibilityLabel("Theme")
                .accessibilityIdentifier("settings.theme")
                VStack(alignment: .leading, spacing: 10) {
                    Text("Accent")
                        .font(.subheadline.weight(.semibold))
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(alignment: .top, spacing: 14) {
                            ForEach([nil] + PleyAccent.allCases.map(Optional.some), id: \.self) { accent in
                                AccentSwatch(palette: Palette(theme: palette.theme, accent: accent),
                                             name: PleyAccent.name(accent), picked: accent == palette.accent) {
                                    app.pick(Palette(theme: palette.theme, accent: accent))
                                }
                                .accessibilityIdentifier("settings.accent.\(accent?.rawValue ?? "own")")
                            }
                        }
                        .padding(.vertical, 4)
                    }
                    Text("Affects buttons, links and other focal items.")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
                .padding(.vertical, 4)
            } header: {
                Text("Appearance")
            } footer: {
                Text("How Pley looks for you on this device. Each profile keeps its own.")
            }
        }
    }
}

/// A theme in the picker: a small picture of a page in its colors (its
/// background, a card on its surface, words in its text colors and a
/// button in its accent, or the accent picked), its name and caption.
private struct ThemeCard: View {
    let theme: PleyTheme
    let accent: PleyAccent?
    let picked: Bool
    let pick: () -> Void

    var body: some View {
        let palette = Palette(theme: theme, accent: accent)
        Button(action: pick) {
            VStack(alignment: .leading, spacing: 6) {
                preview(palette)
                    .overlay {
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .strokeBorder(picked ? Color.accentColor : palette[.border], lineWidth: picked ? 3 : 1)
                    }
                    .overlay(alignment: .topTrailing) {
                        if picked {
                            Image(systemName: "checkmark.circle.fill")
                                .symbolRenderingMode(.palette)
                                .foregroundStyle(.white, Color.accentColor)
                                .font(.body)
                                .padding(5)
                        }
                    }
                Text(theme.name)
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(.primary)
                    .lineLimit(1)
                Text(theme.about)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(2, reservesSpace: true)
                    .multilineTextAlignment(.leading)
            }
            .frame(width: 128, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(theme.name)
        .accessibilityValue(theme.about)
        .accessibilityAddTraits(picked ? [.isButton, .isSelected] : .isButton)
        .accessibilityIdentifier("settings.theme.\(theme.rawValue)")
    }

    private func preview(_ palette: Palette) -> some View {
        ZStack(alignment: .topLeading) {
            palette[.bg]
            VStack(alignment: .leading, spacing: 5) {
                Capsule().fill(palette[.fg]).frame(width: 52, height: 6)
                Capsule().fill(palette[.muted]).frame(width: 36, height: 5)
                Spacer(minLength: 0)
                HStack(spacing: 5) {
                    Capsule().fill(palette[.accent]).frame(width: 34, height: 12)
                    Capsule().fill(palette[.surface3]).frame(width: 22, height: 12)
                }
            }
            .padding(9)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(palette[.surface], in: RoundedRectangle(cornerRadius: 7, style: .continuous))
            .padding(8)
        }
        .frame(width: 128, height: 80)
        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
    }
}

/// An accent in the picker: a swatch in its color over the theme picked, and its name.
private struct AccentSwatch: View {
    let palette: Palette
    let name: String
    let picked: Bool
    let pick: () -> Void

    var body: some View {
        Button(action: pick) {
            VStack(spacing: 6) {
                Circle()
                    .fill(palette[.accent])
                    .frame(width: 34, height: 34)
                    .overlay {
                        if picked {
                            Image(systemName: "checkmark")
                                .font(.footnote.weight(.bold))
                                .foregroundStyle(palette[.accentFg])
                        }
                    }
                    .padding(3)
                    .overlay { Circle().strokeBorder(picked ? palette[.accent] : .clear, lineWidth: 2) }
                Text(name)
                    .font(.caption)
                    .foregroundStyle(picked ? .primary : .secondary)
                    .lineLimit(1)
            }
            .frame(minWidth: 52)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(name)
        .accessibilityAddTraits(picked ? [.isButton, .isSelected] : .isButton)
    }
}
