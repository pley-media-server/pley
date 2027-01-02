//! A title's logo in place of its name (docs/LG.md, "Title logos"): a see-through picture the
//! server gives for a movie or a show (`logo_url`, its width ÷ height in `logo_aspect`), drawn at
//! the bottom left of the box the title's text had, sized so a square emblem and a long wordmark
//! weigh about the same. The text title shows whenever there is no logo, it is slow (400 ms) or it
//! fails.
//!
//! While it loads its slot stays empty, so nothing jumps. A logo the cache already has shows at
//! once; one that comes within 400 ms fades in as every picture does (150 ms, none with Reduce
//! motion or on Low-tier TVs); one that comes later cross-fades with the text that showed
//! meanwhile. A logo that can't be had shows the text at once, and the cache keeps it failed.

use std::sync::Arc;

use pley_base::{ImageRequest, ImageState, Priority, Rect, Size};
use pley_ui::{ImageOpts, Shown, Ui, theme};

/// The aspect a logo's slot assumes until the server has measured it.
pub const DEFAULT_ASPECT: f64 = 3.0;
/// How long a logo's slot stays empty before the text title shows instead.
pub const LOGO_WAIT: f64 = 0.4;
/// The heroes' logo box: the text column's width, and the height of the 72 dp box that Continue
/// Watching's hero has for its title.
pub const HERO_LOGO_BOX: Size = Size { w: 464.0, h: 72.0 };

/// A logo's size in a `max` box: `a` its aspect within 0.8 to 8, its width the least of the box's
/// width, the box's height times `a`, and √(½·w·h·a), so its area grows only with the root of its
/// aspect.
pub fn logo_size(aspect: Option<f64>, max: Size) -> Size {
    let a = aspect.filter(|a| a.is_finite() && *a > 0.0).unwrap_or(DEFAULT_ASPECT).clamp(0.8, 8.0);
    let (max_w, max_h) = (f64::from(max.w), f64::from(max.h));
    let w = max_w.min(max_h * a).min((0.5 * max_w * max_h * a).sqrt());
    Size::new(w as f32, (w / a) as f32)
}

/// The server's logo address (`/api/items/1/images/logo?v=50`) for a page in a light theme or a
/// dark one: the server turns a logo that would vanish on it around (`on`).
pub fn logo_path(url: &str, light: bool) -> String {
    let on = if light { "on=light" } else { "on=dark" };
    let (base, query) = url.split_once('?').unwrap_or((url, ""));
    let mut params: Vec<&str> = query.split('&').filter(|p| !p.is_empty() && !p.starts_with("on=")).collect();
    params.push(on);
    format!("{base}?{}", params.join("&"))
}

/// A title's logo as a page asks for it.
#[derive(Clone, Debug, PartialEq)]
pub struct TitleLogo {
    pub req: ImageRequest,
    /// Its width ÷ height, when the server measured it.
    pub aspect: Option<f64>,
    /// The box it is drawn in, in dp.
    pub max: Size,
}

impl TitleLogo {
    /// The logo at `url` (an item's `logo_url`) drawn in a `max` box on the theme shown, asked for
    /// through `image` (the shell's `AppCx::image`) at the device pixels its slot is wide.
    pub fn new(
        ui: &Ui,
        url: Option<&str>,
        aspect: Option<f64>,
        max: Size,
        image: impl FnOnce(&str, u32) -> Option<ImageRequest>,
    ) -> Option<TitleLogo> {
        let url = url.filter(|u| !u.is_empty())?;
        let px = ui.image_px(logo_size(aspect, max).w);
        let req = image(&logo_path(url, theme::palette().light), px)?;
        Some(TitleLogo { req, aspect, max })
    }

    /// The slot's height before the logo is in: from the server's aspect, else 3:1.
    pub fn slot_height(&self) -> f32 {
        logo_size(self.aspect, self.max).h
    }

    /// How tall the title is as [`TitleLogo::show`] draws it next, `text` being its height as text,
    /// for a page that sets something over it (Android's `TitleLogoState.height`): the logo's, or
    /// its slot's while it waits; the text's where that is taller while it shows for a slow logo;
    /// the text's once the logo failed.
    pub fn height(&self, ui: &mut Ui, state: &mut LogoState, text: f32) -> f32 {
        let (shown, shows) = self.look(ui, state);
        let logo = match shown.state {
            ImageState::Failed => return text,
            ImageState::Ready { width, height, .. } => self.size_of(width, height).h,
            ImageState::Loading => self.slot_height(),
        };
        if shows > 0.0 { logo.max(text) } else { logo }
    }

    /// Asks for it ahead (a hero not shown yet), so it shows at once when it is.
    pub fn prefetch(&self, ui: &mut Ui) {
        ui.image_state(&self.req, Priority::Prefetch);
    }

    /// Draws it with its bottom left at (`x`, `bottom`), where the title's last line sat; answers how
    /// much of the text title to draw in its place: 0 while the logo shows or its slot waits, 1
    /// once the wait ran out or it failed, between while the two cross-fade.
    pub fn show(&self, ui: &mut Ui, state: &mut LogoState, x: f32, bottom: f32) -> f32 {
        let (shown, text) = self.look(ui, state);
        if let ImageState::Ready { width, height, .. } = shown.state {
            let size = self.size_of(width, height);
            let rect = Rect::new(x, bottom - size.h, size.w, size.h);
            ui.draw_image(rect, &shown, &ImageOpts::contain().biased(-1.0, 1.0));
        }
        text
    }

    /// The picture's size, by its own aspect.
    fn size_of(&self, width: u32, height: u32) -> Size {
        let aspect = (height > 0).then(|| f64::from(width) / f64::from(height));
        logo_size(aspect.or(self.aspect), self.max)
    }

    /// The picture as it is now, and how much of the text title shows in its place.
    fn look(&self, ui: &mut Ui, state: &mut LogoState) -> (Shown, f32) {
        let now = ui.time();
        if state.url.as_deref() != Some(&*self.req.url) {
            *state = LogoState { url: Some(self.req.url.clone()), asked_at: now, texted: false, failed: false };
        }
        let shown = ui.image_state(&self.req, Priority::Visible);
        let text = match shown.state {
            ImageState::Ready { .. } if state.texted => 1.0 - shown.opacity,
            ImageState::Ready { .. } => 0.0,
            ImageState::Failed => {
                if !state.failed {
                    // The page measures its title again, as text.
                    state.failed = true;
                    ui.request_repaint();
                }
                1.0
            }
            ImageState::Loading => {
                let waited = now - state.asked_at;
                if waited < LOGO_WAIT && !state.texted {
                    ui.repaint_after(LOGO_WAIT - waited);
                    0.0
                } else {
                    state.texted = true;
                    1.0
                }
            }
        };
        (shown, text)
    }
}

/// What a page keeps of the logo it shows: since when it waits for it, and whether the text title
/// showed meanwhile or for good.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LogoState {
    url: Option<Arc<str>>,
    asked_at: f64,
    texted: bool,
    failed: bool,
}

impl LogoState {
    /// Whether `logo` was shown and can't be had: the title is text.
    pub fn failed(&self, logo: &TitleLogo) -> bool {
        self.failed && self.url.as_deref() == Some(&*logo.req.url)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use pley_base::Cmd;
    use pley_ui::testing::Harness;

    use super::*;

    fn near(a: Size, w: f32, h: f32) -> bool {
        (a.w - w).abs() < 0.05 && (a.h - h).abs() < 0.05
    }

    #[test]
    fn an_emblem_and_a_wordmark_weigh_about_the_same() {
        let b = HERO_LOGO_BOX;
        // 3:1 when the server hasn't measured it: √(½·464·72·3) ≈ 223.9, held to 72·3 = 216.
        assert!(near(logo_size(None, b), 216.0, 72.0));
        // A square emblem fills the box's height.
        assert!(near(logo_size(Some(1.0), b), 72.0, 72.0));
        // Narrower than 0.8 is drawn as 0.8.
        assert!(near(logo_size(Some(0.2), b), 57.6, 72.0));
        // A long wordmark: √(½·464·72·8) ≈ 365.6 wide, 45.7 high.
        let wide = logo_size(Some(8.0), b);
        assert!(near(wide, 365.6, 45.7), "{wide:?}");
        assert_eq!(logo_size(Some(20.0), b), wide);
        // 3.2:1 is held to the box's height: 72·3.2 = 230.4 under √(½·464·72·3.2) ≈ 231.2.
        assert!(near(logo_size(Some(3.2), b), 230.4, 72.0), "{:?}", logo_size(Some(3.2), b));
        // Nonsense aspects are taken as unmeasured.
        assert_eq!(logo_size(Some(f64::NAN), b), logo_size(None, b));
        assert_eq!(logo_size(Some(0.0), b), logo_size(None, b));
        // Never past the box.
        for a in [0.5, 1.0, 2.0, 3.0, 5.0, 8.0, 12.0] {
            let s = logo_size(Some(a), b);
            assert!(s.w <= b.w + 0.01 && s.h <= b.h + 0.01, "{a}: {s:?}");
        }
    }

    #[test]
    fn the_address_says_the_page_s_tone_and_keeps_the_version() {
        assert_eq!(logo_path("/api/items/1/images/logo?v=50", false), "/api/items/1/images/logo?v=50&on=dark");
        assert_eq!(logo_path("/api/items/1/images/logo?v=50", true), "/api/items/1/images/logo?v=50&on=light");
        assert_eq!(logo_path("/api/items/1/images/logo", false), "/api/items/1/images/logo?on=dark");
        assert_eq!(logo_path("/api/items/1/images/logo?on=dark&v=2", true), "/api/items/1/images/logo?v=2&on=light");
    }

    /// The logo's rectangle and opacity in a frame, if drawn.
    fn drawn(list: &pley_base::DisplayList) -> Option<(Rect, f32)> {
        list.cmds.iter().find_map(|c| match c {
            Cmd::Image { rect, opacity, .. } => Some((*rect, *opacity)),
            _ => None,
        })
    }

    fn logo(aspect: Option<f64>) -> TitleLogo {
        TitleLogo { req: ImageRequest::new("logo", 432), aspect, max: HERO_LOGO_BOX }
    }

    #[test]
    fn the_slot_waits_then_the_text_shows_then_they_cross_fade() {
        let state = RefCell::new(LogoState::default());
        let text = Cell::new(-1.0);
        let l = logo(None);
        let mut screen = |ui: &mut Ui| text.set(l.show(ui, &mut state.borrow_mut(), 96.0, 200.0));
        let mut h = Harness::new();
        // Loading: the slot stays empty and a frame comes when the wait runs out.
        let f = h.idle(&mut screen);
        assert_eq!((text.get(), drawn(&f.list), f.output.wake_at), (0.0, None, Some(LOGO_WAIT)));
        h.wait(0.5, &mut screen);
        assert_eq!(text.get(), 1.0);
        // It comes late: the text gives way as the logo fades in, both in the same frames.
        h.images.ready("logo", 600, 100, h.time());
        h.idle(&mut screen);
        let frames = h.wait(0.06, &mut screen);
        let (_, opacity) = drawn(&frames.last().unwrap().list).unwrap();
        assert!((text.get() + opacity - 1.0).abs() < 1e-6 && opacity < 1.0);
        h.wait(1.0, &mut screen);
        let f = h.idle(&mut screen);
        assert_eq!(text.get(), 0.0);
        // Sized by the picture's own aspect (6:1), its bottom left where the title's last line sat.
        let (rect, opacity) = drawn(&f.list).unwrap();
        let size = logo_size(Some(6.0), HERO_LOGO_BOX);
        assert_eq!(opacity, 1.0);
        assert!(
            rect.x == 96.0 && (rect.y + rect.h - 200.0).abs() < 1e-3 && near(Size::new(rect.w, rect.h), size.w, size.h)
        );
    }

    #[test]
    fn what_sits_over_the_title_sits_over_what_shows() {
        let (state, tall) = (RefCell::new(LogoState::default()), Cell::new(0.0));
        let l = logo(Some(3.0));
        // Two lines of text, taller than any logo.
        let mut screen = |ui: &mut Ui| {
            tall.set(l.height(ui, &mut state.borrow_mut(), 88.0));
            l.show(ui, &mut state.borrow_mut(), 96.0, 200.0);
        };
        let mut h = Harness::new();
        h.idle(&mut screen);
        assert_eq!(tall.get(), l.slot_height(), "its slot, while it waits");
        h.wait(0.5, &mut screen);
        assert_eq!(tall.get(), 88.0, "the text, which shows for a slow one");
        h.images.ready("logo", 600, 100, h.time());
        h.idle(&mut screen);
        h.wait(1.0, &mut screen);
        assert_eq!(tall.get(), logo_size(Some(6.0), HERO_LOGO_BOX).h, "the logo's own, once it shows");

        // A one-line title keeps the slot's room when the logo is slow, and has its own once it failed.
        let (state, tall) = (RefCell::new(LogoState::default()), Cell::new(0.0));
        let mut screen = |ui: &mut Ui| {
            tall.set(l.height(ui, &mut state.borrow_mut(), 44.0));
        };
        let mut h = Harness::new();
        h.idle(&mut screen);
        h.wait(0.5, &mut screen);
        assert_eq!(tall.get(), l.slot_height());
        h.images.fail("logo");
        h.idle(&mut screen);
        assert_eq!(tall.get(), 44.0);
    }

    #[test]
    fn a_logo_in_memory_shows_at_once_and_a_failed_one_leaves_the_text() {
        let state = RefCell::new(LogoState::default());
        let text = Cell::new(-1.0);
        let l = logo(Some(3.0));
        let mut screen = |ui: &mut Ui| text.set(l.show(ui, &mut state.borrow_mut(), 96.0, 200.0));
        let mut h = Harness::new();
        h.images.ready("logo", 300, 100, -10.0);
        let f = h.idle(&mut screen);
        assert_eq!((text.get(), drawn(&f.list).map(|d| d.1)), (0.0, Some(1.0)));

        let state = RefCell::new(LogoState::default());
        let mut screen = |ui: &mut Ui| text.set(l.show(ui, &mut state.borrow_mut(), 96.0, 200.0));
        let mut h = Harness::new();
        h.images.fail("logo");
        let f = h.idle(&mut screen);
        assert_eq!((text.get(), drawn(&f.list)), (1.0, None));
        assert!(state.borrow().failed(&l));
        assert!(!state.borrow().failed(&TitleLogo { req: ImageRequest::new("other", 432), ..l.clone() }));
    }

    #[test]
    fn a_logo_within_the_wait_fades_in_with_no_text() {
        let state = RefCell::new(LogoState::default());
        let texts = RefCell::new(Vec::new());
        let l = logo(Some(3.0));
        let mut screen = |ui: &mut Ui| texts.borrow_mut().push(l.show(ui, &mut state.borrow_mut(), 96.0, 200.0));
        let mut h = Harness::new();
        h.idle(&mut screen);
        h.wait(0.2, &mut screen);
        h.images.ready("logo", 300, 100, h.time());
        h.idle(&mut screen);
        let frames = h.wait(0.06, &mut screen);
        assert!(drawn(&frames.last().unwrap().list).is_some_and(|(_, o)| o > 0.0 && o < 1.0));
        h.wait(1.0, &mut screen);
        assert!(texts.borrow().iter().all(|t| *t == 0.0));
        assert_eq!(drawn(&h.idle(&mut screen).list).map(|d| d.1), Some(1.0));
    }
}
