//! The HUD's window: opens over the scene, paints the layer every frame and turns input into calls.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use av_iface::prelude::ctx;
use av_win::WinRef;
use av_win::controls::r#gen::{self as wgen, WinGen, WinGenInterface, gen_flag};
use av_win::message::Message;
use av_win::platform::Gesture;
use av_win::rz::Cursor;
use av_win::win::{self, WinInterface, WinMessageFilter};
use avenue_ui::{
    CityMode, Disposition, PointerButton, Size, ThemeSet, UiCall, UiInput, UiLayer, UiSession, UiStateSnapshot,
};
use avenue_ui_blitz::BlitzBackend;
use framework::cast::*;
use graphic::wgpu_driver::compositor::{Compositor, HudFrame};

use super::game::{
    CMD_BULLDOZE, CMD_CANCEL_TOOL, CMD_MODE_GOD, CMD_MODE_MAYOR, CMD_MODE_MY_SIM, CMD_PAUSE_TOGGLE, CMD_QUERY,
    CMD_SPEED,
};
use super::minimap::{MapView, union};
use super::watch::{DirWatch, load_themes};
use super::{
    Cost, Scene, advisors, budget, build, city, compat, extras, faces, layout, media, mod_settings, pictures, query,
    region, views,
};
use crate::view3_d_win::View3DWin;

// ---- The frame-rate badge ------------------------------------------------------------------------------------------

/// How long frames are counted before the badge's line changes, so it repaints about four times a second.
const FPS_WINDOW: Duration = Duration::from_millis(250);

/// Averages the intervals between drawn frames over [`FPS_WINDOW`].
#[derive(Default)]
struct FpsMeter {
    since: Option<Instant>,
    frames: u32,
    text: String,
}

impl FpsMeter {
    /// Counts the frame drawn at `now` and returns the badge's line, empty until the first window is over.
    fn frame(&mut self, now: Instant) -> &str {
        let Some(since) = self.since else {
            self.since = Some(now);
            return &self.text;
        };
        self.frames += 1;
        let elapsed = now.saturating_duration_since(since);
        if elapsed >= FPS_WINDOW {
            let seconds = elapsed.as_secs_f64() / f64::from(self.frames);
            self.text = format!("{:.0} FPS · {:.1} ms", seconds.recip(), seconds * 1000.0);
            self.since = Some(now);
            self.frames = 0;
        }
        &self.text
    }
}

// ---- The trackpad --------------------------------------------------------------------------------------------------

/// Takes trackpad gestures first while the HUD is up: a scroll over one of its lists moves the list point for point
/// (without this it arrives as coarse wheel notches). Every other gesture is the city view's, as before.
fn take_trackpad(hud: &Rc<HudWin>) {
    let hud = Rc::downgrade(hud);
    av_win::platform::set_gesture_handler(Some(Rc::new(move |gesture: &Gesture| {
        if let Gesture::Scroll { x, y, dx, dy, .. } = *gesture
            && hud.upgrade().is_some_and(|hud| hud.trackpad_scroll(x, y, dx, dy))
        {
            return true;
        }
        crate::trackpad::handle(gesture)
    })));
}

// ---- The window ----------------------------------------------------------------------------------------------------

/// The HUD's window: a child of the scene's window (the city view or the region screen), as large as it, that draws
/// nothing into the game's screen (the picture goes to the compositor) and takes the mouse only where the HUD has
/// an element.
pub struct HudWin {
    r#gen: WinGen,
    pub(super) scene: Scene,
    pub(super) session: RefCell<UiSession<BlitzBackend>>,
    pub(super) layer: RefCell<UiLayer>,
    /// The view's logical size and the scale the session was last given.
    pub(super) size: Cell<(i32, i32, u32)>,
    map: RefCell<MapView>,
    watch: RefCell<Option<DirWatch>>,
    /// Whether the pointer was last seen over the HUD.
    hovering: Cell<bool>,
    /// The key filter that hands typed text to the HUD's text fields; on the window manager while the HUD is open.
    keys: RefCell<Option<Rc<dyn WinMessageFilter>>>,
    pub(super) cost: Cell<Cost>,
    /// Measures the frame rate while the badge is shown.
    fps: RefCell<FpsMeter>,
    /// True only when the theme is the one built into the game, not loaded from a folder.
    pub(super) is_builtin_theme: bool,
}

/// Whether the theme that is up may answer or tick the game's own questions (the confirmations before a delete or an
/// abandon). A theme loaded from a folder is untrusted markup that could answer the question for the player, so it
/// may not; Escape still dismisses a question. `builtin` is `None` with no theme up.
pub(super) fn modal_calls_allowed(builtin: Option<bool>) -> bool {
    region::destructive_calls_allowed(builtin)
}

/// Whether a theme loaded from `dir` (`None`: the one built into the game) is the built-in theme. Only where the
/// theme came from counts: a folder can declare any id in its own `theme.toml`, `default` included.
pub(super) fn is_builtin_source(dir: Option<&std::path::Path>) -> bool {
    dir.is_none()
}

impl HudWin {
    pub(super) fn open(scene: &Scene, theme: &str, scale: u32) -> Option<Rc<HudWin>> {
        let parent = scene.window();
        let (w, h) = (parent.get_w().max(1), parent.get_h().max(1));
        let dir = super::theme_dir();
        // Only the theme that ships with the game is trusted with the calls that destroy data. A folder theme, the
        // environment's or a mod's, is untrusted whatever id its own manifest declares.
        let is_builtin_theme = is_builtin_source(dir.as_deref());
        let themes = load_themes(theme, dir.as_deref());
        for error in &themes.errors {
            crate::log_line!("avenue: html ui: {error}");
        }
        let size = Size { width: w.cast_unsigned() * scale, height: h.cast_unsigned() * scale };
        let factor = scale.to_f32_lossy();
        let mut backend = BlitzBackend::new(size, factor);
        backend.set_picture_source(pictures::source());
        let session = UiSession::new(backend, themes, size, factor);
        crate::log_line!(
            "avenue: html ui: theme {} on blitz {} ({}x{} at {scale}x)",
            session.themes().id(),
            avenue_ui_blitz::BLITZ_VERSION,
            size.width,
            size.height
        );
        let hud = win::finish_new(HudWin {
            r#gen: WinGen::new_data(),
            scene: scene.clone(),
            session: RefCell::new(session),
            layer: RefCell::new(UiLayer::default()),
            size: Cell::new((w, h, scale)),
            map: RefCell::new(MapView::default()),
            watch: RefCell::new(dir.map(DirWatch::new)),
            hovering: Cell::new(false),
            keys: RefCell::new(None),
            cost: Cell::new(Cost::default()),
            fps: RefCell::default(),
            is_builtin_theme,
        });
        // A bare surface: no title bar or close button, not draggable, and Escape does not close it.
        hud.set_win_gen_flag(gen_flag::NO_TITLE_BAR, true);
        hud.set_win_gen_flag(gen_flag::MOVEABLE | gen_flag::DEFAULT_KEYS | gen_flag::CLOSE_VISIBLE, false);
        let me: WinRef = hud.clone();
        me.set_area(0, 0, w, h);
        if !parent.child_add(&me) {
            return None;
        }
        // While one of the game's dialogs is modal, the clicks outside it still reach the HUD where it has an
        // element: the HUD's own copy of the dialog stays clickable.
        if let Some(wm) = av_win::services::wm() {
            wm.set_overlay(Some(&me));
            let keys = build::TextKeys::new(&hud);
            wm.register_key_filter(keys.clone());
            *hud.keys.borrow_mut() = Some(keys);
        }
        me.show_window();
        me.pull_to_front();
        take_trackpad(&hud);
        if let Scene::Region(screen) = scene {
            region::take_over(screen);
        }
        Some(hud)
    }

    /// Takes the window off the scene.
    ///
    /// `give_back` says whether the screen under the HUD lives on: the region's classic labels and signposts then
    /// come back as they were. A screen that is being destroyed is given nothing.
    pub(super) fn shut(&self, give_back: bool) {
        faces::release();
        // The trackpad is the city view's again.
        crate::trackpad::install();
        if give_back && let Scene::Region(screen) = &self.scene {
            region::give_back(screen);
        }
        if let Some(wm) = av_win::services::wm()
            && wm.get_overlay().is_some_and(|overlay| std::ptr::addr_eq(Rc::as_ptr(&overlay), self))
        {
            wm.set_overlay(None);
        }
        if let (Some(wm), Some(keys)) = (av_win::services::wm(), self.keys.borrow_mut().take()) {
            wm.unregister_key_filter(&keys);
        }
        let Some(me) = self.as_win_ref() else { return };
        let parent = self.scene.window();
        me.hide_window();
        parent.child_remove(&me);
        parent.invalidate_self();
    }

    /// A two-finger scroll at a screen point: true when the HUD is on top there and has a list under the fingers, which
    /// then moves by exactly the gesture's points: a list that scrolls down by `dy`, a row that scrolls across by `dx`
    /// (or by `dy`, when the row has no other way to go).
    fn trackpad_scroll(&self, x: i32, y: i32, dx: f64, dy: f64) -> bool {
        let Some(wm) = av_win::services::wm() else { return false };
        let Some(me) = self.as_win_ref() else { return false };
        let top = wm.get_main_window().and_then(|main| main.get_child_window_from_cursor_point(x, y));
        if !top.is_some_and(|top| top.win().handle() == me.win().handle()) {
            return false;
        }
        let (mut left, mut upper) = (0, 0);
        me.window_to_screen_coordinates(&mut left, &mut upper);
        let (x, y) = ((x - left).to_f32_lossy(), (y - upper).to_f32_lossy());
        if !self.session.try_borrow_mut().is_ok_and(|mut s| s.backend_mut().scrolls_at(x, y)) {
            return false;
        }
        self.route(&UiInput::Pan { x, y, dx: dx.to_f32_lossy(), dy: dy.to_f32_lossy() })
    }

    /// Whether a field of the HUD has the keyboard.
    pub(super) fn editing(&self) -> bool {
        self.session.try_borrow().is_ok_and(|session| session.editing().is_some())
    }

    fn as_win_ref(&self) -> Option<WinRef> {
        self.scene.window().win().children().iter().find(|c| std::ptr::addr_eq(Rc::as_ptr(c), self)).cloned()
    }

    /// One frame: the theme folder looked at, the scene's state given to the
    /// session, the damaged part painted and uploaded.
    pub(super) fn update(&self, comp: Option<&Compositor>, scale: u32, dt: f32) {
        let started = Instant::now();
        let parent = self.scene.window();
        let (w, h) = (parent.get_w().max(1), parent.get_h().max(1));
        let Ok(mut session) = self.session.try_borrow_mut() else { return };
        if (w, h, scale) != self.size.get() {
            self.size.set((w, h, scale));
            let size = Size { width: w.cast_unsigned() * scale, height: h.cast_unsigned() * scale };
            session.resize(size, scale.to_f32_lossy());
            if let Some(me) = self.as_win_ref() {
                me.set_area(0, 0, w, h);
            }
        }
        if self.watch.borrow_mut().as_mut().is_some_and(DirWatch::changed) {
            let dir = self.watch.borrow().as_ref().map(|w| w.dir.clone());
            let themes = load_themes(session.themes().id(), dir.as_deref());
            crate::log_line!("avenue: html ui: theme folder changed, reloaded ({} problem(s))", themes.errors.len());
            for error in &themes.errors {
                crate::log_line!("avenue: html ui: {error}");
            }
            session.reload(themes);
        }
        let mut snapshot = self.read();
        if snapshot.show_fps {
            self.fps.borrow_mut().frame(started).clone_into(&mut snapshot.fps_text);
        } else {
            self.fps.take();
        }
        session.set_state(&snapshot);
        session.tick(dt);

        let mut layer = self.layer.borrow_mut();
        let paint_started = Instant::now();
        let painted = session.paint(&mut layer);
        let paint_time = paint_started.elapsed();
        let mut dirty = if painted { layer.damage } else { None };
        let mut map = self.map.borrow_mut();
        let mut redraw_map = false;
        if let Some(area) = dirty {
            let regions = session.view_regions();
            faces::place(&regions, &parent, &layer, scale);
            let region = regions.into_iter().find(|r| r.name == "minimap");
            let factor = scale.to_f32_lossy();
            let rect = region.map_or([0; 4], |r| {
                let x0 = (r.rect.x * factor).round().max(0.0).trunc_sat::<u32>().min(layer.width);
                let y0 = (r.rect.y * factor).round().max(0.0).trunc_sat::<u32>().min(layer.height);
                let x1 = ((r.rect.x + r.rect.width) * factor).round().max(0.0).trunc_sat::<u32>().min(layer.width);
                let y1 = ((r.rect.y + r.rect.height) * factor).round().max(0.0).trunc_sat::<u32>().min(layer.height);
                [x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)]
            });
            redraw_map = map.after_paint(&layer, rect, area);
        }
        if let Some(view) = self.city_view() {
            let data_view = !snapshot.data_views.active.is_empty();
            if let Some(written) = map.update(&mut layer, view, data_view, session.themes(), scale, redraw_map) {
                dirty = Some(union(dirty, written));
            }
        }
        // A new device starts without the layer: everything is uploaded again.
        if let Some(comp) = comp {
            if !comp.has_hud() && layer.width > 0 {
                dirty = Some([0, 0, layer.width, layer.height]);
            }
            if dirty.is_some() {
                comp.set_hud(Some(&HudFrame { width: layer.width, height: layer.height, rgba: &layer.pixels, dirty }));
            }
        }
        let mut cost = self.cost.get();
        cost.frames += 1;
        cost.update += started.elapsed();
        if painted {
            cost.paints += 1;
            cost.paint += paint_time;
        }
        self.cost.set(cost);
    }

    /// The scene's state.
    fn read(&self) -> UiStateSnapshot {
        let mut snapshot = match &self.scene {
            Scene::City(view) => {
                let mut snapshot = city::read(view);
                snapshot.minimap.available = self.map.borrow().available();
                faces::read(&mut snapshot);
                snapshot
            }
            Scene::Region(screen) => {
                let mut snapshot = UiStateSnapshot::default();
                region::read(screen, self.origin_of(screen), &mut snapshot);
                snapshot.modal = media::modal();
                snapshot
            }
        };
        layout::read(&mut snapshot);
        mod_settings::read(&mut snapshot);
        compat::read(&self.scene, &mut snapshot);
        snapshot
    }

    /// Where the region map's corner is in the HUD's coordinates.
    fn origin_of(&self, screen: &av_ui::win_region_screen::WinRegionScreen) -> (f32, f32) {
        let Some(view) = screen.region_view.borrow().clone() else { return (0.0, 0.0) };
        let (mut vx, mut vy) = (0, 0);
        view.window_to_screen_coordinates(&mut vx, &mut vy);
        let (mut hx, mut hy) = (0, 0);
        if let Some(me) = self.as_win_ref() {
            me.window_to_screen_coordinates(&mut hx, &mut hy);
        }
        ((vx - hx).to_f32_lossy(), (vy - hy).to_f32_lossy())
    }

    /// The city view, when the HUD stands over one.
    fn city_view(&self) -> Option<&Rc<View3DWin>> {
        match &self.scene {
            Scene::City(view) => Some(view),
            Scene::Region(_) => None,
        }
    }

    /// Centres the city view on the point of the minimap under the cursor (window coordinates). Only a click that
    /// lands on the minimap itself counts: a popup or a control standing over it keeps its own click.
    fn center_map(&self, x: i32, y: i32) {
        let (_, _, scale) = self.size.get();
        if self.city_view().is_none() || !self.on_minimap(x, y) {
            return;
        }
        if let Ok(map) = self.map.try_borrow() {
            map.centre_on(x, y, scale);
        }
    }

    /// Whether the point is inside `[data-av-view=minimap]` and no element with an action covers it.
    fn on_minimap(&self, x: i32, y: i32) -> bool {
        let Ok(mut session) = self.session.try_borrow_mut() else { return false };
        let (px, py) = (x.to_f32_lossy(), y.to_f32_lossy());
        let inside = |n: &avenue_ui::QueryNode| {
            let r = n.rect;
            px >= r.x && px < r.x + r.width && py >= r.y && py < r.y + r.height
        };
        session.query("[data-av-view=minimap]").iter().any(inside)
            && !session.query("[data-av-on-click]").iter().any(inside)
    }

    // ---- Input -----------------------------------------------------------------------------------------------------

    /// Whether the HUD has an element at the point; nothing changes, except that the hover is cleared once the
    /// pointer is seen outside the HUD.
    fn hit(&self, x: i32, y: i32) -> bool {
        if self.unanswered_entry_click(x, y).is_some() {
            return true;
        }
        let Ok(mut session) = self.session.try_borrow_mut() else { return false };
        let inside = session.hit_test(x.to_f32_lossy(), y.to_f32_lossy()) == Disposition::Consumed;
        if !inside && self.hovering.replace(false) {
            session.input(&UiInput::PointerLeave);
        }
        inside
    }

    /// The region screen, when a left press at the point would enter a city (the map's double click) while the
    /// save-compatibility question of this region is not settled: the HUD takes that press and asks first. A folder
    /// theme may not show the question, so it never holds the map.
    fn unanswered_entry_click(&self, x: i32, y: i32) -> Option<&Rc<av_ui::win_region_screen::WinRegionScreen>> {
        let Scene::Region(screen) = &self.scene else { return None };
        if !(self.is_builtin_theme && compat::unsettled() && region::press_would_enter(screen, x, y)) {
            return None;
        }
        // A press on one of the HUD's own elements is that element's.
        let mut session = self.session.try_borrow_mut().ok()?;
        (session.hit_test(x.to_f32_lossy(), y.to_f32_lossy()) != Disposition::Consumed).then_some(screen)
    }

    /// Routes an event to the HUD and runs what it asked for. True when the HUD took it.
    fn route(&self, input: &UiInput) -> bool {
        let Ok(mut session) = self.session.try_borrow_mut() else { return false };
        let (disposition, calls) = session.input(input);
        drop(session);
        let taken = disposition == Disposition::Consumed;
        self.hovering.set(taken);
        for call in calls {
            self.run(&call);
        }
        taken
    }

    /// Does in the game what the HUD asked for, through the commands and calls the classic panels use, and notes the
    /// call in the log ([`super::recent_calls`]).
    fn run(&self, call: &UiCall) {
        let wired = match &self.scene {
            Scene::City(view) => self.run_in_city(view, call),
            Scene::Region(screen) => {
                let wired = region::run(screen, call) || self.run_anywhere(call);
                if !wired {
                    crate::log_line!("avenue: html ui: {} is not wired over the region ({call:?})", call.name());
                }
                wired
            }
        };
        super::record_call(call.name(), self.scene.name(), wired);
    }

    /// The calls that do the same over a city and over the region.
    fn run_anywhere(&self, call: &UiCall) -> bool {
        match call {
            UiCall::UiSetTheme(id) if ThemeSet::is_builtin(id) => {
                if let Ok(mut session) = self.session.try_borrow_mut() {
                    session.reload(ThemeSet::builtin(id));
                }
                true
            }
            UiCall::SettingsSet { id, value } => media::settings_set(id, value),
            UiCall::ModSetSetting { .. } | UiCall::ModResetSettings(_) | UiCall::ModDisableSettings(_) => {
                mod_settings::run(call)
            }
            UiCall::CompatAct(action) => {
                if compat::act(*action) == compat::Then::EnterCity
                    && let Scene::Region(screen) = &self.scene
                {
                    region::enter_picked(screen);
                }
                true
            }
            UiCall::TutorialAnswer(index) => extras::tutorial_answer(usize::from(*index)),
            UiCall::ModAction { mod_id, action, payload } => extras::mod_action(mod_id, action, payload),
            UiCall::ModalAnswer(_) | UiCall::ModalCheck(_) if !modal_calls_allowed(Some(self.is_builtin_theme)) => {
                crate::log_line!(
                    "avenue: html ui: {} refused: a third-party theme cannot answer the game's questions",
                    call.name()
                );
                true
            }
            UiCall::ModalAnswer(index) => media::modal_answer(usize::from(*index)),
            UiCall::ModalCheck(on) => media::modal_check(*on),
            _ => false,
        }
    }

    /// Whether the game has the call wired.
    fn run_in_city(&self, view: &View3DWin, call: &UiCall) -> bool {
        let execute = |id: u32| {
            ctx().command_server().execute_command_id(id);
        };
        match call {
            UiCall::SimSetSpeed(0) => {
                if view.simulator.borrow().as_ref().is_some_and(|s| !s.is_paused()) {
                    execute(CMD_PAUSE_TOGGLE);
                }
            }
            UiCall::SimSetSpeed(speed) => execute(CMD_SPEED[usize::from(*speed).clamp(1, 3) - 1]),
            UiCall::CitySetMode(mode) => {
                // The game's own mode buttons toggle: only ask for a mode it is not in.
                let current = match view.o2c.current_panel.get() {
                    0 | 4 => Some(CityMode::God),
                    1 => Some(CityMode::Mayor),
                    2 => Some(CityMode::MySim),
                    _ => None,
                };
                if current != Some(*mode) {
                    execute(match mode {
                        CityMode::God => CMD_MODE_GOD,
                        CityMode::Mayor => CMD_MODE_MAYOR,
                        CityMode::MySim => CMD_MODE_MY_SIM,
                    });
                }
            }
            UiCall::CameraZoom(steps) => {
                for _ in 0..steps.unsigned_abs() {
                    if *steps > 0 {
                        view.zoom_in();
                    } else {
                        view.zoom_out();
                    }
                }
            }
            UiCall::CameraRotate(turns) => {
                for _ in 0..turns.unsigned_abs() {
                    if *turns > 0 {
                        view.rotate_right();
                    } else {
                        view.rotate_left();
                    }
                }
            }
            UiCall::ToolSelect { kind, .. } if kind == "query" => execute(CMD_QUERY),
            UiCall::ToolSelect { kind, .. } if kind == "bulldoze" => execute(CMD_BULLDOZE),
            // An open query card closes first, as the classic query dialog does; otherwise the tool is cancelled.
            UiCall::ToolCancel | UiCall::QueryClose if query::run(view, call) => {}
            UiCall::ToolCancel | UiCall::QueryClose => execute(CMD_CANCEL_TOOL),
            // Each area's calls live in its own module; the first that knows the call runs it.
            _ if self.run_anywhere(call)
                || build::run(view, call)
                || budget::run(view, call)
                || advisors::run(view, call)
                || media::run(view, call)
                || query::run(view, call)
                || views::run(view, call)
                || extras::run(view, call) => {}
            _ => {
                crate::log_line!("avenue: html ui: {} is not wired to the game yet ({call:?})", call.name());
                return false;
            }
        }
        true
    }
}

impl WinInterface for HudWin {
    av_win::win_interface_ids! { HudWin { dyn WinGenInterface } }
    fn as_gen_win(self: Rc<Self>) -> Option<Rc<dyn WinGenInterface>> {
        Some(self)
    }
    av_win::impl_win_plumbing!(r#gen.win);

    fn query_interface(&self, iid: u32) -> bool {
        wgen::base::query_interface(iid)
    }
    fn do_message(&self, m: &mut Message) -> bool {
        wgen::base::do_message(self, m)
    }
    fn init(&self) -> bool {
        wgen::base::init(self)
    }
    fn shutdown(&self) -> bool {
        wgen::base::shutdown(self)
    }
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        wgen::base::set_area(self, l, t, r, b);
    }
    fn is_point_in_window_screen_coordinates(&self, x: i32, y: i32) -> bool {
        wgen::base::is_point_in_window_screen_coordinates(self, x, y)
    }
    fn set_caption(&self, caption: &str) {
        wgen::base::set_caption(self, caption);
    }
    fn set_cursor(&self, cursor: Option<Rc<Cursor>>, update: bool) -> bool {
        wgen::base::set_cursor(self, cursor, update)
    }
    /// Nothing goes to the game's screen: the HUD's picture is the compositor's own layer.
    fn on_paint(&self) -> bool {
        true
    }
    /// The window only exists where the HUD has an element: everywhere else the point belongs to the city view.
    fn is_point_in_window_window_coordinates(&self, x: i32, y: i32) -> bool {
        self.hit(x, y)
    }
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        wgen::base::on_key_down(self, key, flags)
    }
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        wgen::base::on_key_up(self, key, flags)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        if let Some(screen) = self.unanswered_entry_click(x, y) {
            region::enter_unless_held(screen, self.is_builtin_theme);
            return true;
        }
        let (fx, fy) = (x.to_f32_lossy(), y.to_f32_lossy());
        let taken = self.route(&UiInput::PointerDown { x: fx, y: fy, button: PointerButton::Primary });
        if taken {
            self.center_map(x, y);
        }
        taken
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        self.route(&UiInput::PointerUp { x: x.to_f32_lossy(), y: y.to_f32_lossy(), button: PointerButton::Primary })
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, _flags: u32) -> bool {
        self.route(&UiInput::PointerDown { x: x.to_f32_lossy(), y: y.to_f32_lossy(), button: PointerButton::Secondary })
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, _flags: u32) -> bool {
        self.route(&UiInput::PointerUp { x: x.to_f32_lossy(), y: y.to_f32_lossy(), button: PointerButton::Secondary })
    }
    fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        self.route(&UiInput::PointerMove { x: x.to_f32_lossy(), y: y.to_f32_lossy() })
    }
    fn on_mouse_wheel(&self, x: i32, y: i32, _flags: u32, delta: i32) -> bool {
        self.route(&UiInput::Wheel { x: x.to_f32_lossy(), y: y.to_f32_lossy(), dx: 0.0, dy: delta.to_f32_lossy() })
    }
    fn on_command(&self, code: u32, p: u64) -> bool {
        wgen::base::on_command(self, code, p)
    }
}

impl WinGenInterface for HudWin {
    fn win_gen(&self) -> &WinGen {
        &self.r#gen
    }
    fn as_win_gen_dyn(&self) -> &dyn WinGenInterface {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Avenue-only. The badge's line is the average of a quarter second of frames and holds still in between.
    #[test]
    fn the_fps_line_changes_once_per_window() {
        let mut meter = FpsMeter::default();
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        assert_eq!(meter.frame(at(0)), "");
        for frame in 1..25 {
            assert_eq!(meter.frame(at(frame * 10)), "", "frame {frame}");
        }
        assert_eq!(meter.frame(at(250)), "100 FPS · 10.0 ms");
        assert_eq!(meter.frame(at(290)), "100 FPS · 10.0 ms", "a slow frame waits for its window");
        assert_eq!(meter.frame(at(500)), "8 FPS · 125.0 ms");
    }

    /// A folder theme can neither answer nor tick the game's questions; the built-in theme can.
    #[test]
    fn folder_themes_cannot_answer_or_check_modals() {
        assert!(!modal_calls_allowed(Some(false)));
        assert!(modal_calls_allowed(Some(true)));
        assert!(modal_calls_allowed(None));
    }
}
