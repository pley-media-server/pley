//! Playlists (`TvPlaylistsScreen.kt`, `TvPlaylistParts.kt`; the TV app's `PlaylistsScreen` in
//! `playlists.tsx`): "Playlists" at (96, 27) with New playlist at the right safe edge, then every
//! playlist as a square cover five across, its wells from y 95 (the header's 40 and 28 under it),
//! captioned with its title and "12 items · 3h 12m" (and "Smart"). Focus starts on the first
//! cover, or New playlist when there are none, and comes back to the cover left.

use pley_base::{Cmd, Icon, ImageRequest, MarkGlyph, Point, Rect, Size, TextOpts};
use pley_core::format::format_duration;
use pley_core::model::{ItemKind, PlaylistKind, PlaylistList, PlaylistSummary};
use pley_core::store::snapshot_keys;
use pley_i18n::t;
use pley_kit::{Button, GridState, PosterGrid, Tile, TileKind, skeleton_row};
use pley_shell::{AppCx, AppEvent, Chrome, Load, Resource, Route, Screen};
use pley_ui::theme;
use pley_ui::{Dir, Edge, Group, Id, ImageOpts, Ui};

use crate::parts::{column_message, failed_title};

/// The header row: the title and New playlist, 40 tall from the safe line.
const HEADER_Y: f32 = theme::SAFE_Y;
const HEADER_H: f32 = theme::BUTTON_HEIGHT;
/// The grid's box: its wells 28 under the header (y 95).
pub(crate) const GRID_TOP: f32 = HEADER_Y + HEADER_H + 28.0 - theme::GRID_CONTENT_TOP;
/// Where the page's states start: 40 under the header.
const STATE_TOP: f32 = HEADER_Y + HEADER_H + 40.0;
/// The empty cover's glyph.
const GLYPH: f32 = 48.0;

/// "12 items · 3h 12m", "1 item", "0 items" (`Playlists.meta`).
pub fn playlist_meta(playlist: &PlaylistSummary) -> String {
    let count = t!("playlists.count.items", count = playlist.item_count);
    let duration = format_duration(Some(playlist.duration_ms));
    [count, duration].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// A playlist as its cover and the sheets show it: its title, its line, its pictures.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub id: i64,
    pub title: String,
    /// "12 items · 3h 12m".
    pub meta: String,
    /// The meta with " · Smart" for a smart playlist: the cover's second line.
    pub caption: String,
    pub video: bool,
    pub smart: bool,
    /// The glyph of Pley's mark on its cover without a picture: an audio playlist's tracks take
    /// music's; a video one's movies and episodes together take play.
    pub mark: MarkGlyph,
    /// The first entries' pictures at the cover's width, then at a quarter's.
    pub art: Vec<ImageRequest>,
    pub quarters: Vec<ImageRequest>,
}

impl Card {
    /// `playlist` with its pictures asked at `px` (the whole cover) and `quarter_px` (a mosaic's
    /// quarter) device pixels.
    pub fn new(cx: &AppCx, playlist: &PlaylistSummary, px: u32, quarter_px: u32) -> Card {
        let meta = playlist_meta(playlist);
        let smart = playlist.smart();
        let caption = if smart {
            [meta.as_str(), t!("playlists.list.smart")]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ")
        } else {
            meta.clone()
        };
        let ask = |w: u32| -> Vec<ImageRequest> {
            match cx.api() {
                Some(api) => playlist.artwork.iter().take(4).map(|p| api.image(p, w)).collect(),
                None => Vec::new(),
            }
        };
        let video = playlist.kind != PlaylistKind::Audio;
        Card {
            id: playlist.id,
            title: playlist.title.clone(),
            meta,
            caption,
            video,
            smart,
            mark: if video { MarkGlyph::DEFAULT } else { ItemKind::Track.mark_glyph() },
            art: ask(px),
            quarters: ask(quarter_px),
        }
    }
}

/// A playlist's square cover (`TvPlaylistArt`): a 2 × 2 mosaic of its first four entries'
/// pictures, else its first picture (the title placeholder under it), else its kind's glyph
/// (`glyph` wide, Subtle) on a Surface3 to Surface2 gradient; with the tile's hairline.
pub fn cover(ui: &mut Ui, rect: Rect, card: &Card, corner: f32, glyph: f32) {
    if card.quarters.len() >= 4 {
        ui.fill(rect, theme::surface2(), corner);
        let (w, h) = (rect.w / 2.0, rect.h / 2.0);
        for (i, req) in card.quarters.iter().take(4).enumerate() {
            let (c, r) = ((i % 2) as f32, (i / 2) as f32);
            // Each quarter reaches past the middle by the corner's radius, so its rounded inner
            // corners fall under its neighbors and only the cover's own corners show round.
            let x0 = rect.x + c * w - c * corner;
            let y0 = rect.y + r * h - r * corner;
            let quarter = Rect::new(x0, y0, w + corner, h + corner);
            ui.image(quarter, req, &ImageOpts::cover().rounded(corner));
        }
    } else if !card.art.is_empty() {
        let shown = pley_kit::first_art(ui, &card.art, pley_base::Priority::Visible);
        if shown.is_some_and(|s| s.opaque()) {
            ui.fill(rect, theme::surface2(), corner);
        } else {
            // No title on it: the tile's caption or the row beside the cover names it.
            let mark = shown.is_none().then_some(card.mark);
            pley_kit::placeholder(ui, rect, &card.title, "", mark, corner);
        }
        if let Some(s) = shown {
            ui.draw_image(rect, &s, &ImageOpts::cover().rounded(corner));
        }
    } else {
        let (a, b) = (theme::surface3(), theme::surface2());
        let mid = a.lerp(b, 0.5);
        ui.cmd(Cmd::Quad { rect, colors: [a, mid, mid, b], radius: corner });
        let icon = if card.video { Icon::ListVideo } else { Icon::ListMusic };
        let at = Rect::new(rect.center().x - glyph / 2.0, rect.center().y - glyph / 2.0, glyph, glyph);
        ui.icon(at, icon, theme::subtle());
    }
    ui.stroke(rect.expand(-0.5), theme::TILE_HAIRLINE, corner - 0.5, 1.0);
}

/// Playlists as covers five across: the Playlists page's, and a mixed library's tab.
pub(crate) struct Covers {
    list: Resource<PlaylistList>,
    cards: Vec<Card>,
    grid: GridState,
}

impl Covers {
    /// The profile's playlists, or those of a `library`.
    pub fn new(library: Option<i64>) -> Covers {
        let list = match library {
            Some(id) => Resource::new(Some(snapshot_keys::library_playlists(id)), move |api| api.library_playlists(id)),
            None => Resource::new(Some(snapshot_keys::PLAYLISTS.to_string()), |api| api.playlists()),
        };
        Covers { list, cards: Vec::new(), grid: GridState::default() }
    }

    /// Asks for what is needed and collects what came.
    pub fn update(&mut self, ui: &Ui, cx: &mut AppCx) {
        if self.list.update(cx) {
            let px = ui.image_px(TileKind::Square.size().w);
            let quarter = ui.image_px(TileKind::Square.size().w / 2.0);
            let playlists = self.list.value().map(|l| l.playlists.clone()).unwrap_or_default();
            self.cards = playlists.iter().map(|p| Card::new(cx, p, px, quarter)).collect();
        }
    }

    /// Asks again: playlists change from other pages (made, renamed, emptied, deleted) without an
    /// event from the server, so whenever they show again.
    pub fn invalidate(&mut self) {
        self.list.invalidate();
    }

    /// The cover focus starts on in the grid `grid_id`, once there are any: the one left.
    pub fn first(&self, grid_id: Id) -> Option<Id> {
        let last = self.cards.len().checked_sub(1)?;
        Some(grid_id.with(self.grid.index.min(last) as u64))
    }

    /// Draws the covers as `grid_id`, shapes while they come, or from `state_top` why there are
    /// none (`none_body`). Returns the playlist to open.
    pub fn show(&mut self, ui: &mut Ui, grid_id: Id, state_top: f32, none_body: &str) -> Option<Route> {
        match self.list.state() {
            Load::Loading => {
                skeleton_row(ui, GRID_TOP + theme::GRID_CONTENT_TOP, Size::ZERO, 0.0, TileKind::Square, 5);
                return None;
            }
            Load::Failed { error, stale: None } => {
                let title = failed_title(error, t!("playlists.list.failed"));
                let problem = error.problem();
                let r =
                    column_message(ui, ui.id("state"), state_top, title, &problem, Some(t!("playlists.list.retry")));
                if r.is_some_and(|r| r.activated) {
                    self.list.invalidate();
                }
                return None;
            }
            _ => {}
        }
        if self.cards.is_empty() {
            column_message(ui, ui.id("state"), state_top, t!("playlists.list.noneTitle"), none_body, None);
            return None;
        }
        let cards = &self.cards;
        let r = PosterGrid::new(TileKind::Square, GRID_TOP).long_press(false).show(
            ui,
            grid_id,
            &mut self.grid,
            cards.len(),
            |ui, slot| {
                let card = &cards[slot.index];
                let draw = |ui: &mut Ui, rect: Rect| cover(ui, rect, card, TileKind::Square.radius(), GLYPH);
                Tile::new(TileKind::Square, &card.title).subtitle(&card.caption).custom(&draw).paint(ui, slot);
            },
        );
        r.activated.map(|i| Route::Playlist { id: cards[i].id })
    }
}

/// The rail's Playlists page.
pub struct PlaylistsScreen {
    covers: Covers,
}

impl Default for PlaylistsScreen {
    fn default() -> Self {
        PlaylistsScreen::new()
    }
}

impl PlaylistsScreen {
    /// The page.
    pub fn new() -> PlaylistsScreen {
        PlaylistsScreen { covers: Covers::new(None) }
    }

    /// Draws "Playlists" and, unless nothing could be had, New playlist (which can't take focus
    /// until the list is known, so the first cover gets it); whether it was chosen.
    fn header(&self, ui: &mut Ui, with_button: bool, live: bool, initial: bool) -> bool {
        let title_y = HEADER_Y + (HEADER_H - theme::PAGE_TITLE.line_height) / 2.0;
        let pill = Button::pill(t!("playlists.list.new")).icon(Icon::Plus);
        let pill_w = pill.size(ui).w;
        let right = theme::CANVAS_W - theme::SAFE_X;
        let title_w = right - pill_w - 16.0 - theme::GUTTER;
        ui.text(
            Point::new(theme::GUTTER, title_y),
            t!("playlists.list.title"),
            &theme::PAGE_TITLE,
            &TextOpts::line(title_w),
            theme::fg(),
        );
        if !with_button {
            return false;
        }
        let at = Point::new(right - pill_w, HEADER_Y);
        if !live {
            pley_kit::inert(ui, |ui| pill.show(ui, Id::new("new"), at));
            return false;
        }
        let group = Group::row().edge(Dir::Left, Edge::Out).edge(Dir::Right, Edge::Stop);
        ui.group(ui.id("new-group"), group, |ui| {
            let id = ui.id("new");
            if initial {
                ui.initial_focus(id);
            }
            pill.show(ui, id, at).activated
        })
    }
}

impl Screen for PlaylistsScreen {
    fn ui(&mut self, ui: &mut Ui, cx: &mut AppCx) {
        self.covers.update(ui, cx);
        let list = &self.covers.list;
        let failed = matches!(list.state(), Load::Failed { stale: None, .. });
        let known = list.value().is_some();
        let none = known && self.covers.cards.is_empty();
        if self.header(ui, !failed, known, none) {
            cx.push(Route::NewPlaylist { item_ids: Vec::new(), smart: None });
        }
        let grid_id = ui.id("grid");
        if let Some(cover) = self.covers.first(grid_id) {
            ui.initial_focus(cover);
        }
        if let Some(playlist) = self.covers.show(ui, grid_id, STATE_TOP, t!("playlists.list.noneBody")) {
            cx.push(playlist);
        }
    }

    fn event(&mut self, event: &AppEvent, _cx: &mut AppCx) {
        if matches!(event, AppEvent::Changed | AppEvent::Shown) {
            self.covers.invalidate();
        }
    }

    fn chrome(&self) -> Chrome {
        Chrome::Rail
    }

    fn takes_focus(&self) -> bool {
        self.covers.list.value().is_some() || self.covers.list.error().is_some()
    }

    /// Its own name, for Audio Guidance to read as it opens.
    fn title(&self) -> Option<String> {
        Some(t!("playlists.list.title").into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_playlist_reads_as_on_android() {
        let p = PlaylistSummary { item_count: 12, duration_ms: 11_520_000, ..PlaylistSummary::default() };
        assert_eq!(playlist_meta(&p), "12 items · 3h 12m");
        let one = PlaylistSummary { item_count: 1, duration_ms: 0, ..PlaylistSummary::default() };
        assert_eq!(playlist_meta(&one), "1 item");
        assert_eq!(playlist_meta(&PlaylistSummary::default()), "0 items");
    }

    #[test]
    fn a_playlist_counts_in_the_language_shown() {
        use pley_i18n::{Language, with_language};
        let none = PlaylistSummary::default();
        let many = PlaylistSummary { item_count: 1200, ..PlaylistSummary::default() };
        assert_eq!(with_language(Language::Fr, || playlist_meta(&none)), "0 élément");
        assert_eq!(with_language(Language::Fr, || playlist_meta(&many)), "1\u{a0}200 éléments");
        assert_eq!(with_language(Language::Es, || playlist_meta(&none)), "0 elementos");
    }
}
