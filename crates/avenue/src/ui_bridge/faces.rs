//! The advisors' heads in the HUD's `<av-view name="advisor-face:<role>">` holes.
//!
//! The heads are the game's own animated 3D models, drawn by the same head object the classic advisor windows
//! use (`AdvisorUIImageWinProc`: its models by mood, its idle and gesture loops, its camera), but with no
//! window: each time the 3D view has drawn its frame, every face hole the HUD has gets its advisor's head drawn
//! into that frame at the hole's place, over a dark well, before the frame goes under the HUD. The HUD leaves
//! its holes transparent, so the head shows through them. Nothing is read back from the GPU.
//!
//! The well and the head stay inside the hole's cut-out (a circle, a rounded frame), read from the HUD's own
//! pixels after each paint: the corners of the hole's box keep the city, which the HUD's see-through slabs show.
//!
//! One head is kept per advisor and hole size (the same advisor may show in a small and a large hole at once);
//! a head no hole has used for a while is let go. The heads animate on the game's animation tick, like the
//! classic ones.

use std::cell::RefCell;
use std::rc::Rc;

use av_advisors::advisor_ui_advisor_win_proc::AdvisorUIAdvisorWinProc;
use av_advisors::advisor_ui_image_win_proc::AdvisorUIImageWinProc;
use av_iface::AdviceInterface;
use av_iface::prelude::ctx;
use av_ui::advisor_popup::PARAM_ADVICE;
use av_win::WinRef;
use avenue_ui::{Region, UiLayer, UiStateSnapshot};
use framework::cast::*;
use framework::math::Rect;

use super::advisors;

/// The name every face hole starts with; the advisor's role follows.
const FACE_PREFIX: &str = "advisor-face:";
/// The colour behind a head: the dark well the bezels and portrait frames of the HUD hold.
const WELL: [f32; 4] = [0.082, 0.102, 0.141, 1.0];
/// Draws between two looks at the advisors' moods.
const MOOD_DRAWS: u32 = 30;
/// Draws a head is kept after the last hole that showed it went away.
const KEEP_DRAWS: u32 = 120;
/// Below this opacity a pixel of the HUD lets the frame under it show: the hole's cut-out and its soft edge.
const SEE_THROUGH: u8 = 128;
/// The driver's clear of the depth buffer alone.
const CLEAR_DEPTH: u32 = 0x1000;

/// A face hole of the HUD: whose head, where (screen coordinates, logical pixels), and the parts of that box the
/// HUD lets the frame show through.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Hole {
    advisor: i32,
    rect: Rect,
    open: Vec<Rect>,
}

/// What tells two heads apart: the advisor and the size of the hole it is drawn in.
type Key = (i32, i32, i32);

fn key_of(hole: &Hole) -> Key {
    (hole.advisor, width(hole.rect), height(hole.rect))
}

fn width(r: Rect) -> i32 {
    r.right - r.left
}

fn height(r: Rect) -> i32 {
    r.bottom - r.top
}

/// The heads kept between draws, each with the draws since a hole last used it.
struct Pool<T> {
    entries: Vec<(Key, T, u32)>,
}

impl<T> Default for Pool<T> {
    fn default() -> Self {
        Pool { entries: Vec::new() }
    }
}

impl<T: Clone> Pool<T> {
    /// Starts a draw: every head is one draw older.
    fn age(&mut self) {
        for entry in &mut self.entries {
            entry.2 += 1;
        }
    }

    /// The head for `key`, made by `make` when there is none; marked as used. The flag says it is new.
    fn take(&mut self, key: Key, make: impl FnOnce() -> T) -> (T, bool) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.0 == key) {
            entry.2 = 0;
            return (entry.1.clone(), false);
        }
        let head = make();
        self.entries.push((key, head.clone(), 0));
        (head, true)
    }

    /// Takes out the heads unused for more than `keep` draws.
    fn sweep(&mut self, keep: u32) -> Vec<T> {
        let (old, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.entries).into_iter().partition(|e| e.2 > keep);
        self.entries = kept;
        old.into_iter().map(|e| e.1).collect()
    }

    /// Takes out every head.
    fn drain(&mut self) -> Vec<T> {
        std::mem::take(&mut self.entries).into_iter().map(|e| e.1).collect()
    }
}

type Head = Rc<AdvisorUIImageWinProc>;

#[derive(Default)]
struct Faces {
    holes: Vec<Hole>,
    heads: Pool<Head>,
    draws: u32,
}

thread_local! {
    static FACES: RefCell<Faces> = RefCell::new(Faces::default());
}

/// The game's advisor id a hole's name stands for, when it is a face hole.
fn advisor_of_hole(name: &str) -> Option<i32> {
    advisors::advisor_id(name.strip_prefix(FACE_PREFIX)?)
}

/// A hole's layout rectangle (the HUD's logical pixels) as the whole pixels covering it. None when nothing is
/// left.
fn pixel_rect(rect: avenue_ui::Rect) -> Option<Rect> {
    let left = rect.x.floor().trunc_sat::<i32>();
    let top = rect.y.floor().trunc_sat::<i32>();
    let right = (rect.x + rect.width).ceil().trunc_sat::<i32>();
    let bottom = (rect.y + rect.height).ceil().trunc_sat::<i32>();
    (right > left && bottom > top).then(|| Rect::new(left, top, right, bottom))
}

fn moved(r: Rect, (ox, oy): (i32, i32)) -> Rect {
    Rect::new(r.left + ox, r.top + oy, r.right + ox, r.bottom + oy)
}

/// The part of `rect` (the HUD's logical pixels) the HUD lets the frame show through, as runs of rows that show
/// the same columns: on each row, from the first to the last pixel more see-through than [`SEE_THROUGH`]. Rows
/// the HUD covers whole are left out. `alpha(x, y)` is the opacity of the layer's pixel (physical pixels, `scale`
/// of them to a logical one), read in the middle of each row.
fn see_through(rect: Rect, scale: i32, alpha: impl Fn(i32, i32) -> u8) -> Vec<Rect> {
    let mut runs: Vec<Rect> = Vec::new();
    let (x0, x1) = (rect.left * scale, rect.right * scale);
    for y in rect.top..rect.bottom {
        let py = y * scale + scale / 2;
        let open = |x: &i32| alpha(*x, py) < SEE_THROUGH;
        let Some(first) = (x0..x1).find(open) else { continue };
        let last = (first..x1).rev().find(open).unwrap_or(first);
        let (left, right) = (first.div_euclid(scale), (last + scale).div_euclid(scale));
        match runs.last_mut() {
            Some(run) if run.bottom == y && run.left == left && run.right == right => run.bottom = y + 1,
            _ => runs.push(Rect::new(left, y, right, y + 1)),
        }
    }
    runs
}

/// The opacity of a pixel of the layer; a pixel off the layer covers.
fn alpha_at(layer: &UiLayer, x: i32, y: i32) -> u8 {
    let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else { return u8::MAX };
    if x >= layer.width || y >= layer.height {
        return u8::MAX;
    }
    layer.pixels.get((y as usize * layer.width as usize + x as usize) * 4 + 3).copied().unwrap_or(u8::MAX)
}

/// The face holes among the HUD's view regions, moved to the HUD's place on the screen (`origin`); a hole the HUD
/// covers whole is left out.
fn holes_of(regions: &[Region], origin: (i32, i32), scale: i32, alpha: impl Fn(i32, i32) -> u8) -> Vec<Hole> {
    regions
        .iter()
        .filter_map(|r| {
            let advisor = advisor_of_hole(&r.name)?;
            let rect = pixel_rect(r.rect)?;
            let open: Vec<Rect> = see_through(rect, scale, &alpha).into_iter().map(|p| moved(p, origin)).collect();
            (!open.is_empty()).then(|| Hole { advisor, rect: moved(rect, origin), open })
        })
        .collect()
}

/// The driver's viewport for a screen rectangle: left, bottom (counted up from the screen's bottom), width,
/// height. None when the rectangle is not on a screen `screen_h` high.
fn viewport(rect: Rect, screen_h: i32) -> Option<[u32; 4]> {
    let bottom = screen_h - rect.bottom;
    let ok = rect.left >= 0 && bottom >= 0 && width(rect) > 0 && height(rect) > 0;
    ok.then(|| [rect.left, bottom, width(rect), height(rect)].map(i32::cast_unsigned))
}

/// After the HUD painted `layer` (`scale` physical pixels to a logical one): where its face holes are now, and
/// what of them it lets show. `parent` is the window the HUD covers.
pub(super) fn place(regions: &[Region], parent: &WinRef, layer: &UiLayer, scale: u32) {
    let (mut x, mut y) = (0, 0);
    parent.window_to_screen_coordinates(&mut x, &mut y);
    let holes = holes_of(regions, (x, y), scale.max(1).cast_signed(), |px, py| alpha_at(layer, px, py));
    FACES.with_borrow_mut(|f| f.holes = holes);
}

/// The HUD's state for the faces: whether the game draws them, and the face of an advisor's dialog.
pub(super) fn read(snap: &mut UiStateSnapshot) {
    snap.advisor_faces =
        ctx().try_renderer().is_some() && ctx().try_city().and_then(|c| c.get_advisor_system()).is_some();
    if let Some(modal) = snap.modal.as_mut()
        && modal.advisor_role.is_empty()
        && let Some(role) = dialog_advisor().and_then(advisors::role_of)
    {
        role.clone_into(&mut modal.advisor_role);
    }
}

/// The advisor whose advice the open modal dialog shows (an advisor's popup), if it is one.
fn dialog_advisor() -> Option<i32> {
    let window = av_win::services::wm()?.get_modal_win()?;
    let advice = window.get_param(PARAM_ADVICE)?.borrow().get_val_unknown::<dyn AdviceInterface>()?;
    Some(advice.get_advisor_id())
}

/// The HUD closed: every head is let go.
pub(super) fn release() {
    let heads = FACES.with_borrow_mut(|f| {
        f.holes.clear();
        f.heads.drain()
    });
    for head in heads {
        head.enable(false);
    }
}

/// The mood the advisor's head shows: the one the classic advisors panel gives it.
fn mood_of(advisor: i32) -> i32 {
    let advisor = ctx().try_city().and_then(|c| c.get_advisor_system()).and_then(|s| s.get_advisor(advisor));
    AdvisorUIAdvisorWinProc::get_advisor_mood(advisor.as_ref())
}

/// Draws the head of every face hole into the 3D view's frame, each over the well colour and only inside the
/// hole's cut-out. Called right after the view drew its frame, before the frame is handed on; nothing happens
/// while the HUD has no face hole.
pub fn draw_into_frame() {
    let (plan, gone) = FACES.with_borrow_mut(|f| {
        if f.holes.is_empty() && f.heads.entries.is_empty() {
            return (Vec::new(), Vec::new());
        }
        f.draws = f.draws.wrapping_add(1);
        let moods = f.draws % MOOD_DRAWS == 0;
        f.heads.age();
        let mut plan = Vec::with_capacity(f.holes.len());
        for hole in &f.holes {
            let (head, new) = f.heads.take(key_of(hole), || {
                let head = AdvisorUIImageWinProc::new(hole.advisor);
                head.enable(true);
                head
            });
            if new || moods {
                head.set_mood(mood_of(hole.advisor));
            }
            plan.push((head, hole.rect, hole.open.clone()));
        }
        (plan, f.heads.sweep(KEEP_DRAWS))
    });
    for head in gone {
        head.enable(false);
    }
    if plan.is_empty() {
        return;
    }
    let Some(renderer) = ctx().try_renderer() else { return };
    let Some(screen_h) = av_win::services::wm().and_then(|wm| wm.get_main_window()).map(|m| m.get_h()) else {
        return;
    };
    let gd = ctx().g_driver();
    for (head, rect, open) in plan {
        let Some([x, y, w, h]) = viewport(rect, screen_h) else { continue };
        // Nearest depth over the hole's whole box, then the well (far depth) over the cut-out alone: the head is
        // drawn only where the well is.
        gd.set_viewport(x, y, w, h);
        gd.depth_mask(true);
        gd.clear_depth(0.0);
        gd.clear(CLEAR_DEPTH);
        gd.clear_depth(1.0);
        for part in open {
            let Some([x, y, w, h]) = viewport(part, screen_h) else { continue };
            gd.set_viewport(x, y, w, h);
            renderer.clear_viewport_with_solid_color(&WELL, true, false);
        }
        head.draw_in(rect, screen_h);
    }
    gd.set_viewport_full();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(name: &str, x: f32, y: f32, w: f32, h: f32) -> Region {
        Region { name: name.to_owned(), rect: avenue_ui::Rect { x, y, width: w, height: h } }
    }

    /// A face hole names the advisor's role after `advisor-face:`; other holes (the minimap) are not faces.
    #[test]
    fn a_face_hole_names_its_advisor() {
        assert_eq!(advisor_of_hole("advisor-face:transport"), Some(0x18));
        assert_eq!(advisor_of_hole("advisor-face:assistant"), Some(0x17));
        assert_eq!(advisor_of_hole("advisor-face:"), None);
        assert_eq!(advisor_of_hole("advisor-face:mayor"), None);
        assert_eq!(advisor_of_hole("minimap"), None);
    }

    /// The well covers every pixel the hole touches, on the screen where the HUD stands.
    #[test]
    fn a_hole_covers_its_whole_pixels_on_the_screen() {
        let r = pixel_rect(avenue_ui::Rect { x: 10.5, y: 20.0, width: 62.0, height: 61.6 }).unwrap();
        assert_eq!(moved(r, (100, 5)), Rect::new(110, 25, 173, 87));
        assert_eq!(pixel_rect(avenue_ui::Rect { x: 4.0, y: 4.0, width: 0.0, height: 9.0 }), None);
        let holes = holes_of(
            &[
                region("minimap", 0.0, 0.0, 200.0, 200.0),
                region("advisor-face:finance", 50.0, 60.0, 40.0, 40.0),
                region("advisor-face:finance", 300.0, 60.0, 72.0, 82.0),
            ],
            (7, 3),
            1,
            |_, _| 0,
        );
        assert_eq!(holes.len(), 2);
        let open = vec![Rect::new(57, 63, 97, 103)];
        assert_eq!(holes[0], Hole { advisor: 0x1a, rect: Rect::new(57, 63, 97, 103), open });
        assert_ne!(key_of(&holes[0]), key_of(&holes[1]));
        // A hole something opaque covers whole (a dialog over the notes) draws nothing.
        assert!(holes_of(&[region("advisor-face:finance", 0.0, 0.0, 9.0, 9.0)], (0, 0), 1, |_, _| 255).is_empty());
    }

    /// A round hole: on each row the head shows from the first to the last see-through pixel. The corners of the
    /// box (a frosted slab, still partly see-through) and rows the HUD covers keep what is under the HUD, and rows
    /// alike merge into one run. At twice the pixels the same holes give the same runs.
    #[test]
    fn the_head_shows_only_through_the_cut_out() {
        // Rows of a 6x5 hole at (10, 20): '.' cut out, 'o' its soft edge, '#' the slab around it.
        let shape = ["##..##", "#o..o#", "#o..o#", "######", "##..##"];
        let at = |x: i32, y: i32| -> u8 {
            let row = shape.get((y - 20) as usize).map_or(&b""[..], |r| r.as_bytes());
            match row.get((x - 10) as usize) {
                Some(b'.') => 0,
                Some(b'o') => 90,
                _ => 220,
            }
        };
        let want = vec![Rect::new(12, 20, 14, 21), Rect::new(11, 21, 15, 23), Rect::new(12, 24, 14, 25)];
        assert_eq!(see_through(Rect::new(10, 20, 16, 25), 1, at), want);
        assert_eq!(see_through(Rect::new(10, 20, 16, 25), 2, |x, y| at(x / 2, y / 2)), want);
    }

    /// The driver counts rows up from the bottom of the screen; a hole off the screen is not drawn.
    #[test]
    fn the_viewport_counts_rows_from_the_bottom() {
        assert_eq!(viewport(Rect::new(110, 25, 172, 87), 800), Some([110, 713, 62, 62]));
        assert_eq!(viewport(Rect::new(-4, 25, 20, 87), 800), None);
        assert_eq!(viewport(Rect::new(10, 790, 20, 810), 800), None);
    }

    /// A head is made once per advisor and size, kept while a hole uses it, and let go after `keep` draws unused.
    #[test]
    fn heads_are_reused_and_let_go_when_unused() {
        let mut pool: Pool<u32> = Pool::default();
        let mut made = 0;
        let mut make = || {
            made += 1;
            made
        };
        pool.age();
        assert_eq!(pool.take((0x18, 40, 40), &mut make), (1, true));
        assert_eq!(pool.take((0x18, 72, 82), &mut make), (2, true));
        assert!(pool.sweep(2).is_empty());
        pool.age();
        assert_eq!(pool.take((0x18, 40, 40), &mut make), (1, false));
        pool.age();
        assert!(pool.sweep(2).is_empty());
        pool.age();
        assert_eq!(pool.sweep(2), vec![2]);
        assert_eq!(pool.drain(), vec![1]);
        assert!(pool.entries.is_empty());
    }
}
