//! A folder's card in a grid ([`crate::PosterGrid::folders`]): a tile's Surface2 well with the
//! folder's icon and its name, 16 in, and no caption. It takes focus as the tiles under it do: the
//! same ring, growing to 1.05 (a tile's 1.08 would reach the card beside it).

use pley_base::{Icon, Point, Rect, Size, TextOpts};
use pley_ui::Ui;
use pley_ui::theme::{self, focus, radius};

use crate::look::spoken;
use crate::tile::{SlotMode, TileLook, TileSlot, ring, tile_look};

/// Between the card's edge and what it holds, and between the icon and the name.
const PAD: f32 = 16.0;
const ICON_GAP: f32 = 12.0;
/// The card's growth when focused: a library card's.
const SCALE: f32 = 1.05;

/// A folder, by its name; without one, the still shape of a card that is coming.
#[derive(Clone, Copy, Debug)]
pub struct FolderCard<'a> {
    pub name: Option<&'a str>,
}

impl FolderCard<'_> {
    /// Draws the card in its slot of the grid.
    pub fn paint(&self, ui: &mut Ui, slot: &TileSlot) {
        if slot.mode == SlotMode::Prefetch {
            return;
        }
        ui.name(slot.id, || spoken(&[self.name.unwrap_or_default()]));
        let rect = slot.rect;
        let tile = tile_look(ui, slot.id, slot.kind, &slot.response);
        let grown = (tile.scale - 1.0) / (focus::TILE_SCALE - 1.0);
        let look = TileLook { scale: 1.0 + (SCALE - 1.0) * grown, ..tile };
        ui.transform(Point::ZERO, look.scale, rect.center(), |ui| {
            ui.fill(rect, theme::surface2(), radius::TILE);
            let Some(name) = self.name else { return };
            let icon = Rect::new(rect.x + PAD, rect.y, theme::ICON_SIZE, rect.h);
            ui.icon(icon.place(Size::new(icon.w, icon.w), 0.5, 0.5), Icon::Folder, theme::muted());
            let x = icon.right() + ICON_GAP;
            let at = Point::new(x, rect.y + (rect.h - theme::LABEL.line_height) / 2.0);
            ui.text(at, name, &theme::LABEL, &TextOpts::line(rect.right() - PAD - x), theme::fg());
        });
        ring(ui, rect, slot.kind, &look);
    }
}
