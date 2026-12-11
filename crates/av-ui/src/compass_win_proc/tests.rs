//! The compass procedure and the redraw skip (live play only): the procedure leaves the compass's paint messages
//! alone, so the compass paints its default look, and the camera rotation reaches the screen only through which of
//! its rotation children is visible. A probe window inside the compass counts its paints: when the compass's subtree
//! is skipped as a whole the probe is not painted.

use std::cell::Cell;
use std::hash::{DefaultHasher, Hash};
use std::rc::Rc;

use ::av_networks::fakes::{FakeRender3DInterface, Val};
use av_iface::prelude::ctx;
use av_win::controls::r#gen::{WinGen, WinGenInterface, gen_flag, msg_type};
use av_win::testing::{self, TestGraphicSystem};
use av_win::win::{WinInterface, WinProcInterface, WinRef, Window, finish_new};
use framework::math::Rect;

use super::CompassWinProc;

/// The compass window's id in the city HUD.
const COMPASS_ID: u32 = 0xea8c_ad14;
const RED: u32 = 0xFFFF_0000;
/// The colours of the four rotation children (ids `COMPASS_ID + 1` to `+ 4`).
const ROTATION_COLORS: [u32; 4] = [0xFF00_FF00, 0xFF00_00FF, 0xFFFF_FF00, 0xFF00_FFFF];

/// The camera control: only its rotation is read.
struct Cam(Cell<i32>);
impl framework::Object for Cam {}
impl av_iface::FakeSerializable for Cam {}
impl av_iface::FakeCameraControlInterface for Cam {
    fn get_rotation(&self) -> i32 {
        self.0.get()
    }
}

/// A window drawing straight on the screen whose pure paint fills its area with one colour; counts its paints.
struct Probe {
    win: Window,
    paints: Cell<u32>,
}

impl WinInterface for Probe {
    av_win::impl_win_plumbing!(win);
    fn on_paint(&self) -> bool {
        self.paints.set(self.paints.get() + 1);
        if let Some(dc) = self.get_draw_context() {
            let a = self.get_area();
            dc.set_color(RED);
            dc.fill(&Rect::new(0, 0, a.width(), a.height()));
        }
        true
    }
    fn paint_state(&self, h: &mut DefaultHasher) -> bool {
        RED.hash(h);
        true
    }
}

/// A generic window without a procedure filled with `fill`, no outline.
fn gen_window(parent: &WinRef, id: u32, area: [i32; 4], fill: u32) -> Rc<WinGen> {
    let g = WinGen::new();
    g.set_win_gen_flag(gen_flag::NO_TITLE_BAR, true);
    g.init();
    g.set_id(id);
    g.set_area(area[0], area[1], area[2], area[3]);
    let gw: WinRef = g.clone();
    parent.child_add(&gw);
    g.set_win_gen_flag(gen_flag::NO_OUTLINE, true);
    g.set_fill_color_rgb(fill);
    g.show_window();
    g
}

fn pixel(gs: &TestGraphicSystem, x: usize, y: usize) -> [u8; 3] {
    let px = gs.screen.to_rgba();
    let i = (y * 160 + x) * 4;
    [px[i], px[i + 1], px[i + 2]]
}

fn rgb(c: u32) -> [u8; 3] {
    let [_, r, g, b] = c.to_be_bytes();
    [r, g, b]
}

/// Plots `n` frames and returns how many times the probe was painted in them.
fn paints_over(wm: &av_win::WindowManager, p: &Probe, n: u32) -> u32 {
    let before = p.paints.get();
    for _ in 0..n {
        wm.plot();
    }
    p.paints.get() - before
}

/// Behaviour: the compass procedure answers none of the generic window's paint messages (`PAINT_BEGIN`, `PAINT`,
/// `PAINT_END`) through either message method, and declares its paint pure without hashing anything. Why: the
/// compass shows the rotation only by making one of its children visible, so its own paint is the default one.
#[test]
fn the_compass_procedure_leaves_the_paint_messages_alone_and_declares_a_pure_paint() {
    let (_wm, _gs) = testing::setup(160, 80);
    let compass = WinGen::new();
    compass.init();
    let proc_ = CompassWinProc::new();
    for t in [msg_type::PAINT_BEGIN, msg_type::PAINT, msg_type::PAINT_END] {
        let mut m = av_win::Message::new(t, 0, 0, 0);
        assert!(!proc_.do_win_proc_message(compass.as_ref(), &mut m), "{t:#x} not answered");
        assert!(!proc_.do_win_msg(compass.as_ref(), t, 0, 0, 0, None), "{t:#x} not answered");
    }
    let mut h = DefaultHasher::new();
    let before = std::hash::Hasher::finish(&h);
    assert!(proc_.paint_state(&mut h), "a pure paint");
    assert_eq!(std::hash::Hasher::finish(&h), before, "nothing of its own to hash");
}

/// Behaviour: in live play a clean compass with its procedure is skipped with its children on steady frames; when
/// the camera turns, the procedure shows another rotation child and the compass plots again at once with the new
/// child's pixels; the same rotation again changes nothing and keeps the skip; a new fill colour plots it again.
/// The deterministic kernel paints it every frame. Why: the compass sits on the main HUD panel, which can only be
/// skipped as a whole when every window in it has a pure paint.
#[test]
fn a_clean_compass_is_skipped_until_the_camera_turns() {
    let (wm, gs) = testing::setup(160, 80);
    let main = wm.get_main_window().unwrap();
    let cam = Rc::new(Cam(Cell::new(0)));
    let renderer = FakeRender3DInterface::new("ren");
    renderer.ret("GetCameraControl", Val::obj(cam.clone() as Rc<dyn av_iface::CameraControlInterface>));
    ctx().set_renderer(Some(renderer.clone() as Rc<dyn av_iface::Render3DInterface>));

    let compass = gen_window(&main, COMPASS_ID, [40, 10, 100, 60], RED);
    let cw: WinRef = compass.clone();
    for (i, c) in (1u32..).zip(ROTATION_COLORS) {
        gen_window(&cw, COMPASS_ID + i, [10, 10, 30, 30], c);
    }
    let probe = finish_new(Probe { win: Window::new(), paints: Cell::new(0) });
    probe.init();
    probe.set_area(40, 30, 50, 40);
    let pw: WinRef = probe.clone();
    cw.child_add(&pw);
    probe.show_window();
    let proc_ = CompassWinProc::new();
    compass.set_win_proc(Some(proc_.clone() as Rc<dyn WinProcInterface>));
    proc_.update_rotation();
    wm.invalidate_all_windows();
    wm.plot();
    assert_eq!(pixel(&gs, 60, 30), rgb(ROTATION_COLORS[0]), "rotation 0: the first child");
    assert_eq!(paints_over(&wm, &probe, 3), 0, "steady frames: the compass is skipped");

    cam.0.set(2);
    proc_.update_rotation();
    assert_eq!(paints_over(&wm, &probe, 1), 1, "the camera turned: plotted");
    assert_eq!(pixel(&gs, 60, 30), rgb(ROTATION_COLORS[2]), "rotation 2: the third child");
    assert_eq!(paints_over(&wm, &probe, 3), 0, "clean again: skipped");

    proc_.update_rotation();
    assert_eq!(paints_over(&wm, &probe, 3), 0, "the same rotation: still skipped");

    compass.set_fill_color_rgb(ROTATION_COLORS[1]);
    assert_eq!(paints_over(&wm, &probe, 1), 1, "a new fill colour: plotted");
    assert_eq!(pixel(&gs, 45, 15), rgb(ROTATION_COLORS[1]));
    assert_eq!(paints_over(&wm, &probe, 3), 0);
    {
        let _det = framework::clock::deterministic_on_this_thread(true);
        assert_eq!(paints_over(&wm, &probe, 3), 3, "deterministic: plotted every frame");
    }
    ctx().set_renderer(None);
}
