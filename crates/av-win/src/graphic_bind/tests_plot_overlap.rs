//! Repaint of overlapping siblings on the software screen (bug B0443: the region UI flickering while the full-screen 3D region view repaints under it).
//! The composite pass clears a window's invalid flag only when the window has both a private buffer and a parent, so a window without a private buffer repaints on every plot pass. A buffered window that is not invalid is still blitted from its buffer. Children are plotted back to front after the parent's paint. So when a background sibling repaints, every later sibling over it is drawn again on the same frame, after it, without any extra invalidation.

use super::*;
use crate::win::{WinInterface, WinRef, Window, finish_new};
use std::cell::RefCell;

type Log = Rc<RefCell<Vec<u32>>>;

/// Fills its area with `color` and logs its id on every `Paint`.
struct Recorder {
    win: Window,
    color: u32,
    log: Log,
}
impl WinInterface for Recorder {
    crate::impl_win_plumbing!(win);
    fn on_paint(&self) -> bool {
        self.log.borrow_mut().push(self.get_id());
        if let Some(dc) = self.get_draw_context() {
            let a = self.get_area();
            dc.set_color(self.color);
            dc.fill(&Rect::new(0, 0, a.width(), a.height()));
        }
        true
    }
}

fn add(parent: &WinRef, log: &Log, id: u32, color: u32, area: (i32, i32, i32, i32)) -> WinRef {
    let w: WinRef = finish_new(Recorder { win: Window::new(), color, log: log.clone() });
    w.init();
    w.set_id(id);
    w.set_area(area.0, area.1, area.2, area.3);
    parent.child_add(&w);
    w.show_window();
    w
}

fn pixel(gs: &GGraphicSystem, x: usize, y: usize) -> [u8; 3] {
    let rgba = gs.screen_rgba();
    let w = gs.physical_size().0 as usize;
    let i = (y * w + x) * 4;
    [rgba[i], rgba[i + 1], rgba[i + 2]]
}

const BG: u32 = 1;
const PANEL: u32 = 2;
const BUTTON: u32 = 3;
const BUFFERED: u32 = 4;
const BUFFERED_CHILD: u32 = 5;
const FAR: u32 = 6;

struct Scene {
    wm: Rc<crate::mgr::WindowManager>,
    gs: Rc<GGraphicSystem>,
    log: Log,
    bg: WinRef,
    _keep: Vec<WinRef>,
}

/// A full-screen background (the region 3D view) and, in front of it, a plain panel with a button, a
/// private-buffer panel with a child, and a second private-buffer window away from both panels.
fn scene() -> Scene {
    let (wm, gs) = setup(100, 60).expect("graphic setup");
    let main = wm.get_main_window().unwrap();
    let log: Log = Rc::new(RefCell::new(Vec::new()));
    let bg = add(&main, &log, BG, 0xFF10_2030, (0, 0, 100, 60));
    let panel = add(&main, &log, PANEL, 0xFFFF_0000, (5, 5, 35, 35));
    let button = add(&panel, &log, BUTTON, 0xFF00_FF00, (5, 5, 15, 15));
    let buffered = add(&main, &log, BUFFERED, 0xFF00_00FF, (50, 5, 90, 35));
    buffered.set_flag(crate::flags::PRIVATE_BUFFER, true);
    let child = add(&buffered, &log, BUFFERED_CHILD, 0xFFFF_FF00, (5, 5, 15, 15));
    let far = add(&main, &log, FAR, 0xFF00_FFFF, (60, 45, 70, 55));
    far.set_flag(crate::flags::PRIVATE_BUFFER, true);
    wm.invalidate_all_windows();
    wm.plot();
    Scene { wm, gs, log, bg, _keep: vec![panel, button, buffered, child, far] }
}

fn check_screen(s: &Scene) {
    assert_eq!(pixel(&s.gs, 1, 1), [0x10, 0x20, 0x30], "background");
    assert_eq!(pixel(&s.gs, 30, 30), [0xFF, 0, 0], "plain panel");
    assert_eq!(pixel(&s.gs, 12, 12), [0, 0xFF, 0], "button of the plain panel");
    assert_eq!(pixel(&s.gs, 80, 30), [0, 0, 0xFF], "buffered panel");
    assert_eq!(pixel(&s.gs, 57, 12), [0xFF, 0xFF, 0], "child of the buffered panel");
    assert_eq!(pixel(&s.gs, 65, 50), [0, 0xFF, 0xFF], "far buffered window");
}

/// Frame 1 paints the whole tree back to front: the background, then each later sibling and its children.
#[test]
fn the_first_frame_paints_back_to_front() {
    let s = scene();
    assert_eq!(*s.log.borrow(), vec![BG, PANEL, BUTTON, BUFFERED, BUFFERED_CHILD, FAR]);
    check_screen(&s);
}

/// Frame 2 with only the background invalidated (`InvalidateSelfAndParents`, as a city hover does):
/// the background repaints, the windows without a private buffer repaint after it (their repaint
/// flag is never cleared), the buffered windows are blitted from their buffers without a `Paint`,
/// and every panel is still on the screen over the background.
#[test]
fn repainting_the_background_keeps_the_windows_over_it() {
    let s = scene();
    s.log.borrow_mut().clear();
    s.bg.invalidate_self_and_parents();
    s.wm.plot();
    assert_eq!(*s.log.borrow(), vec![BG, PANEL, BUTTON]);
    check_screen(&s);
}

/// Draw roots over the background are queued to the plot strategy and plotted after the whole pass, as are the later siblings that overlap a queued root (the `covered` list). The background repaints first, then the root, then the window in front of it.
/// A draw root queues all of its children in turn, each with flag `0x4000000`, so the root's button comes after the sibling queued before it.
#[test]
fn draw_roots_over_a_repainting_background_stay_on_top_in_z_order() {
    let (wm, gs) = setup(100, 60).expect("graphic setup");
    let main = wm.get_main_window().unwrap();
    let log: Log = Rc::new(RefCell::new(Vec::new()));
    let bg = add(&main, &log, BG, 0xFF10_2030, (0, 0, 100, 60));
    let root = add(&main, &log, PANEL, 0xFFFF_0000, (5, 5, 35, 35));
    root.set_flag(crate::flags::DRAW_ROOT, true);
    let button = add(&root, &log, BUTTON, 0xFF00_FF00, (5, 5, 15, 15));
    // A plain window in front of the root, overlapping it: queued behind it, not painted under it.
    let over = add(&main, &log, FAR, 0xFF00_FFFF, (30, 30, 45, 45));
    wm.invalidate_all_windows();
    wm.plot();
    for _ in 0..2 {
        log.borrow_mut().clear();
        bg.invalidate_self_and_parents();
        wm.plot();
        assert_eq!(*log.borrow(), vec![BG, PANEL, FAR, BUTTON]);
        assert_eq!(pixel(&gs, 1, 1), [0x10, 0x20, 0x30], "background");
        assert_eq!(pixel(&gs, 20, 20), [0xFF, 0, 0], "draw root");
        assert_eq!(pixel(&gs, 12, 12), [0, 0xFF, 0], "button of the draw root");
        assert_eq!(pixel(&gs, 32, 32), [0, 0xFF, 0xFF], "window in front of the draw root");
    }
    drop((root, button, over));
}

/// The same with nothing invalidated by hand: a plain frame repaints the unbuffered windows in z-order and
/// only presents the buffered ones.
#[test]
fn a_frame_without_changes_repaints_only_unbuffered_windows() {
    let s = scene();
    for _ in 0..3 {
        s.log.borrow_mut().clear();
        s.wm.plot();
        assert_eq!(*s.log.borrow(), vec![BG, PANEL, BUTTON]);
        check_screen(&s);
    }
}

/// Paints the way the classic UI's bitmap windows and the tertiary menu frame (the road, rail and zone flyouts) do:
/// it locks the buffer it draws to and blits an image over its `area_to_draw_to`. With a draw system that area is
/// relative to the window, and the screen's draw context, offset to the window by the plot, moves the blit there.
struct BufferBlitter {
    win: Window,
    image: Rc<dyn crate::draw::BufferInterface>,
}
impl WinInterface for BufferBlitter {
    crate::impl_win_plumbing!(win);
    fn on_paint(&self) -> bool {
        let Some(dst) = self.win.buffer_to_draw_to_ref() else { return true };
        if dst.lock(crate::draw::lock_flags::WRITE_BLT) {
            let src = self.image.get_buffer_area();
            dst.blt(&*self.image, &src, &self.win.area_to_draw_to(), None);
            dst.unlock(crate::draw::lock_flags::WRITE_BLT);
        }
        true
    }
}

/// Behaviour (the classic road flyout sliced at the top on a tall full screen): a window high on a tall screen
/// blits its image through the buffer it draws to. The pixels land on the window's place on the screen, and the
/// screen damage, which tells the frame path what to upload to the window, must be that same place. Reported at the
/// window's own coordinates (the screen's top-left corner) instead, the rows of the window that no other write
/// covered never reached the window, and the 3D showed through them.
#[test]
fn a_blit_through_the_window_buffer_is_damaged_where_it_lands() {
    let (wm, gs) = setup(400, 800).expect("graphic setup");
    let main = wm.get_main_window().unwrap();
    let image = gs.create_buffer().expect("a buffer");
    assert!(image.init(129, 241, crate::draw::color_type::XRGB8888));
    if image.lock(crate::draw::lock_flags::WRITE_DISCARD) {
        image.fill_all(image.convert_rgb_value_to_native(0xC0, 0x80, 0xA0), None);
        image.unlock(crate::draw::lock_flags::WRITE_DISCARD);
    }
    let flyout: WinRef = finish_new(BufferBlitter { win: Window::new(), image });
    flyout.init();
    flyout.set_area(75, 489, 204, 730);
    main.child_add(&flyout);
    flyout.show_window();
    wm.invalidate_all_windows();
    wm.plot();
    let mut rects = Vec::new();
    // The first frame of a screen is all damaged; the next one reports only what the windows wrote.
    assert_eq!(gs.take_damage_rects(&mut rects), Damage::All);
    flyout.invalidate_self_and_parents();
    wm.plot();
    gs.take_damage_rects(&mut rects);
    let on_screen = flyout.get_area_absolute();
    assert_eq!(on_screen, Rect::new(75, 489, 204, 730));
    assert_eq!(pixel(&gs, 76, 490), [0xC0, 0x80, 0xA0], "the blit lands on the window's place");
    assert!(
        rects.iter().any(|r| r.left <= on_screen.left
            && r.top <= on_screen.top
            && r.right >= on_screen.right
            && r.bottom >= on_screen.bottom),
        "the damage covers the window's place on the screen: {rects:?}"
    );
    assert!(
        rects.iter().all(|r| r.top >= on_screen.top - 1 && r.left >= on_screen.left - 1),
        "nothing is reported at the window's own coordinates: {rects:?}"
    );
}
