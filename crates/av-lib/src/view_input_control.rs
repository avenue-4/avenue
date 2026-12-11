//! The 3D view's tools embed [`ViewInputControl`] and implement `ViewInputControlInterface`, delegating the slots they do not override.
//! The base's calls back into the derived class (Shutdown and the deletion on final release) arrive as a closure in [`ViewInputControl::release_with`].
//! The terrain, effects-manager and 3D-view handles come from `av_iface::sl`.
//! The window manager is `av_win::WindowManager` from `av_win::services::wm()`; the window-manager field holds its `Rc`, taken by Init.
//! The av_win cursor manager keeps `av_win::rz::Cursor` (only the ID), and the av_win window takes that type in `SetCursor`. The cursor this class keeps is a [`WmCursor`]: the av_win cursor together with the state of a cursor of the manager, one per cursor of the manager. The pointer's identity, which `SetCursor` compares, is kept.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::*;

/// Returns the terrain handle, dereferenced without a null check.
fn sp_terrain() -> Rc<dyn TerrainInterface> {
    ctx().terrain()
}
/// Returns the effects manager, dereferenced without a null check.
fn effects_manager() -> Rc<dyn EffectsManagerInterface> {
    ctx().effects_manager()
}
fn view3d() -> Option<Rc<dyn View3DWinInterface>> {
    ctx().try_view3d()
}

/// Reproduces the NaN that an x86 SSE operation gives for invalid operations (0/0, inf*0, inf-inf), as used by `set_position`.
/// x86 yields the default NaN with the sign bit set (0xFFF8000000000000, or 0xFFC00000 for f32), where arm64 yields the positive one.
/// With a NaN input, x86 returns the first NaN operand (the destination), quieted. For example, a `CellWidth` of 0 gives 0xffc00000 in x and z.
fn sse_fix(a: f64, b: f64, r: f64) -> f64 {
    if !r.is_nan() {
        r
    } else if a.is_nan() {
        f64::from_bits(a.to_bits() | 0x0008_0000_0000_0000)
    } else if b.is_nan() {
        f64::from_bits(b.to_bits() | 0x0008_0000_0000_0000)
    } else {
        f64::from_bits(0xFFF8_0000_0000_0000)
    }
}
fn sse_div(a: f64, b: f64) -> f64 {
    sse_fix(a, b, a / b)
}
fn sse_mul(a: f64, b: f64) -> f64 {
    sse_fix(a, b, a * b)
}
fn sse_add(a: f64, b: f64) -> f64 {
    sse_fix(a, b, a + b)
}
fn sse_mulss(a: f32, b: f32) -> f32 {
    let r = a * b;
    if !r.is_nan() {
        r
    } else if a.is_nan() {
        f32::from_bits(a.to_bits() | 0x0040_0000)
    } else if b.is_nan() {
        f32::from_bits(b.to_bits() | 0x0040_0000)
    } else {
        f32::from_bits(0xFFC0_0000)
    }
}

// ---------------------------------------------------------------------------------------------
// LocalGridHelper
// ---------------------------------------------------------------------------------------------

/// Holds only the visual effect "`local_grid`".
#[derive(Default)]
pub struct LocalGridHelper {
    /// The visual effect, held with a reference: Shutdown and the destructor release it.
    pub effect: RefCell<Option<Rc<dyn VisualEffectInterface>>>,
}

impl LocalGridHelper {
    /// Starts with no effect.
    pub fn new() -> Self {
        Self { effect: RefCell::new(None) }
    }

    /// Releases the effect, if any: in this port, dropping the `Rc` in `effect`.
    pub fn drop_d1(&mut self) {
        self.effect.get_mut().take();
    }

    /// If `effect` is empty, asks the effects manager to create the `local_grid` visual effect and stores it in `effect`. The return value is ignored.
    pub fn init(&self) {
        if self.effect.borrow().is_some() {
            return;
        }
        let em = effects_manager();
        let mut out = self.effect.borrow().clone();
        em.create_visual_effect_by_name("local_grid", &mut out);
        *self.effect.borrow_mut() = out;
    }

    /// If the effect is started, stops it; then clears `effect` and releases it. Nothing uses the return value of the release.
    pub fn shutdown(&self) {
        let Some(e) = self.effect.borrow().clone() else { return };
        if e.is_started() {
            e.stop(VisualEffectTransitionType(0));
        }
        let old = self.effect.borrow_mut().take();
        drop(old);
    }

    /// Builds an identity transform and places its translation at the corner of the terrain cell under the point, plus 1/16 of a cell: `x' = cw*0.0625 + floor(x/cw)*cw`, computed in double.
    /// `CellWidth()` is read from the terrain for each use (five calls, in this order). y passes through unchanged, as 32 bits.
    /// The transform's scale is `CellWidth()*16` as f32. Its flag byte is 1 if that value is exactly 1.0, otherwise 3, and its first byte is 2.
    /// Finally sets the transform as the effect's source transform. Uses the constants 0.0625, 16.0 and a z of 0.0.
    pub fn set_position(&self, p: &Vector3) {
        let Some(e) = self.effect.borrow().clone() else { return };
        let mut t = Transform::default();
        t.rot.rows[0].x = 1.0;
        t.rot.rows[1].y = 1.0;
        t.rot.rows[2].z = 1.0;
        t.trans_scale = [0.0, 0.0, 0.0, 1.0];
        t.generation = 0;
        t.flags = 0;
        let terrain = sp_terrain();

        let x = f64::from(p.x);
        let cw = f64::from(terrain.cell_width());
        let x = sse_add(sse_mul(sse_div(x, cw).floor(), cw), 0.0);
        let cw = f64::from(terrain.cell_width());
        let x = sse_add(sse_mul(cw, 0.0625), x).to_f32_lossy();

        let y = p.y;

        let z = f64::from(p.z);
        let cw = f64::from(terrain.cell_width());
        let z = sse_add(sse_mul(sse_div(z, cw).floor(), cw), 0.0);
        let cw = f64::from(terrain.cell_width());
        let z = sse_add(sse_mul(cw, 0.0625), z).to_f32_lossy();

        let s = sse_mulss(terrain.cell_width(), 16.0f32);
        t.trans_scale[3] = s;
        t.trans_scale[0] = x;
        t.trans_scale[1] = y;
        t.trans_scale[2] = z;
        t.flags = if s == 1.0 { 1 } else { 3 };
        t.generation = 2;
        e.set_source_transform(&t);
    }

    /// With no effect, nothing happens.
    /// Showing starts the effect (`Start(0)`) if it is not already started; hiding stops it (`Stop(0)`) if it is started. Returns nothing.
    pub fn show_effect(&self, show: bool) {
        let Some(e) = self.effect.borrow().clone() else { return };
        let started = e.is_started();
        if show {
            if !started {
                e.start(VisualEffectTransitionType(0));
            }
        } else if started {
            e.stop(VisualEffectTransitionType(0));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// ViewInputControl
// ---------------------------------------------------------------------------------------------

pub use av_iface::IID_VIEW_INPUT_CONTROL;
use framework::cast::*;

/// ViewInputControl (sizeof 0x38). Offsets em comentário (tools/sc4skel.py).
#[derive(Default)]
pub struct ViewInputControl {
    /// Whether the helper is initialized (set by Init and Shutdown).
    pub initialized: Cell<bool>,
    /// Reference count.
    pub ref_count: Cell<u32>,
    /// The ID, with get and set accessors.
    pub id: Cell<u32>,
    /// The ID of the cursor that Init requests from the cursor manager.
    pub cursor_id: Cell<u32>,
    /// The cursor, held with an added reference.
    pub cursor: RefCell<Option<Rc<dyn CursorInterface>>>,
    /// The window. The original does not add a reference; setting the window only stores the
    /// pointer.
    pub window: RefCell<Option<Rc<dyn WinInterface>>>,
    /// The 3D view window, held with a reference added in Init.
    pub view3d: RefCell<Option<Rc<dyn View3DWinInterface>>>,
    /// The window manager, held with a reference added in Init.
    /// See the module documentation for the window manager type.
    pub wm: RefCell<Option<Rc<av_win::WindowManager>>>,
    /// The object's own `Rc` once [`ViewInputControl::into_rc`] made it (a standalone control):
    /// what the interface lookup hands out.
    pub me: crate::occupant_filter::ComSelf<Self>,
}

// Pontos de contato com o av_win (doc do módulo).

/// Returns the window manager service from `av_win::services::wm`. The original game's
/// initialization takes a reference to it without checking for null.
fn window_manager() -> Rc<av_win::WindowManager> {
    av_win::services::wm().expect("RZ::WM() nulo: cSC4ViewInputControl::Init dá AddRef sem testar")
}

/// Looks up the cursor with this ID in the window manager's cursor manager. There is no null check, and the lookup does not add a reference.
fn wm_cursor_by_id(id: u32) -> Option<Rc<dyn CursorInterface>> {
    let cm =
        window_manager().get_cursor_manager().expect("RZ::WM()->GetCursorManager() null (the original does not test)");
    cm.get_cursor(id).map(|c| WmCursor::of(&c) as Rc<dyn CursorInterface>)
}

/// `window->SetCursor(cursor, true)`. The av_win window receives the
/// `av_win::rz::Cursor` of the [`WmCursor`].
fn win_set_cursor(win: &dyn WinInterface, cursor: &Rc<dyn CursorInterface>) {
    let gz = WmCursor::from_interface(&**cursor)
        .expect("cIGZWin::SetCursor: the cursor did not come from the cursor manager of RZ::WM()");
    win.set_cursor(Some(gz), true);
}

/// Captures the mouse to `window` through the window manager (`gz_set_capture`).
fn wm_set_capture(wm: &av_win::WindowManager, win: &Rc<dyn WinInterface>) -> bool {
    wm.set_capture(Some(win))
}

/// Releases the capture held on `window` through the window manager (`gz_release_capture`).
fn wm_release_capture(wm: &av_win::WindowManager, win: &Rc<dyn WinInterface>) -> bool {
    wm.release_capture(Some(win))
}

/// Returns the window that currently holds capture, via `gz_get_capture`.
fn wm_get_capture(wm: &av_win::WindowManager) -> Option<Rc<dyn WinInterface>> {
    wm.get_capture()
}

thread_local! {
    /// One [`WmCursor`] per cursor of the cursor manager (key: the address of the `av_win::rz::Cursor`).
    static WM_CURSORS: RefCell<Vec<std::rc::Weak<WmCursor>>> = const { RefCell::new(Vec::new()) };
}

/// The cursor interface of a cursor from the window manager's cursor manager.
///
/// Unlike the original game, the port's cursor manager (av_win) keeps
/// `av_win::rz::Cursor`, which has only the ID, and the av_win window takes that type; the
/// cursor interface is implemented by the av_lib's [`crate::sl_cursor::Cursor`]. This object
/// joins the two: the cursor interface methods go to the `Cursor` of `base`, and the window's
/// `SetCursor` takes `gz`. There is one per manager cursor while someone holds it, so the same
/// ID gives the same pointer, as in the original.
pub struct WmCursor {
    /// O cursor do cursor manager do av_win.
    pub gz: Rc<av_win::rz::Cursor>,
    /// The cursor state (count, hot spot, buffer, handle) is taken from the cursor the manager holds under this ID, otherwise a fresh cursor state is used.
    base: Rc<dyn CursorInterface>,
}

impl WmCursor {
    /// The [`WmCursor`] of `gz`: the existing one, or a new one.
    pub fn of(gz: &Rc<av_win::rz::Cursor>) -> Rc<WmCursor> {
        WM_CURSORS.with(|l| {
            let mut l = l.borrow_mut();
            l.retain(|w| w.strong_count() > 0);
            if let Some(c) = l.iter().filter_map(std::rc::Weak::upgrade).find(|c| Rc::ptr_eq(&c.gz, gz)) {
                return c;
            }
            let base = gz.object.as_ref().and_then(framework::object::role::<dyn CursorInterface, _>);
            let base = base.unwrap_or_else(|| {
                crate::sl_cursor::Cursor::new_with(&EngineString::new(), |_, _| {}) as Rc<dyn CursorInterface>
            });
            let c = Rc::new(WmCursor { gz: gz.clone(), base });
            // The system cursor handle that the manager's Init gives its stock cursors lives on the av_win cursor; the cursor state takes it.
            if gz.handle.get() != 0 {
                c.base.set_cursor_handle(gz.handle.get() as usize as *mut std::ffi::c_void);
            }
            l.push(Rc::downgrade(&c));
            c
        })
    }

    /// The `av_win::rz::Cursor` of an `CursorInterface` that is a [`WmCursor`].
    pub fn from_interface(c: &dyn CursorInterface) -> Option<Rc<av_win::rz::Cursor>> {
        // The WmCursor whose address is `c` (one per cursor of the manager, kept in WM_CURSORS).
        let addr = std::ptr::from_ref::<dyn CursorInterface>(c).cast::<()>();
        WM_CURSORS.with(|l| {
            l.borrow()
                .iter()
                .filter_map(std::rc::Weak::upgrade)
                .find(|w| Rc::as_ptr(w).cast::<()>() == addr)
                .map(|w| w.gz.clone())
        })
    }
}

/// The platform for the game's cursors: showing and hiding delegate to the Mac cursor calls ([`crate::mac_cursor`]). `SetCursor` ends by calling the cursor's own SetCursor(true), through its [`WmCursor`].
pub struct MacCursorPlatform;

impl av_win::rz::CursorPlatform for MacCursorPlatform {
    fn show_cursor(&self) {
        crate::mac_cursor::show_cursor();
    }
    fn hide_cursor(&self) {
        crate::mac_cursor::hide_cursor();
    }
    fn set_cursor(&self, cursor: &Rc<av_win::rz::Cursor>, on: bool) {
        WmCursor::of(cursor).set_cursor(on);
    }
}

/// Installs [`MacCursorPlatform`] under av_win's cursor manager (boot).
pub fn install_cursor_platform() {
    av_win::rz::set_cursor_platform(Some(Rc::new(MacCursorPlatform)));
}

impl Object for WmCursor {
    // The interface lookup accepts `CursorInterface` and `Object`.
    framework::interfaces! { WmCursor {
        dyn CursorInterface,
        dyn Object,
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => framework::refcount::add_ref(&*self.base),
            framework::refcount::Op::Release => framework::refcount::release(&*self.base),
            framework::refcount::Op::Get => framework::refcount::get(&*self.base),
        }
    }
}

impl CursorInterface for WmCursor {
    framework::delegate! { to self.base;
        fn init(&self) -> bool;
        fn shutdown(&self) -> bool;
        fn set_cursor(&self, enabled: bool);
        fn show_cursor(&self, visible: bool) -> u64;
        fn get_cursor_hot_spot(&self, out_x: &mut i32, out_y: &mut i32) -> u32;
        fn set_cursor_hot_spot(&self, x: i32, y: i32);
        fn load_cursor_a(&self, path: &EngineString) -> u32;
        fn set_cursor_handle(&self, handle: *mut std::ffi::c_void);
        fn set_cursor_buffer(&self, buffer: Option<&Rc<dyn BufferInterface>>);
        fn system_has_cursor_support(&self) -> bool;
        fn get_cursor_buffer(&self) -> Option<Rc<dyn BufferInterface>>;
        fn is_loaded(&self) -> bool;
    }
}

fn same<A: ?Sized, B: ?Sized>(a: *const A, b: *const B) -> bool {
    a.cast::<u8>() == b.cast::<u8>()
}

impl ViewInputControl {
    /// Initialises the initialized flag and the count to 0, and the cursor, window and 3D view to empty. Other fields start as default (0/None).
    pub fn new() -> Self {
        Self::default()
    }

    /// The control as a COM object: in its `Rc`, which interface lookup hands out.
    pub fn into_rc(self) -> Rc<Self> {
        let rc = Rc::new(self);
        rc.me.set(&rc);
        rc
    }

    /// Does not release anything itself: the references are released in Shutdown. In this port, dropping the fields releases whatever remains.
    pub fn drop_d2(&mut self) {}

    /// Increments the reference count and returns it.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// Decrements the count if it is at least 2 and returns the new count. Otherwise runs the final-release closure and returns 0. `final_release` is the concrete type's final release.
    pub fn release_with(&self, final_release: impl FnOnce()) -> u32 {
        let n = self.ref_count.get();
        if n >= 2 {
            self.ref_count.set(n - 1);
            return n - 1;
        }
        final_release();
        0
    }

    /// Final release: runs the derived class's shutdown and the deletion. In this port the memory belongs to the owner's `Rc`, so only the shutdown runs, passed in as `shutdown`.
    pub fn final_release_with(&self, shutdown: impl FnOnce() -> bool) {
        shutdown();
    }

    /// Accepts the `ViewInputControlInterface` and `Object` IIDs, returning this with a reference added. Any other IID is refused without touching the output.
    pub fn accepts_iid(&self, iid: u32) -> bool {
        if iid != IID_VIEW_INPUT_CONTROL && iid != framework::object::IID_OBJECT {
            return false;
        }
        self.add_ref();
        true
    }

    /// If already initialized, returns true.
    /// Without a cursor and with a non-zero cursor ID, gets the cursor by ID from the window manager's cursor manager, adds a reference and, if there is a window, applies it with `SetCursor(cursor, true)`.
    /// If a cursor is already set, applies it straight to the window.
    /// Then stores the 3D view and the window manager (each with a reference added) and marks the control as initialized.
    pub fn init(&self) -> bool {
        if self.initialized.get() {
            return true;
        }
        let have_cursor = self.cursor.borrow().is_some();
        let set_on_window = if have_cursor {
            true
        } else if self.cursor_id.get() != 0 {
            let c = wm_cursor_by_id(self.cursor_id.get());
            let got = c.is_some();
            *self.cursor.borrow_mut() = c;
            got
        } else {
            false
        };
        if set_on_window {
            let w = self.window.borrow().clone();
            let c = self.cursor.borrow().clone();
            if let (Some(w), Some(c)) = (w, c) {
                win_set_cursor(&*w, &c);
            }
        }
        *self.view3d.borrow_mut() = view3d();
        *self.wm.borrow_mut() = Some(window_manager());
        self.initialized.set(true);
        true
    }

    /// If not initialized, returns true. Otherwise releases the window manager, 3D view and cursor, in that order, clearing each, and marks the control as uninitialized.
    pub fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        let old = self.wm.borrow_mut().take();
        drop(old);
        let old = self.view3d.borrow_mut().take();
        drop(old);
        let old = self.cursor.borrow_mut().take();
        drop(old);
        self.initialized.set(false);
        true
    }

    /// Returns the cursor without adding a reference.
    pub fn get_cursor(&self) -> Option<Rc<dyn CursorInterface>> {
        self.cursor.borrow().clone()
    }

    /// Setting the same cursor does nothing. Otherwise takes a reference to the new one, releases the old one and stores it.
    /// If the new cursor is non-null, the control is initialized and there is a window, applies it to the window with `SetCursor(cursor, true)`.
    pub fn set_cursor(&self, c: Option<&Rc<dyn CursorInterface>>) {
        let cur = self.cursor.borrow().as_ref().map(Rc::as_ptr);
        if cur.map(<*const dyn av_iface::CursorInterface>::cast::<u8>) == c.map(|c| Rc::as_ptr(c).cast::<u8>()) {
            return;
        }
        let old = std::mem::replace(&mut *self.cursor.borrow_mut(), c.cloned());
        drop(old);
        let Some(c) = c else { return };
        if !self.initialized.get() {
            return;
        }
        let w = self.window.borrow().clone();
        if let Some(w) = w {
            win_set_cursor(&*w, c);
        }
    }

    /// Stores the window without adding a reference. In this port the stored `Rc` is a clone, and the caller clears it with `set_window(None)`.
    pub fn set_window(&self, w: Option<&Rc<dyn WinInterface>>) {
        *self.window.borrow_mut() = w.cloned();
    }

    /// If there is a 3D view, removes this control as its current input control, with the flag false.
    pub fn end_input(&self) {
        let v = self.view3d.borrow().clone();
        if let Some(v) = v {
            v.remove_current_view_input_control(false);
        }
    }

    /// Without a window, returns false. Otherwise asks the window manager to capture the window and returns its result.
    pub fn set_capture(&self) -> bool {
        let Some(w) = self.window.borrow().clone() else { return false };
        let wm = self.wm.borrow().clone().expect("+0x30 cIGZWinMgr");
        wm_set_capture(&wm, &w)
    }

    /// Without a window, returns false. Otherwise asks the window manager to release capture from the window and returns its result.
    pub fn release_capture(&self) -> bool {
        let Some(w) = self.window.borrow().clone() else { return false };
        let wm = self.wm.borrow().clone().expect("+0x30 cIGZWinMgr");
        wm_release_capture(&wm, &w)
    }

    /// Without a window, returns false. Otherwise returns true if the window manager's current capture is this window.
    pub fn am_capturing(&self) -> bool {
        let Some(w) = self.window.borrow().clone() else { return false };
        let wm = self.wm.borrow().clone().expect("+0x30 cIGZWinMgr");
        wm_get_capture(&wm).is_some_and(|c| same(Rc::as_ptr(&c), Rc::as_ptr(&w)))
    }

    /// True when the 3D view's current input control is this object. There is no null check on the 3D view.
    /// `this` is the address of the object implementing `ViewInputControlInterface`, the derived class that embeds this base.
    pub fn is_on_top(&self, this: *const u8) -> bool {
        let v = self.view3d.borrow().clone().expect("+0x28 SL::spView3D");
        v.get_current_view_input_control().is_some_and(|c| same(Rc::as_ptr(&c), this))
    }

    /// Returns true for every key.
    pub fn is_key_to_be_passed(&self, _vkey: u32, _modifiers: u32) -> bool {
        true
    }

    /// With a non-zero value and a sound system present, posts event 1 with arguments (1, a, 0, 0, 0).
    pub fn play_result_sound(&self, a: i32) {
        if a == 0 {
            return;
        }
        let Some(ss) = ctx().try_ss() else { return };
        // Posts event 1 with the value as its argument and zeros elsewhere.
        ss.post_event_data(1, a.cast_unsigned(), 0, 0, 0);
    }
}

impl Object for ViewInputControl {
    // The interface lookup accepts the `ViewInputControlInterface` and `Object` IIDs, returning this with a reference added.
    framework::interfaces! { ViewInputControl {
        dyn ViewInputControlInterface,
        dyn Object,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Adds a reference.
            framework::refcount::Op::AddRef => ViewInputControl::add_ref(self),
            // Releases a reference. The last one runs the final release, which shuts the control down.
            framework::refcount::Op::Release => {
                self.release_with(|| self.final_release_with(|| ViewInputControl::shutdown(self)))
            }
            framework::refcount::Op::Get => self.ref_count.get(),
        }
    }
}

impl ViewInputControlInterface for ViewInputControl {
    /// Initialises the control; see [`ViewInputControl::init`].
    fn init(&self) -> bool {
        ViewInputControl::init(self)
    }
    /// Shuts the control down; see [`ViewInputControl::shutdown`].
    fn shutdown(&self) -> bool {
        ViewInputControl::shutdown(self)
    }
    /// Returns the stored view ID.
    fn get_id(&self) -> u32 {
        self.id.get()
    }
    /// Stores the view ID.
    fn set_id(&self, view_id: u32) {
        self.id.set(view_id);
    }
    fn get_cursor(&self) -> Option<Rc<dyn CursorInterface>> {
        ViewInputControl::get_cursor(self)
    }
    fn set_cursor(&self, cursor: Option<&Rc<dyn CursorInterface>>) {
        ViewInputControl::set_cursor(self, cursor);
    }
    /// Looks up the cursor with this ID in the window manager's cursor manager. If no cursor is found, does nothing. Otherwise records the ID and sets the cursor to the found object.
    /// `get_cursor` does not add a reference; `set_cursor` does.
    fn set_cursor_by_id(&self, cursor_id: u32) {
        let Some(c) = wm_cursor_by_id(cursor_id) else { return };
        self.cursor_id.set(cursor_id);
        ViewInputControlInterface::set_cursor(self, Some(&c));
    }
    fn set_window(&self, win: Option<&Rc<dyn WinInterface>>) {
        ViewInputControl::set_window(self, win);
    }
    /// Always returns false: this view does not scroll itself.
    fn is_self_scrolling_view(&self) -> bool {
        false
    }
    /// Always returns true: this view should be stacked.
    fn should_stack(&self) -> bool {
        true
    }
    /// Always returns false; the character is not handled here.
    fn on_character(&self, _a0: i8) -> bool {
        false
    }
    /// Always returns false; the key press is not handled here.
    fn on_key_down(&self, _a0: u32, _a1: u32) -> bool {
        false
    }
    /// Always returns false; the key release is not handled here.
    fn on_key_up(&self, _a0: u32, _a1: u32) -> bool {
        false
    }
    /// Always returns false; the left mouse press is not handled here.
    fn on_mouse_down_l(&self, _a0: i32, _a1: i32, _a2: u32) -> bool {
        false
    }
    /// Always returns false; the right mouse press is not handled here.
    fn on_mouse_down_r(&self, _a0: i32, _a1: i32, _a2: u32) -> bool {
        false
    }
    /// Always returns false; the left mouse release is not handled here.
    fn on_mouse_up_l(&self, _a0: i32, _a1: i32, _a2: u32) -> bool {
        false
    }
    /// Always returns false; the right mouse release is not handled here.
    fn on_mouse_up_r(&self, _a0: i32, _a1: i32, _a2: u32) -> bool {
        false
    }
    /// Always returns false; the mouse move is not handled here.
    fn on_mouse_move(&self, _a0: i32, _a1: i32, _a2: u32) -> bool {
        false
    }
    /// Always returns false; the mouse wheel event is not handled here.
    fn on_mouse_wheel(&self, _a0: i32, _a1: i32, _a2: u32, _a3: i32) -> bool {
        false
    }
    /// Always returns false.
    fn on_mouse_exit(&self) -> bool {
        false
    }
    /// Does nothing.
    fn activate(&self) {}
    /// Does nothing.
    fn deactivate(&self) {}
    fn am_capturing(&self) -> bool {
        ViewInputControl::am_capturing(self)
    }
}

#[cfg(test)]
mod tests_wm_glue;
