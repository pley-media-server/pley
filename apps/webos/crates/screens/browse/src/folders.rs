//! A mixed library's Folders tab: a level's folders as cards, then its titles as the Library tab
//! shows them. Opening a folder shows its level in the same place, under "Up a folder" and the way
//! to it; Back goes up one, to the folder it was in, and at the top leaves the page as on the other
//! tabs. The levels gone through are kept, so going up shows each as it was left.
//!
//! The server gives a level in pages of 200, folders first. The next is asked for as what shows
//! nears the end of those that came, and still shapes stand in for it meanwhile.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use pley_base::{Icon, Point, TextOpts};
use pley_core::model::FolderPage;
use pley_core::store::snapshot_keys;
use pley_core::{Api, ApiError, Promise};
use pley_i18n::t;
use pley_kit::{Button, FolderCard, GridState, PosterGrid, Tile, TileKind};
use pley_shell::{AppCx, Load, Resource, Route};
use pley_ui::theme;
use pley_ui::{Dir, Dirs, Edge, Group, Id, Ui};

use crate::library::{CHIPS_Y, COUNT_GAP, GRID_TOP, STATE_TOP, UNKNOWN_CELLS};
use crate::parts::{Rest, answer, column_message, failed_title};
use crate::playlists;
use crate::tiles::{Cell, Quality, page_of};

/// The next page is asked for with this many entries left past what shows: a held Down goes
/// through some 140 titles a second.
const ASK_AHEAD: usize = 100;
/// The shapes that stand for it: two rows of titles.
const COMING: usize = 14;
/// How long after a page couldn't be had it is asked for again.
const ASK_AGAIN: f64 = 5.0;

/// The Folders tab.
pub(crate) struct FoldersTab {
    library: i64,
    /// The folders gone through, the top first and the one shown last.
    levels: Vec<Level>,
    /// How many levels were opened, to tell their grids apart.
    opened: u64,
    rest: Rest,
}

impl FoldersTab {
    pub fn new(library: i64) -> FoldersTab {
        FoldersTab { library, levels: vec![Level::new(library, "", "", 0)], opened: 0, rest: Rest::default() }
    }

    /// What Down from the tabs goes to.
    pub fn first(&self, ui: &Ui) -> Id {
        if self.levels.len() > 1 { up_id(ui) } else { self.levels[0].grid_id(ui) }
    }

    /// Goes up a folder, to the one it was in; whether there was one to go up to.
    pub fn up(&mut self, now: f64) -> bool {
        if self.levels.len() < 2 {
            return false;
        }
        self.levels.pop();
        if let Some(level) = self.levels.last_mut() {
            level.grid.focus_to(level.grid.index);
            level.page.revalidate(now);
        }
        true
    }

    /// Back to the top, leaving focus where it is.
    pub fn close_all(&mut self) {
        self.levels.truncate(1);
    }

    pub fn invalidate(&mut self) {
        for level in &mut self.levels {
            level.page.invalidate();
        }
    }

    pub fn revalidate(&mut self, now: f64) {
        if let Some(level) = self.levels.last_mut() {
            level.page.revalidate(now);
        }
    }

    /// Draws the tab; returns a page to open.
    pub fn ui(&mut self, ui: &mut Ui, cx: &mut AppCx, initial: bool, tab_id: Id) -> Option<Route> {
        let inside = self.levels.len() > 1;
        let level = self.levels.last_mut()?;
        level.update(ui, cx, self.library);
        let up = inside && up_line(ui, &level.path);
        let mut folder = None;
        let mut open = None;
        let known = level.page.value().map(FolderPage::entries);
        if let Load::Failed { error, stale: None } = level.page.state() {
            let failed = if inside { t!("storage.unreadable.title") } else { t!("library.messages.failed") };
            let title = failed_title(error, failed);
            let retry = Some(t!("library.retry"));
            let r = column_message(ui, ui.id("state"), STATE_TOP, title, &error.problem(), retry);
            if r.is_some_and(|r| r.activated) {
                level.page.invalidate();
            }
        } else if known == Some(0) {
            let (title, body) = if inside {
                (t!("storage.empty.title"), t!("storage.empty.body"))
            } else {
                (t!("library.messages.emptyTitle"), t!("library.messages.emptyBody"))
            };
            column_message(ui, ui.id("state"), STATE_TOP, title, body, None);
            // The shapes that held focus while it was read are gone.
            ui.initial_focus(if inside { up_id(ui) } else { tab_id });
        } else {
            let grid_id = level.grid_id(ui);
            if initial {
                ui.initial_focus(grid_id.with(level.grid.index as u64));
            }
            let folders = level.page.value().map_or(&[][..], |p| p.folders.as_slice());
            let titles = &level.cells;
            let coming = match level.page.value() {
                Some(page) if page.more => COMING,
                Some(_) => 0,
                None => UNKNOWN_CELLS,
            };
            // Titles come after every folder: until one does, what is coming is folders, as it most
            // often is at the top before anything has come.
            let more_folders = if known.is_some() { titles.is_empty() } else { !inside };
            let cards = folders.len() + if more_folders { coming } else { 0 };
            let top = if inside { GRID_TOP } else { playlists::GRID_TOP };
            let r = PosterGrid::new(TileKind::LibraryGrid, top).folders(cards).held_stop(Dirs::UP).show(
                ui,
                grid_id,
                &mut level.grid,
                folders.len() + titles.len() + coming,
                |ui, slot| match slot.index.checked_sub(cards) {
                    None => FolderCard { name: folders.get(slot.index).map(|f| f.name.as_str()) }.paint(ui, slot),
                    Some(i) => match titles.get(i) {
                        Some(cell) => cell.tile(TileKind::LibraryGrid).paint(ui, slot),
                        None => Tile::skeleton(TileKind::LibraryGrid).paint(ui, slot),
                    },
                },
            );
            let title = |i: Option<usize>| i.and_then(|i| i.checked_sub(cards)).and_then(|i| titles.get(i));
            folder = r.activated.and_then(|i| folders.get(i)).cloned();
            open = title(r.activated).map(|cell| page_of(&cell.item));
            if let Some(cell) = title(r.actions) {
                cx.tile_actions(cell.item.id, false);
            }
            let focused = title(r.focused).map(|cell| &cell.item);
            let rested = focused.is_some() && ui.rested();
            self.rest.update(cx, focused, rested);
            level.ask_for_more(ui, cx, self.library, r.visible.1);
        }
        if up {
            self.up(cx.now);
        } else if let Some(folder) = folder {
            self.opened += 1;
            let mut level = Level::new(self.library, &folder.key, &folder.name, self.opened);
            level.grid.focus_to(0);
            self.levels.push(level);
        }
        open
    }
}

/// One folder as it is shown, or the top.
struct Level {
    key: String,
    /// Where it is, in words.
    path: String,
    /// What came of it so far, read again as far as it goes.
    page: Resource<FolderPage>,
    /// How far that is.
    wanted: Arc<AtomicUsize>,
    /// The page after it, on its way.
    next: Option<Promise<Result<FolderPage, ApiError>>>,
    ask_again_at: Option<f64>,
    /// The titles' tiles.
    cells: Vec<Cell>,
    grid: GridState,
    number: u64,
}

impl Level {
    fn new(library: i64, key: &str, name: &str, number: u64) -> Level {
        let wanted = Arc::new(AtomicUsize::new(0));
        let (folder, upto) = (key.to_string(), wanted.clone());
        Level {
            key: key.to_string(),
            path: path_words(key, name),
            page: Resource::new(Some(snapshot_keys::library_folder(library, key)), move |api| {
                read(|offset| api.library_folder(library, &folder, offset), upto.load(Ordering::Relaxed))
            }),
            wanted,
            next: None,
            ask_again_at: None,
            cells: Vec::new(),
            grid: GridState::default(),
            number,
        }
    }

    fn grid_id(&self, ui: &Ui) -> Id {
        ui.id(("folders", self.number))
    }

    /// Collects what came.
    fn update(&mut self, ui: &Ui, cx: &mut AppCx, library: i64) {
        let px = ui.image_px(TileKind::LibraryGrid.size().w);
        let place = self.place();
        if self.page.update(cx) {
            self.cells.clear();
            self.add_cells(cx, px);
            self.follow(ui, place);
        }
        if self.page.asking() {
            // The next page may no longer start where what is being read ends.
            self.next = None;
        }
        match self.next.as_mut().and_then(answer) {
            Some(Ok(next)) => {
                if let Some(page) = self.page.value_mut() {
                    page.append(next);
                }
                self.add_cells(cx, px);
            }
            Some(Err(e)) if !e.cancelled() => {
                log::warn!("the rest of a folder of library {library} didn't come: {e}");
                cx.state.report_failure(&e);
                self.ask_again_at = Some(cx.now + ASK_AGAIN);
            }
            Some(Err(_)) => {}
            None => return,
        }
        self.next = None;
    }

    /// The tiles of the titles that have none yet.
    fn add_cells(&mut self, cx: &AppCx, px: u32) {
        let (Some(page), Some(api)) = (self.page.value(), cx.api()) else { return };
        let new = page.items.iter().skip(self.cells.len());
        self.cells.extend(new.map(|i| Cell::new(i.clone(), api, TileKind::LibraryGrid, px, Quality::NONE)));
        self.wanted.store(page.entries(), Ordering::Relaxed);
    }

    /// Asks for the next page once `shown` entries reach near the end of those that came.
    fn ask_for_more(&mut self, ui: &mut Ui, cx: &mut AppCx, library: i64, shown: usize) {
        let Some(page) = self.page.value().filter(|p| p.more && !self.page.asking()) else { return };
        let offset = page.entries();
        if self.next.is_some() || shown + ASK_AHEAD < offset {
            return;
        }
        if let Some(wait) = self.ask_again_at.map(|t| t - cx.now).filter(|w| *w > 0.0) {
            ui.repaint_after(wait);
            return;
        }
        self.ask_again_at = None;
        let key = self.key.clone();
        self.next = Some(cx.spawn(move |api: &Api| api.library_folder(library, &key, offset)));
    }

    /// The folder or title the grid is on.
    fn place(&self) -> Option<Place> {
        let folders = &self.page.value()?.folders;
        match self.grid.index.checked_sub(folders.len()) {
            None => folders.get(self.grid.index).map(|f| Place::Folder(f.key.clone())),
            Some(i) => self.cells.get(i).map(|c| Place::Title(c.item.id)),
        }
    }

    /// Keeps the grid on `place` where the server's changes moved it, focus with it.
    fn follow(&mut self, ui: &Ui, place: Option<Place>) {
        let Some(folders) = self.page.value().map(|p| &p.folders) else { return };
        let at = match place {
            Some(Place::Folder(key)) => folders.iter().position(|f| f.key == key),
            Some(Place::Title(id)) => self.cells.iter().position(|c| c.item.id == id).map(|i| folders.len() + i),
            None => None,
        };
        let Some(at) = at.filter(|at| *at != self.grid.index) else { return };
        if ui.focused_in(self.grid_id(ui)).is_some() {
            self.grid.focus_to(at);
        } else {
            self.grid.index = at;
        }
    }
}

/// An entry of a level, whatever its position.
enum Place {
    Folder(String),
    Title(i64),
}

/// A level from its start, `page` giving the page from an offset, until it has `wanted` entries
/// (at least a page) or ends.
fn read(page: impl Fn(usize) -> Result<FolderPage, ApiError>, wanted: usize) -> Result<FolderPage, ApiError> {
    let mut level = page(0)?;
    while level.more && level.entries() < wanted {
        level.append(page(level.entries())?);
    }
    Ok(level)
}

/// Where the folder `key`, opened as `name`, is: the folders from its library's own down to it. A
/// library's own folder, of several, goes by its name.
fn path_words(key: &str, name: &str) -> String {
    let path = key.split('/').skip(1).collect::<Vec<_>>().join(" / ");
    if path.is_empty() { name.to_string() } else { path }
}

fn up_id(ui: &Ui) -> Id {
    ui.id("folder-up").with("up")
}

/// "Up a folder" on the chips' line, and where the folder is after it; whether it was chosen.
fn up_line(ui: &mut Ui, path: &str) -> bool {
    let chip = Button::chip(t!("storage.up")).icon(Icon::CornerLeftUp);
    let id = up_id(ui);
    let group = Group::row().edge(Dir::Left, Edge::Out).edge(Dir::Right, Edge::Stop);
    let chosen =
        ui.group(ui.id("folder-up"), group, |ui| chip.show(ui, id, Point::new(theme::GUTTER, CHIPS_Y)).activated);
    let x = theme::GUTTER + chip.size(ui).w + COUNT_GAP;
    let room = theme::CANVAS_W - theme::SAFE_X - x;
    let fits = |ui: &Ui, text: &str| ui.measure(text, &theme::CAPTION, &TextOpts::line(f32::MAX)).w <= room;
    // A long way down loses its start: the folder shown is at its end.
    let mut words = path.to_string();
    let mut rest = path;
    while !fits(ui, &words)
        && let Some((_, after)) = rest.split_once(" / ")
    {
        rest = after;
        words = format!("… / {rest}");
    }
    let y = CHIPS_Y + (theme::BUTTON_HEIGHT - theme::CAPTION.line_height) / 2.0;
    ui.text(Point::new(x, y), &words, &theme::CAPTION, &TextOpts::line(room), theme::muted());
    chosen
}

#[cfg(test)]
mod tests {
    use std::ops::Range;

    use super::*;
    use pley_core::model::{Folder, ItemSummary};

    /// A page of a level's folders, by their numbers, then of its titles.
    fn page(folders: Range<i64>, titles: Range<i64>, more: bool) -> FolderPage {
        FolderPage {
            folders: folders.map(|n| Folder { key: format!("0/{n}"), ..Folder::default() }).collect(),
            items: titles.map(|id| ItemSummary { id, ..ItemSummary::default() }).collect(),
            more,
        }
    }

    #[test]
    fn a_level_is_read_again_as_far_as_it_showed() {
        // 200 folders, 50 folders and 150 titles, 30 titles.
        let answer = |offset| {
            Ok(match offset {
                0 => page(0..200, 0..0, true),
                200 => page(200..250, 0..150, true),
                400 => page(0..0, 150..180, false),
                _ => panic!("no page starts at {offset}"),
            })
        };
        let entries = |wanted| read(answer, wanted).map(|p| (p.folders.len(), p.items.len(), p.more)).unwrap();
        assert_eq!(entries(0), (200, 0, true), "a page at first");
        assert_eq!(entries(200), (200, 0, true));
        assert_eq!(entries(400), (250, 150, true));
        assert_eq!(entries(430), (250, 180, false));
        // It ends where the server says, however much there was.
        assert_eq!(entries(5000), (250, 180, false));
        assert!(read(|_| Err(ApiError::SignedOut), 400).is_err());
    }

    #[test]
    fn a_page_with_nothing_new_ends_a_level_that_says_it_goes_on() {
        for last in [page(0..0, 0..0, true), page(0..0, 0..1, true)] {
            let answer = |offset| Ok(if offset == 0 { page(0..2, 0..1, true) } else { last.clone() });
            let level = read(answer, 200).unwrap();
            assert_eq!((level.entries(), level.more), (3, false));
        }
    }

    #[test]
    fn where_a_folder_is_leaves_out_the_library() {
        assert_eq!(path_words("0/Nature", "Nature"), "Nature");
        assert_eq!(path_words("1/Nature/Coasts", "Coasts"), "Nature / Coasts");
        // One of a library's own folders.
        assert_eq!(path_words("1", "Family Shows"), "Family Shows");
    }
}
