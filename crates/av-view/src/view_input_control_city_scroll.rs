//! Scroll-control state: the base input control, the anchor point, the horizontal and vertical scroll speeds, two flags, the scroll window, and two tunable values.
//! Interface slots are inherent methods, as with the other view input controls. Button state comes from a `KeyStateSource` installed by the platform layer through [`set_key_state_source`]; without one, every button reads as up.

use av_api::prelude::RoleLookup;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_lib::view_input_control::ViewInputControl;
use av_iface::*;
use framework::cast::*;

/// The control ID (`CITY_SCROLL_ID`) and cursor ID (`CITY_SCROLL_CURSOR_ID`) that Init writes
/// (`movabsq $0xc2a676ac48e2a1f8`).
pub const CITY_SCROLL_ID: u32 = 0x48e2_a1f8;
pub const CITY_SCROLL_CURSOR_ID: u32 = 0xc2a6_76ac;
/// The child of the view's window that EndInput/Shutdown delete (1223247284).
pub const SCROLL_CHILD_WINDOW_ID: u32 = 0x48e9_45b4;
/// The tuning exemplar `ReadTunableValues` asks `SL::spRM` for (type, group, instance:
/// 0x690f693f6534284a, 0xe90f6c84) and the IID of the `GetResource` (0xa52160f5).
pub const TUNING_KEY: (u32, u32, u32) = (0x6534_284a, 0x690f_693f, 0xe90f_6c84);
pub const TUNING_IID: u32 = 0xa521_60f5;
/// The properties of `dead_zone` and `full_speed`.
pub const PROP_DEAD_ZONE: u32 = 0xe90f_5de4;
pub const PROP_FULL_SPEED: u32 = 0xa90f_5dec;
/// The cursors `OnMouseMove` picks: none (inside the dead zone or between the bands) and the
/// eight directions, by the half offsets against `dead_zone` (y grows down).
pub const CURSOR_NONE: u32 = 0xc2a6_76ac;
pub const CURSOR_W: u32 = 0x62a6_7694;
pub const CURSOR_E: u32 = 0xc2a6_76a4;
pub const CURSOR_N: u32 = 0x62a6_7606;
pub const CURSOR_NW: u32 = 0x02a6_7691;
pub const CURSOR_NE: u32 = 0x82a6_76a8;
pub const CURSOR_S: u32 = 0x62a6_769b;
pub const CURSOR_SW: u32 = 0xa2a6_7698;
pub const CURSOR_SE: u32 = 0x22a6_76a0;
/// Angles used for vertical moves, pi/2 and 3pi/2, chosen when `dy < -1`.
pub const VERTICAL_ANGLES: [f32; 2] = [f32::from_bits(0x3fc9_0fdb), f32::from_bits(0x4096_cbe4)];
/// Pi as an f32 constant.
const PI_F: f32 = f32::from_bits(0x4049_0fdb);

thread_local! {
    static KEY_STATE: RefCell<Option<Rc<dyn av_win::rz::KeyStateSource>>> = const { RefCell::new(None) };
}

/// Installs the platform's key state source, which [`get_async_key_state`] reads.
pub fn set_key_state_source(src: Option<Rc<dyn av_win::rz::KeyStateSource>>) {
    KEY_STATE.with(|k| *k.borrow_mut() = src);
}

/// Reads a key's state from the installed source; returns 0 (button up) when none is installed.
fn get_async_key_state(vk: u32) -> u16 {
    KEY_STATE.with(|k| k.borrow().as_ref().map_or(0, |s| s.get_async_key_state(vk)))
}

/// ViewInputControlCityScroll.
pub struct ViewInputControlCityScroll {
    pub base: ViewInputControl,
    /// The anchor point (`SetMouseScroll`).
    pub anchor_x: Cell<i32>,
    pub anchor_y: Cell<i32>,
    /// The per-axis speeds `OnMouseMove` writes.
    pub speed_x: Cell<f32>,
    pub speed_y: Cell<f32>,
    /// The scroll has left the dead zone at least once.
    pub started: Cell<bool>,
    /// `AmCapturing()` at Init (then Shutdown leaves the capture alone).
    pub was_capturing: Cell<bool>,
    /// The arrow buffer `SetMouseScroll` keeps (Release in Shutdown).
    pub window: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// The dead zone (12 from the ctor, then `PROP_DEAD_ZONE`).
    pub dead_zone: Cell<u32>,
    /// The full speed (80 from the ctor, then `PROP_FULL_SPEED`).
    pub full_speed: Cell<u32>,
}

impl Default for ViewInputControlCityScroll {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewInputControlCityScroll {
    /// Starts with the anchor, speeds and flags zeroed, no scroll window, and tunables 12 and 80.
    pub fn new() -> Self {
        ViewInputControlCityScroll {
            base: ViewInputControl::new(),
            anchor_x: Cell::new(0),
            anchor_y: Cell::new(0),
            speed_x: Cell::new(0.0),
            speed_y: Cell::new(0.0),
            started: Cell::new(false),
            was_capturing: Cell::new(false),
            window: RefCell::new(None),
            dead_zone: Cell::new(12),
            full_speed: Cell::new(80),
        }
    }

    /// Returns true if already initialized.
    /// Otherwise sets the ID pair, clears the flag at `started`, reads the tunables, runs the base init,
    /// records whether the view was already capturing input, and starts capture if it was not. Returns true.
    pub fn init(&self) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        self.base.id.set(CITY_SCROLL_ID);
        self.base.cursor_id.set(CITY_SCROLL_CURSOR_ID);
        self.started.set(false);
        self.read_tunable_values();
        self.base.init();
        let capturing = self.base.am_capturing();
        self.was_capturing.set(capturing);
        if !capturing {
            self.base.set_capture();
        }
        true
    }

    /// Looks up the tuning resource; if it is missing, returns false.
    /// Otherwise applies the values from its property holder via [`Self::apply_tunables`], releases the holder, and returns 0.
    pub fn read_tunable_values(&self) -> u64 {
        let Some(holder) = Self::tuning_holder() else { return 0 };
        self.apply_tunables(&*holder);
        0
    }

    /// Fetches the tuning resource's property holder. There are no null checks, so a missing resource or exemplar is not handled and will crash.
    fn tuning_holder() -> Option<Rc<dyn PropertyHolderInterface>> {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM null (the original crashes)");
        let key = PersistResourceKey { type_id: TUNING_KEY.0, group_id: TUNING_KEY.1, instance_id: TUNING_KEY.2 };
        let res = rm.get_resource(&key, TUNING_IID)?;
        let ex = res.role::<dyn ResExemplarInterface>()?;
        Some(ex.as_isc_property_holder().expect("AsISCPropertyHolder null (the original crashes)"))
    }

    /// Reads two unsigned integer properties by ID from the holder into the two tunable fields, each via property lookup and then its 32-bit value.
    pub fn apply_tunables(&self, h: &dyn PropertyHolderInterface) {
        fn prop_u32(h: &dyn PropertyHolderInterface, id: u32, cell: &Cell<u32>) {
            if let Some(p) = h.get_property(id) {
                let mut v = cell.get();
                p.get_property_value().get_val_uint32(&mut v);
                cell.set(v);
            }
        }
        prop_u32(h, PROP_DEAD_ZONE, &self.dead_zone);
        prop_u32(h, PROP_FULL_SPEED, &self.full_speed);
    }

    /// Records the anchor point. If a scroll window already exists, nothing more is done.
    /// Otherwise loads the scroll cursor image from a fixed resource ID into a buffer. If the load succeeds, the buffer is kept as the window with an added reference, magenta (255, 0, 255) is set as the transparent colour, and a bitmap window is created from it and centred on the anchor using integer halves.
    /// The window's flag 2 is cleared and flag 4 is set, it is shown, and it is added as a child of the view. If adding fails, the window is destroyed through the window manager; otherwise it is brought to the front.
    pub fn set_mouse_scroll(&self, x: i32, y: i32) {
        self.anchor_x.set(x);
        self.anchor_y.set(y);
        if self.window.borrow().is_some() {
            return;
        }
        let sl = ::av_lib::sl_buffer::SLBuffer::from_ids(0x856d_dbac, 0x46a0_06b0, 0x094a_c89a, 1, false);
        let Some(b) = sl.buffer.clone() else { return };
        *self.window.borrow_mut() = Some(b.clone());
        let c = b.convert_rgb_value_to_native(255, 0, 255);
        b.set_transparency(c);
        let a = b.get_buffer_area();
        let (left, top, right, bottom) = (a.left, a.top, a.right, a.bottom);
        let Some(wcm) = av_win::services::wcm() else { return };
        let gb: Rc<dyn av_win::draw::BufferInterface> = Rc::new(av_win::graphic_bind::GBuf(b));
        let Some(w) = wcm.create_win_bmp(SCROLL_CHILD_WINDOW_ID, Some(gb), true) else { return };
        let half_w = right.wrapping_sub(left) / 2;
        let half_h = bottom.wrapping_sub(top) / 2;
        w.set_area(
            left.wrapping_sub(half_w).wrapping_add(x),
            top.wrapping_sub(half_h).wrapping_add(y),
            right.wrapping_sub(half_w).wrapping_add(x),
            bottom.wrapping_sub(half_h).wrapping_add(y),
        );
        w.set_flag(2, false);
        w.set_flag(4, true);
        w.show_window();
        let view = self.base.view3d.borrow().clone().expect("+0x28 cISC4View3DWin (not tested by the original)");
        let vw = view.as_igz_win().expect("AsIGZWin (not tested by the original)");
        if vw.child_add(&w) {
            vw.child_to_front(&w);
        } else if let Some(wm) = vw.get_window_manager() {
            wm.destroy_window(&w);
        }
    }

    /// The view's `AsWin`, its child `SCROLL_CHILD_WINDOW_ID`. The original
    /// tests neither the 3D view nor the `AsWin` result for null.
    fn scroll_child(&self) -> (Rc<dyn View3DWinInterface>, Option<av_win::win::WinRef>) {
        let view = self.base.view3d.borrow().clone().expect("+0x28 cISC4View3DWin (not tested by the original)");
        let child = view
            .as_igz_win()
            .expect("AsIGZWin (not tested by the original)")
            .get_child_window_from_id(SCROLL_CHILD_WINDOW_ID);
        (view, child)
    }

    /// `ScrollStop` and, with the child, `AsWin()->ChildDelete(child)`.
    fn stop_and_delete(view: &dyn View3DWinInterface, child: Option<av_win::win::WinRef>) {
        view.scroll_stop();
        if let Some(child) = child {
            view.as_igz_win().expect("AsIGZWin (not tested by the original)").child_delete(&child);
        }
    }

    /// Returns true if not initialized.
    /// Otherwise finds the child window, releases capture if it was not already capturing before init, stops scrolling, deletes the child, releases and clears the window buffer, and runs the base shutdown. Returns true.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        let (view, child) = self.scroll_child();
        if !self.was_capturing.get() {
            self.base.release_capture();
        }
        Self::stop_and_delete(&*view, child);
        let w = self.window.borrow_mut().take();
        drop(w);
        self.base.shutdown();
        true
    }

    /// Finds the child window, stops scrolling, deletes the child, then runs the base end-of-input handling.
    pub fn end_input(&self) {
        let (view, child) = self.scroll_child();
        Self::stop_and_delete(&*view, child);
        self.base.end_input();
    }

    /// Ends input and returns true.
    pub fn on_mouse_up_r(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        self.end_input();
        true
    }

    /// Returns true: this view scrolls itself.
    pub fn is_self_scrolling_view(&self) -> bool {
        true
    }

    /// Reads the right mouse button state (virtual key 2), then calls [`Self::on_mouse_move_with`] with the cursor setter and the view's scrolling setter.
    pub fn on_mouse_move(&self, x: i32, y: i32, flags: u32) -> bool {
        let key = get_async_key_state(2);
        let view = self.base.view3d.borrow().clone();
        self.on_mouse_move_with(
            x,
            y,
            flags,
            key,
            &|id| ViewInputControlInterface::set_cursor_by_id(&self.base, id),
            &|on, angle, speed| {
                view.as_ref()
                    .expect("+0x28 cISC4View3DWin (not tested by the original)")
                    .set_scrolling(on, angle, speed);
            },
        )
    }

    /// If the right button is released, returns the result of `on_mouse_up_r`.
    /// Otherwise computes dx and dy from the anchor, then halves them (truncating). Speed is full beyond the outer threshold, half the offset past the inner threshold, and zero inside it. The cursor is chosen by the threshold bands, and the cursor-set flag is set to 1 when the chosen band is not `CURSOR_NONE`.
    /// Scrolling is set with angle atan((dy/2) / (dx/2)), plus pi when moving left, and magnitude min(1, |half| / (outer - inner)). The angle is 0 or pi when dy is 0, and pi/2 or 3pi/2 when |dx| < 2.
    /// Returns false on this path.
    pub fn on_mouse_move_with(
        &self,
        x: i32,
        y: i32,
        flags: u32,
        key_state: u16,
        set_cursor: &dyn Fn(u32),
        set_scrolling: &dyn Fn(bool, f32, f32),
    ) -> bool {
        if key_state == 0 {
            return self.on_mouse_up_r(x, y, flags);
        }
        let dx = x.wrapping_sub(self.anchor_x.get());
        let half_x = dx / 2;
        let dy = y.wrapping_sub(self.anchor_y.get());
        let half_dy_mag = (dy / 2).cast_unsigned();
        // The C comparisons of the original: int against unsigned is unsigned.
        let abs_half_x = (if dx > -2 { half_x } else { half_x.wrapping_neg() }).cast_unsigned();
        let dead_zone = self.dead_zone.get();
        let full_speed = self.full_speed.get();
        let clamped_dy = if dy > -2 { half_dy_mag } else { half_dy_mag.wrapping_neg() };
        if abs_half_x > full_speed {
            let f = full_speed.to_f32_lossy();
            self.speed_x.set(if dx <= 1 { -f } else { f });
        }
        if clamped_dy > full_speed {
            let f = full_speed.to_f32_lossy();
            self.speed_y.set(if dy <= 1 { -f } else { f });
        }
        if abs_half_x <= full_speed && abs_half_x > dead_zone {
            self.speed_x.set(half_x.to_f32_lossy());
        }
        if clamped_dy <= full_speed && clamped_dy > dead_zone {
            self.speed_y.set(half_dy_mag.cast_signed().to_f32_lossy());
        }
        let moving = abs_half_x > dead_zone || abs_half_x > full_speed;
        if !moving {
            self.speed_x.set(0.0);
        }
        if clamped_dy <= full_speed && clamped_dy <= dead_zone {
            self.speed_y.set(0.0);
        }
        let cursor;
        let mut scrolling;
        if clamped_dy <= dead_zone && !(moving || clamped_dy > full_speed) {
            if self.base.cursor_id.get() != CURSOR_NONE {
                set_cursor(CURSOR_NONE);
            }
            cursor = CURSOR_NONE;
            scrolling = false;
        } else {
            let half_y = half_dy_mag.cast_signed();
            let dz = dead_zone.cast_signed();
            let neg = dz.wrapping_neg();
            cursor = if half_y < dz {
                if half_y > neg {
                    if half_x < dz { if half_x > neg { CURSOR_NONE } else { CURSOR_W } } else { CURSOR_E }
                } else if half_x < dz {
                    if half_x > neg { CURSOR_N } else { CURSOR_NW }
                } else {
                    CURSOR_NE
                }
            } else if half_x < dz {
                if half_x > neg { CURSOR_S } else { CURSOR_SW }
            } else {
                CURSOR_SE
            };
            scrolling = cursor != CURSOR_NONE;
            if cursor != CURSOR_NONE && !self.started.get() {
                self.started.set(true);
                scrolling = true;
            }
        }
        if self.base.cursor_id.get() != cursor {
            set_cursor(cursor);
        }
        let magnitude = half_x.to_f32_lossy();
        let mut ratio = (magnitude * magnitude + (half_dy_mag.wrapping_mul(half_dy_mag).cast_signed()).to_f32_lossy())
            .sqrt()
            / (full_speed.wrapping_sub(dead_zone).to_f32_lossy());
        // A 0/0 division (zero-width dead zone, mouse exactly on the anchor) gives the x86 default NaN 0xffc00000; ARM would give 0x7fc00000.
        if ratio.is_nan() {
            ratio = f32::from_bits(0xffc0_0000);
        }
        let speed = if 1.0_f32 < ratio { 1.0 } else { ratio };
        if !scrolling {
            set_scrolling(false, 0.0, speed);
            return false;
        }
        let angle = if dx >= 2 {
            if dy <= -2 || dy >= 2 { atanf((half_dy_mag.cast_signed()).to_f32_lossy() / magnitude) } else { 0.0 }
        } else if dx <= -2 {
            if dy <= -2 || dy >= 2 {
                atanf((half_dy_mag.cast_signed()).to_f32_lossy() / magnitude) + PI_F
            } else {
                PI_F
            }
        } else {
            VERTICAL_ANGLES[usize::from(dy < -1)]
        };
        set_scrolling(true, angle, speed);
        false
    }
}

/// `atanf` of the `x86_64` libm, which the mouse scroll's angle takes: the host's (or its double `atan` rounded to
/// float) misses by one ulp on many ratios.
fn atanf(x: f32) -> f32 {
    framework::x86_libm::atanf(x)
}

/// Implements the interface lookup and the reference count from the base control. The final release calls the derived Shutdown first.
impl Object for ViewInputControlCityScroll {
    crate::com_macros::view_input_control_faces!(ViewInputControlCityScroll);
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.base.add_ref(),
            framework::refcount::Op::Release => {
                self.base.release_with(|| self.base.final_release_with(|| self.shutdown()))
            }
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}
crate::com_macros::view_input_control_into_rc!(ViewInputControlCityScroll);

/// The ViewInputControlInterface face of ViewInputControlCityScroll (vtable of the class,
/// tools/sc4skel.py): Init, Shutdown, `IsSelfScrollingView`, `OnMouseUpR` and `OnMouseMove` are its own,
/// the rest the base's (ViewInputControl).
impl ViewInputControlInterface for ViewInputControlCityScroll {
    fn init(&self) -> bool {
        ViewInputControlCityScroll::init(self)
    }
    fn shutdown(&self) -> bool {
        ViewInputControlCityScroll::shutdown(self)
    }
    fn get_id(&self) -> u32 {
        ViewInputControlInterface::get_id(&self.base)
    }
    fn set_id(&self, id: u32) {
        ViewInputControlInterface::set_id(&self.base, id);
    }
    fn get_cursor(&self) -> Option<Rc<dyn CursorInterface>> {
        ViewInputControlInterface::get_cursor(&self.base)
    }
    fn set_cursor(&self, cursor: Option<&Rc<dyn CursorInterface>>) {
        ViewInputControlInterface::set_cursor(&self.base, cursor);
    }
    fn set_cursor_by_id(&self, cursor_id: u32) {
        ViewInputControlInterface::set_cursor_by_id(&self.base, cursor_id);
    }
    fn set_window(&self, win: Option<&Rc<dyn WinInterface>>) {
        ViewInputControlInterface::set_window(&self.base, win);
    }
    fn is_self_scrolling_view(&self) -> bool {
        ViewInputControlCityScroll::is_self_scrolling_view(self)
    }
    fn should_stack(&self) -> bool {
        ViewInputControlInterface::should_stack(&self.base)
    }
    fn on_character(&self, ch: i8) -> bool {
        ViewInputControlInterface::on_character(&self.base, ch)
    }
    fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_key_down(&self.base, vkey, modifiers)
    }
    fn on_key_up(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_key_up(&self.base, vkey, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_mouse_down_l(&self.base, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlInterface::on_mouse_up_l(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlCityScroll::on_mouse_up_r(self, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlCityScroll::on_mouse_move(self, x, y, modifiers)
    }
    fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, wheel_delta: i32) -> bool {
        ViewInputControlInterface::on_mouse_wheel(&self.base, x, y, modifiers, wheel_delta)
    }
    fn on_mouse_exit(&self) -> bool {
        ViewInputControlInterface::on_mouse_exit(&self.base)
    }
    fn activate(&self) {
        ViewInputControlInterface::activate(&self.base);
    }
    fn deactivate(&self) {
        ViewInputControlInterface::deactivate(&self.base);
    }
    fn am_capturing(&self) -> bool {
        ViewInputControlInterface::am_capturing(&self.base)
    }
}

impl Drop for ViewInputControlCityScroll {
    /// Drop does nothing beyond the base destructor, which releases nothing. The window reference is released by shutdown, not here.
    fn drop(&mut self) {}
}

#[cfg(test)]
mod tests_libm {
    use super::*;

    /// The scroll angle is the `x86_64` libm's `atanf` of a ratio of two pixel distances, bit for bit: the arm64 double
    /// `atan` rounded to float misses by one ulp on many of them (`atan(1/6)` among the first), and the camera would
    /// scroll along another direction.
    #[test]
    fn the_scroll_angle_is_the_x86_atanf_of_every_pixel_ratio() {
        assert_eq!(atanf(1.0 / 6.0).to_bits(), 0x3e29_1cbd_u32, "atanf(1/6)");
        assert_eq!(atanf(1.0).to_bits(), framework::x86_libm::atanf(1.0).to_bits());
        for dy in 1..=400i32 {
            for dx in 1..=400i32 {
                let x = dy.to_f32_lossy() / dx.to_f32_lossy();
                assert_eq!(atanf(x).to_bits(), framework::x86_libm::atanf(x).to_bits(), "atanf({dy}/{dx})");
            }
        }
    }
}
