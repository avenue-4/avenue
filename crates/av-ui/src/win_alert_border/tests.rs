//! The live frame path keeps the GUI on a retained layer and uploads only the screen tiles the screen damage names;
//! under the 3D view it clears only what the damage says was painted. These tests replay that path on the software
//! screen with the alert border inside a 3D view, so the yellow pause border must reach the uploaded layer when the
//! game pauses and leave it when the game resumes.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::prelude::ctx;
use av_iface::{BufferInterface, FakeRenderPropertiesInterface, Object, RenderPropertiesInterface};
use av_win::graphic_bind::{Damage, GGraphicSystem};
use av_win::win::{WinInterface, WinRef, Window, finish_new, redraw_skip};
use framework::math::Rect;
use graphic::{BufferColorType, PixelBuffer, ct};

use super::{RENDER_PROP_ALERT_BORDER, WinAlertBorder};

const W: i32 = 120;
const H: i32 = 90;
const CELL: i32 = 12;
const YELLOW: u32 = 0xffff_e000;

/// Render properties with only the alert border switched on.
struct Props;
impl Object for Props {}
impl FakeRenderPropertiesInterface for Props {
    fn bool_value(&self, value: u32) -> bool {
        value == RENDER_PROP_ALERT_BORDER
    }
}

/// A 3×3 grid of border cells: a 2-pixel yellow line along the outer side of each edge cell, the rest keyed
/// magenta, like the game's pause border art.
fn pause_image() -> Rc<dyn BufferInterface> {
    let b = PixelBuffer::new();
    let side = (3 * CELL).cast_unsigned();
    assert!(b.init(side, side, BufferColorType::new(ct::ARGB8888, 32)));
    for y in 0..side {
        for x in 0..side {
            let line = |v: u32| (1..3).contains(&v) || (side - 3..side - 1).contains(&v);
            b.set_pixel(x, y, if line(x) || line(y) { YELLOW } else { 0x00ff_00ff });
        }
    }
    b
}

/// What the frame path keeps between frames (`avenue::platform::frame::Path`, physical pixels): the damage since
/// the last hole clear (`None`: everything), the damage the next commit compares, and the layer the compositor
/// holds (the screen bits as last uploaded).
#[derive(Default)]
struct FramePath {
    painted: Option<Vec<Rect>>,
    commit: Option<Vec<Rect>>,
    layer: Vec<u8>,
}

fn add(into: &mut Option<Vec<Rect>>, d: Damage, rects: &[Rect]) {
    match d {
        Damage::None => {}
        Damage::All => *into = None,
        Damage::Rect(_) => {
            if let Some(v) = into.as_mut() {
                v.extend_from_slice(rects);
            }
        }
    }
}

fn take(gs: &GGraphicSystem, path: &RefCell<FramePath>) {
    let mut rects = Vec::new();
    let d = gs.take_damage_rects(&mut rects);
    let mut p = path.borrow_mut();
    add(&mut p.painted, d, &rects);
    add(&mut p.commit, d, &rects);
}

/// One frame: the plot (the stage runs inside the view's paint), then the commit: the damaged rows of the screen
/// are copied to the layer.
fn frame(wm: &av_win::mgr::WindowManager, gs: &GGraphicSystem, path: &RefCell<FramePath>) {
    wm.plot();
    take(gs, path);
    let mut p = path.borrow_mut();
    let p = &mut *p;
    let commit = p.commit.replace(Vec::new());
    gs.with_screen_bits(|bits, stride, w, h| {
        if p.layer.len() != bits.len() {
            p.layer = vec![0; bits.len()];
        }
        let rects = commit.unwrap_or_else(|| vec![Rect::new(0, 0, w.cast_signed(), h.cast_signed())]);
        for r in rects {
            let (l, rr) = (r.left.clamp(0, w.cast_signed()), r.right.clamp(0, w.cast_signed()));
            let (l, rr) = (l.cast_unsigned() as usize * 4, rr.cast_unsigned() as usize * 4);
            for y in r.top.clamp(0, h.cast_signed())..r.bottom.clamp(0, h.cast_signed()) {
                let row = y.cast_unsigned() as usize * stride;
                p.layer[row + l..row + rr].copy_from_slice(&bits[row + l..row + rr]);
            }
        }
    });
}

/// The byte offset of logical `(x, y)` in the screen bits.
fn offset(gs: &GGraphicSystem, x: i32, y: i32) -> usize {
    let s = gs.scale as usize;
    let stride = gs.with_screen_bits(|_, stride, _, _| stride).expect("screen");
    y.cast_unsigned() as usize * s * stride + x.cast_unsigned() as usize * s * 4
}

/// Whether the screen holds anything at logical `(x, y)`.
fn painted(gs: &GGraphicSystem, x: i32, y: i32) -> bool {
    let i = offset(gs, x, y);
    gs.with_screen_bits(|bits, _, _, _| bits[i..i + 4].iter().any(|&b| b != 0)).expect("screen")
}

/// Whether the layer shows anything at logical `(x, y)`.
fn shown(gs: &GGraphicSystem, path: &RefCell<FramePath>, x: i32, y: i32) -> bool {
    let i = offset(gs, x, y);
    path.borrow().layer[i..i + 4].iter().any(|&b| b != 0)
}

/// Behaviour: in live play (the GUI a retained layer over the 3D view), pausing sets the pause image on the alert
/// border and its yellow line reaches the uploaded layer along all four edges; resuming clears the image and the
/// line leaves the layer; pausing again brings it back. What the layer holds is always what the screen holds.
/// Why: the border is drawn straight into the screen's Graphic buffer, past the wrapper that reports screen damage,
/// so the frame path neither uploaded its pixels (the border never showed when pausing) nor cleared them.
#[test]
fn pausing_shows_the_border_on_the_ui_layer_and_resuming_takes_it_away() {
    ctx().set_render_properties(Some(Rc::new(Props) as Rc<dyn RenderPropertiesInterface>));
    redraw_skip::set_layered(true);
    let image = pause_image();
    // The yellow line of each edge, logical pixels: top, bottom, left, right, and the top-left corner.
    let line = [(W / 2, 1), (W / 2, H - 2), (1, H / 2), (W - 2, H / 2), (1, 1)];
    for scale in [1u32, 2] {
        let (wm, gs) = av_win::graphic_bind::setup_scaled(W.cast_unsigned(), H.cast_unsigned(), scale).unwrap();
        let path = Rc::new(RefCell::new(FramePath::default()));
        let main = wm.get_main_window().unwrap();
        let view: WinRef = finish_new(Stage {
            win: Window::new(),
            gs: gs.clone(),
            path: path.clone(),
            held: RefCell::new(Vec::new()),
        });
        view.init();
        view.set_id(redraw_skip::VIEW3D_WIN_ID);
        view.set_area(0, 0, W, H);
        main.child_add(&view);
        view.show_window();
        // As the city view makes it: sized to the view, blending, ignoring the mouse.
        let border = WinAlertBorder::new();
        let bw: WinRef = border.clone();
        bw.init();
        bw.set_area(0, 0, W, H);
        bw.set_flag(av_win::flags::PRIVATE_BUFFER, false);
        bw.set_flag(av_win::flags::IGNORE_MOUSE, true);
        bw.set_flag(av_win::flags::ALPHA_BLEND, true);
        view.child_add(&bw);
        bw.show_window();
        wm.invalidate_all_windows();
        let frames = |n: usize| (0..n).for_each(|_| frame(&wm, &gs, &path));
        let layer_is_screen = || gs.with_screen_bits(|bits, _, _, _| path.borrow().layer == bits).unwrap();

        frames(3);
        for &(x, y) in &line {
            assert!(!shown(&gs, &path, x, y), "scale {scale}: running, no border at ({x}, {y})");
        }
        for round in 0..2 {
            border.set_image(Some(&image));
            frames(3);
            for &(x, y) in &line {
                assert!(painted(&gs, x, y), "scale {scale} round {round}: paused, border painted at ({x}, {y})");
                assert!(shown(&gs, &path, x, y), "scale {scale} round {round}: paused, border uploaded at ({x}, {y})");
            }
            assert!(layer_is_screen(), "scale {scale} round {round}: paused, the layer holds the screen");
            assert!(!shown(&gs, &path, W / 2, H / 2), "scale {scale} round {round}: the centre stays clear");

            border.set_image(None);
            frames(3);
            for &(x, y) in &line {
                assert!(!painted(&gs, x, y), "scale {scale} round {round}: resumed, border cleared at ({x}, {y})");
                assert!(!shown(&gs, &path, x, y), "scale {scale} round {round}: resumed, no border at ({x}, {y})");
            }
            assert!(layer_is_screen(), "scale {scale} round {round}: resumed, the layer holds the screen");
        }
    }
    redraw_skip::set_layered(false);
    ctx().set_render_properties(None);
}

/// Behaviour: every screen pixel a border draw changes, with the full draw or the visible-band one, with or without
/// the centre, on windows larger and smaller than two cells, lies inside the screen damage the draw reports.
/// Why: the frame path compares and uploads only the damaged tiles (`AVENUE_DAMAGE_CHECK=1` asserts the same), so a
/// write outside the damage never reaches the window.
#[test]
fn every_pixel_a_border_draw_writes_is_inside_its_damage() {
    use av_win::draw::GraphicSystemInterface as _;
    let image = pause_image();
    let cell = Rect { left: 0, top: 0, right: CELL, bottom: CELL };
    let border = WinAlertBorder::new();
    type Draw<'a> = &'a dyn Fn(&Rc<dyn av_win::draw::BufferInterface>, &Rect, bool);
    let full: Draw = &|s, area, center| super::blt_edge(s, &image, &cell, area, center);
    let banded: Draw = &|s, area, center| border.blt_edge_visible(s, &image, &cell, area, center);
    for scale in [1u32, 2] {
        for (name, draw) in [("full", full), ("banded", banded)] {
            for center in [false, true] {
                for area in [
                    Rect { left: 0, top: 0, right: W, bottom: H },
                    Rect { left: 7, top: 5, right: 80, bottom: 61 },
                    Rect { left: 3, top: 2, right: 3 + CELL + 5, bottom: 2 + CELL + 3 },
                ] {
                    let (_wm, gs) =
                        av_win::graphic_bind::setup_scaled(W.cast_unsigned(), H.cast_unsigned(), scale).unwrap();
                    let screen = gs.active_draw_buffer().expect("screen");
                    assert!(screen.lock(av_win::draw::lock_flags::WRITE_BLT));
                    let context = screen.draw_context().expect("screen context");
                    context.reset_to_default_state();
                    context.set_alpha_blend(1);
                    context.set_blt_modulate(true);
                    let before = gs.with_screen_bits(|bits, _, _, _| bits.to_vec()).unwrap();
                    let mut rects = Vec::new();
                    let _ = gs.take_damage_rects(&mut rects);
                    draw(&screen, &area, center);
                    context.flush();
                    screen.unlock(av_win::draw::lock_flags::WRITE_BLT);
                    let d = gs.take_damage_rects(&mut rects);
                    let why = format!("{name} scale {scale} center {center} area {area:?}");
                    assert!(!matches!(d, Damage::All), "{why}: bounded damage");
                    gs.with_screen_bits(|bits, stride, w, h| {
                        let mut changed = 0;
                        for y in 0..h.cast_signed() {
                            for x in 0..w.cast_signed() {
                                let i = y.cast_unsigned() as usize * stride + x.cast_unsigned() as usize * 4;
                                if bits[i..i + 4] == before[i..i + 4] {
                                    continue;
                                }
                                changed += 1;
                                let inside =
                                    rects.iter().any(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom);
                                assert!(inside, "{why}: pixel ({x}, {y}) written outside the damage {rects:?}");
                            }
                        }
                        assert!(changed > 0, "{why}: the border is drawn");
                    });
                }
            }
        }
    }
}

/// The 3D view as the live frame path stages it: its `Paint` takes the damage and the exposed areas, asks which
/// windows over the view are held, and clears to zero what was painted or exposed inside its area except the held
/// areas (everything, and every record forgotten, after a full damage), handing the cleared rectangles to the commit.
struct Stage {
    win: Window,
    gs: Rc<GGraphicSystem>,
    path: Rc<RefCell<FramePath>>,
    held: RefCell<Vec<Rect>>,
}
impl WinInterface for Stage {
    av_win::impl_win_plumbing!(win);
    fn on_paint(&self) -> bool {
        take(&self.gs, &self.path);
        let mut exposed = Vec::new();
        av_win::exposed::take(&mut exposed);
        let mut held = self.held.borrow_mut();
        redraw_skip::held_areas(&mut exposed, &mut held);
        let s = self.gs.scale.cast_signed();
        let scaled = |r: &Rect| Rect::new(r.left * s, r.top * s, r.right * s, r.bottom * s);
        let hole = scaled(&self.get_area_absolute());
        let mut p = self.path.borrow_mut();
        let clear = match p.painted.replace(Vec::new()) {
            None => {
                redraw_skip::forget_all();
                vec![hole]
            }
            Some(mut painted) => {
                painted.extend(exposed.iter().map(scaled));
                let cut: Vec<Rect> = held.iter().map(scaled).collect();
                subtract(painted, &cut)
            }
        };
        self.gs.with_screen_bits(|bits, stride, w, h| {
            for r in &clear {
                let c = Rect::new(
                    r.left.max(hole.left).max(0),
                    r.top.max(hole.top).max(0),
                    r.right.min(hole.right).min(w.cast_signed()),
                    r.bottom.min(hole.bottom).min(h.cast_signed()),
                );
                if c.left >= c.right || c.top >= c.bottom {
                    continue;
                }
                for y in c.top..c.bottom {
                    let row = y.cast_unsigned() as usize * stride;
                    bits[row + c.left.cast_unsigned() as usize * 4..row + c.right.cast_unsigned() as usize * 4].fill(0);
                }
                if let Some(v) = p.commit.as_mut() {
                    v.push(c);
                }
            }
        });
        true
    }
}

/// `rects` minus every rectangle of `cut`.
fn subtract(rects: Vec<Rect>, cut: &[Rect]) -> Vec<Rect> {
    let mut out = rects;
    for c in cut {
        let mut next = Vec::with_capacity(out.len());
        for r in out {
            if r.left >= c.right || c.left >= r.right || r.top >= c.bottom || c.top >= r.bottom {
                next.push(r);
                continue;
            }
            if r.top < c.top {
                next.push(Rect::new(r.left, r.top, r.right, c.top));
            }
            if c.bottom < r.bottom {
                next.push(Rect::new(r.left, c.bottom, r.right, r.bottom));
            }
            let (t, b) = (r.top.max(c.top), r.bottom.min(c.bottom));
            if r.left < c.left {
                next.push(Rect::new(r.left, t, c.left, b));
            }
            if c.right < r.right {
                next.push(Rect::new(c.right, t, r.right, b));
            }
        }
        out = next;
    }
    out
}

/// A panel filling its area with one colour (into its private buffer, presented blended, when buffered); counts its
/// presents.
struct Panel {
    win: Window,
    color: Cell<u32>,
    presents: Cell<u32>,
}
impl WinInterface for Panel {
    av_win::impl_win_plumbing!(win);
    fn on_paint(&self) -> bool {
        if let Some(dc) = self.get_draw_context() {
            let a = self.get_area();
            dc.set_color(self.color.get());
            dc.fill(&Rect::new(0, 0, a.width(), a.height()));
        }
        true
    }
    fn plot_present(&self) -> bool {
        self.presents.set(self.presents.get() + 1);
        av_win::win::base::plot_present(self)
    }
}

fn panel(parent: &WinRef, color: u32, area: [i32; 4], buffered: bool) -> Rc<Panel> {
    let p = finish_new(Panel { win: Window::new(), color: Cell::new(color), presents: Cell::new(0) });
    p.init();
    p.set_area(area[0], area[1], area[2], area[3]);
    let r: WinRef = p.clone();
    parent.child_add(&r);
    if buffered {
        p.set_flag(av_win::flags::PRIVATE_BUFFER, true);
        p.set_flag(av_win::flags::ALPHA_BLEND, true);
    }
    p.show_window();
    p
}

/// The city screen in small: a staged 3D view the whole screen wide holding the alert border (as the city view makes
/// it) and, in front of the border, a translucent buffered panel across its top-left edge cells; in front of the view
/// a plain container holding another translucent buffered panel across the bottom-right cells.
struct City {
    wm: Rc<av_win::mgr::WindowManager>,
    gs: Rc<GGraphicSystem>,
    path: Rc<RefCell<FramePath>>,
    view: Rc<Stage>,
    border: Rc<WinAlertBorder>,
    inner: Rc<Panel>,
    front: WinRef,
}

fn city(scale: u32) -> City {
    let (wm, gs) = av_win::graphic_bind::setup_scaled(W.cast_unsigned(), H.cast_unsigned(), scale).unwrap();
    let path = Rc::new(RefCell::new(FramePath::default()));
    let main = wm.get_main_window().unwrap();
    let view =
        finish_new(Stage { win: Window::new(), gs: gs.clone(), path: path.clone(), held: RefCell::new(Vec::new()) });
    let vw: WinRef = view.clone();
    vw.init();
    vw.set_id(redraw_skip::VIEW3D_WIN_ID);
    vw.set_area(0, 0, W, H);
    main.child_add(&vw);
    vw.show_window();
    let border = WinAlertBorder::new();
    let bw: WinRef = border.clone();
    bw.init();
    bw.set_area(0, 0, W, H);
    bw.set_flag(av_win::flags::PRIVATE_BUFFER, false);
    bw.set_flag(av_win::flags::IGNORE_MOUSE, true);
    bw.set_flag(av_win::flags::ALPHA_BLEND, true);
    vw.child_add(&bw);
    bw.show_window();
    let inner = panel(&vw, 0x80ff_0000, [4, 4, 50, 30], true);
    let front: WinRef = finish_new(Window::new());
    front.init();
    front.set_area(60, 40, 115, 85);
    main.child_add(&front);
    front.show_window();
    let _ = panel(&front, 0x8000_ff00, [0, 0, 55, 45], true);
    wm.invalidate_all_windows();
    City { wm, gs, path, view, border, inner, front }
}

impl City {
    fn frame(&self) {
        frame(&self.wm, &self.gs, &self.path);
        let same = self.gs.with_screen_bits(|bits, _, _, _| self.path.borrow().layer == bits).unwrap();
        assert!(same, "the uploaded layer holds the screen: no write missed the damage");
    }
    fn screen(&self) -> Vec<u8> {
        self.gs.with_screen_bits(|bits, _, _, _| bits.to_vec()).unwrap()
    }
}

/// Behaviour (live play, GUI on a retained layer): while the game runs the alert border has no image, its paint
/// reports no screen write, and a panel over the view across the border's whole area is held and skipped from
/// frame to frame. Why: the border covers the whole 3D view; its plot used to count as a write over all of it every
/// frame, so nothing over the city view was ever skipped.
#[test]
fn an_idle_border_writes_nothing_and_keeps_the_panels_over_the_view_skipped() {
    ctx().set_render_properties(Some(Rc::new(Props) as Rc<dyn RenderPropertiesInterface>));
    redraw_skip::set_layered(true);
    let c = city(1);
    let mut areas = vec![Rect::new(0, 0, 1, 1)];
    areas.clear();
    assert!(c.border.paint_screen_areas(&mut areas), "the border says where its paint writes");
    assert!(areas.is_empty(), "no image: nothing, {areas:?}");
    (0..3).for_each(|_| c.frame());
    let presents = c.inner.presents.get();
    (0..3).for_each(|_| c.frame());
    assert_eq!(c.inner.presents.get(), presents, "the panel inside the view is skipped");
    let held = c.view.held.borrow();
    assert!(held.iter().any(|r| r.left <= 4 && r.top <= 4 && r.right >= 50 && r.bottom >= 30), "{held:?}");
    drop(held);
    redraw_skip::set_layered(false);
    ctx().set_render_properties(None);
}

/// Behaviour (live play): the paused border's paint reports exactly its four edge cells as screen writes, and taking
/// the image away (resuming) reports those cells exposed, so the frame path clears the yellow line even while the
/// border was skipped and its pixels were kept. Why: a held border is cut out of the clear; only its exposed cells
/// make the clear take them.
#[test]
fn a_paused_border_writes_its_edge_cells_and_resuming_exposes_them() {
    ctx().set_render_properties(Some(Rc::new(Props) as Rc<dyn RenderPropertiesInterface>));
    redraw_skip::set_layered(true);
    let c = city(1);
    let image = pause_image();
    c.border.set_image(Some(&image));
    let mut areas = Vec::new();
    assert!(c.border.paint_screen_areas(&mut areas));
    let cells = [
        Rect::new(0, 0, W, CELL),
        Rect::new(0, H - CELL, W, H),
        Rect::new(0, CELL, CELL, H - CELL),
        Rect::new(W - CELL, CELL, W, H - CELL),
    ];
    assert_eq!(areas, cells.to_vec());
    (0..4).for_each(|_| c.frame());
    let mut exposed = Vec::new();
    av_win::exposed::take(&mut exposed);
    c.border.set_image(None);
    av_win::exposed::take(&mut exposed);
    for r in cells {
        assert!(
            exposed.iter().any(|e| e.left <= r.left && e.top <= r.top && e.right >= r.right && e.bottom >= r.bottom),
            "{r:?} exposed: {exposed:?}"
        );
    }
    areas.clear();
    assert!(c.border.paint_screen_areas(&mut areas) && areas.is_empty(), "{areas:?}");
    (0..3).for_each(|_| c.frame());
    for (x, y) in [(W / 2, 1), (1, H / 2), (W - 2, H / 2)] {
        assert!(!painted(&c.gs, x, y), "resumed: the line is cleared at ({x}, {y})");
    }
    av_win::exposed::set_enabled(false);
    redraw_skip::set_layered(false);
    ctx().set_render_properties(None);
}

/// One run of the event script: the screen after every frame and how many times the panel inside the view was
/// presented.
fn script(layered: bool, scale: u32) -> (Vec<Vec<u8>>, u32) {
    redraw_skip::set_layered(layered);
    let c = city(scale);
    let image = pause_image();
    let mut behind = None;
    let mut shots = Vec::new();
    for step in 0..24 {
        match step {
            3 => c.border.set_image(Some(&image)),
            7 => {
                c.inner.color.set(0x8000_00ff);
                c.inner.invalidate_self();
            }
            9 => c.front.set_area(62, 42, 117, 87),
            11 => {
                let vw: WinRef = c.view.clone();
                let b = panel(&vw, 0xff80_8080, [20, 20, 40, 40], false);
                b.send_to_back();
                behind = Some(b);
            }
            13 => c.border.set_image(None),
            15 => {
                c.front.hide_window();
            }
            17 => {
                c.front.show_window();
            }
            19 => {
                if let Some(b) = behind.as_ref() {
                    b.hide_window();
                }
            }
            21 => c.border.set_image(Some(&image)),
            _ => {}
        }
        c.frame();
        shots.push(c.screen());
    }
    redraw_skip::set_layered(false);
    (shots, c.inner.presents.get())
}

/// Behaviour (live play): the same events (pause, a panel repainted, a panel moved, a window appearing behind a
/// held one, resume, a panel hidden and shown, pause again) leave exactly the same screen after every frame with the
/// GUI on a retained layer, where clean panels and the border are skipped and kept, as when everything is plotted
/// every frame; and every changed pixel is inside the damage the frame path uploads. Why: the skip is only an
/// optimisation; a translucent panel presented twice over its kept pixels, a kept pixel under a window that paints
/// again, or a border line left behind would all show here.
#[test]
fn skipping_over_the_view_leaves_the_screen_of_a_full_plot_every_frame() {
    ctx().set_render_properties(Some(Rc::new(Props) as Rc<dyn RenderPropertiesInterface>));
    for scale in [1u32, 2] {
        let (full, full_presents) = script(false, scale);
        let (skipped, skipped_presents) = script(true, scale);
        for (i, (a, b)) in full.iter().zip(&skipped).enumerate() {
            let first = a.iter().zip(b).position(|(x, y)| x != y);
            assert!(first.is_none(), "scale {scale} frame {i}: the screens differ at byte {first:?}");
        }
        assert!(
            skipped_presents < full_presents,
            "scale {scale}: the panel is skipped on steady frames ({skipped_presents} of {full_presents} presents)"
        );
    }
    av_win::exposed::set_enabled(false);
    ctx().set_render_properties(None);
}
