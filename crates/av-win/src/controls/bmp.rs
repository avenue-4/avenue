//! A window that displays a bitmap.
//! Derived types (such as the view in UI) reuse this behaviour through [`base`] functions that take the most derived object as `this: &dyn WinBMPInterface`. A derived type embeds [`WinBMP`], forwards its `WinInterface` methods to `base::*`, implements [`WinBMPInterface`] and calls [`register_derived`] so [`as_bmp`] can cast it.
//! Fields after the base window data:
//! - the `WinBMPInterface` interface vtable pointer
//! - the image buffer
//! - alpha blending on/off flag and alpha value (default 0.5); stored and returned only, never read by painting
//! - the source rectangle within the image
//! - flags (default `NO_FILL` | `USE_IMAGE_AREA`)
//!   The window's vtable holds the base window slots followed by the BMP methods.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use framework::math::Rect;

use crate::com::{self, WinObject};
use crate::draw::BufferInterface;
use crate::draw_support;
use crate::ids;
use crate::message::{Message, msg};
use crate::script_props::{self, ResKey, ScriptParam};
use crate::win::{self, WinInterface, WinRef, Window};
use framework::cast::*;

/// Interface ID for `WinBMPInterface` (0xC12CEA13).
pub const IID_IGZWINBMP: u32 = ids::IID_IGZWINBMP;
/// WinCOMDirector: AddCls(-2097256252, `CreateWinBMP`).
pub const CLSID_GZWINBMP: u32 = ids::CLSID_GZWIN_BMP;

/// The flag bits stored in `flags`.
pub mod bmp_flag {
    /// `DoMessage`: after its own handling, forward the message to the
    /// parent (mouse coordinates made parent relative).
    pub const FORWARD_TO_PARENT: u32 = 0x01;
    /// `Paint`: no background fill (ctor default).
    pub const NO_FILL: u32 = 0x02;
    /// `IsPointInWindowScreenCoordinates` always false (clicks go through).
    pub const NOT_HIT: u32 = 0x04;
    /// `Paint`: draw with `DrawBltEdge` (3x3 grid, source divided by 3).
    pub const EDGE_BLT: u32 = 0x08;
    /// `Paint`: source = the image area instead of the whole image (ctor
    /// default).
    pub const USE_IMAGE_AREA: u32 = 0x10;
    /// `Paint`: source = the image area, and the destination offset by it.
    pub const OFFSET_BY_IMAGE_AREA: u32 = 0x20;
    /// Default flags: `NO_FILL` | `USE_IMAGE_AREA` (0x12).
    pub const DEFAULT: u32 = NO_FILL | USE_IMAGE_AREA;
}

/// The messages WinBMP sends its notification target with
/// SendMsg(target, type, x, y, `GetID()`) from its mouse handlers.
pub mod notify {
    /// `OnMouseMove` (0xC89155E3)
    // const initialiser: `as` is the only conversion available in a const context
    #[allow(clippy::cast_sign_loss)]
    pub const MOUSE_MOVE: u32 = -929999389i32 as u32;
    /// `OnMouseDownL` (0x68915615)
    pub const MOUSE_DOWN_L: u32 = 1754355221;
    /// `OnMouseUpL` (0x28916985)
    pub const MOUSE_UP_L: u32 = 680618373;
}

/// Default alpha: 0.5.
pub const DEFAULT_ALPHA: f32 = 0.5;

/// Property IDs for reading BMP window properties in legacy controls.
pub mod prop {
    /// uint32 0..255 (clamped): SetAlphaBlending(true, v / 255.0f).
    pub const ALPHA: u32 = 2816;
    /// uint32: `SetWinBMPFlag(FORWARD_TO_PARENT`, v != 0).
    pub const FORWARD_TO_PARENT: u32 = 61443;
    /// uint32: `SetWinBMPFlag(NO_FILL`, v != 0).
    pub const NO_FILL: u32 = 2817;
    /// uint32: `SetWinBMPFlag(EDGE_BLT`, v != 0).
    pub const EDGE_BLT: u32 = 2818;
    /// "{group,instance}" hex: image resource.
    pub const IMAGE: u32 = 61462;
    /// "(l,t,r,b)" (post pass): `SetImageArea` + `USE_IMAGE_AREA`.
    pub const IMAGE_AREA: u32 = 61464;
    /// `SetResourceKeyParam` ID for the image key (0xAB428C5D).
    // const initialiser: `as` is the only conversion available in a const context
    #[allow(clippy::cast_sign_loss)]
    pub const PARAM_IMAGE_KEY: u32 = -1421702051i32 as u32;
}

/// The WinBMP data (fields after the Window part).
pub struct WinBMP {
    pub win: Window,
    /// The image, held as a shared reference.
    image: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// Whether alpha blending is on. Starts off.
    alpha_blending: Cell<bool>,
    /// The alpha value. Starts at 0.5.
    alpha: Cell<f32>,
    /// The image area. Starts as an empty rectangle at 0, 0, 0, 0.
    image_area: Cell<Rect>,
    /// The flags. Starts as 0x12.
    flags: Cell<u32>,
}

impl WinBMP {
    /// Creates the BMP data without registering it, for derived types that embed it.
    pub fn new_data() -> WinBMP {
        WinBMP {
            win: Window::new(),
            image: RefCell::new(None),
            alpha_blending: Cell::new(false),
            alpha: Cell::new(DEFAULT_ALPHA),
            image_area: Cell::new(Rect::new(0, 0, 0, 0)),
            flags: Cell::new(bmp_flag::DEFAULT),
        }
    }

    /// `new WinBMP()`.
    pub fn new() -> Rc<WinBMP> {
        win::finish_new(Self::new_data())
    }

    /// The raw flag word.
    pub fn flags_raw(&self) -> u32 {
        self.flags.get()
    }

    /// The image, as a shared reference.
    pub fn image_ref(&self) -> Option<Rc<dyn BufferInterface>> {
        self.image.borrow().clone()
    }

    /// The image area rectangle.
    pub fn image_area_raw(&self) -> Rect {
        self.image_area.get()
    }
}

/// WinBMPInterface, in interface vtable order (primary vtable offset second).
pub trait WinBMPInterface: WinInterface {
    /// The WinBMP data of the object.
    fn win_bmp(&self) -> &WinBMP;
    /// `self` as the interface (what `base::*` take).
    fn as_bmp_dyn(&self) -> &dyn WinBMPInterface;

    fn as_igz_win(&self) -> Option<WinRef> {
        self.win().this()
    }
    fn set_bmp(&self, image: Option<Rc<dyn BufferInterface>>) {
        base::set_bmp(self.as_bmp_dyn(), image);
    }
    /// Returns the buffer for any IID here, since buffers do not model the interface lookup.
    /// Returns None without an image.
    fn get_bmp(&self, iid: u32) -> Option<Rc<dyn BufferInterface>> {
        base::get_bmp(self.as_bmp_dyn(), iid)
    }
    fn set_alpha_blending(&self, on: bool, alpha: f32) {
        base::set_alpha_blending(self.as_bmp_dyn(), on, alpha);
    }
    fn get_alpha_blending(&self) -> (bool, f32) {
        base::get_alpha_blending(self.as_bmp_dyn())
    }
    fn set_image_area(&self, r: &Rect) {
        base::set_image_area(self.as_bmp_dyn(), r);
    }
    fn get_image_area(&self) -> Rect {
        base::get_image_area(self.as_bmp_dyn())
    }
    fn get_win_bmp_flag(&self, mask: u32) -> bool {
        base::get_win_bmp_flag(self.as_bmp_dyn(), mask)
    }
    fn set_win_bmp_flag(&self, mask: u32, on: bool) {
        base::set_win_bmp_flag(self.as_bmp_dyn(), mask, on);
    }
}
framework::interface_id!(dyn WinBMPInterface = IID_IGZWINBMP);

/// The WinBMP implementations. `this` is the most derived object.
pub mod base {
    use super::*;

    /// The interface lookup check: true for the `WinBMPInterface` IID, otherwise defers to the base window's check.
    /// The IID table of the class's [`win_interface_ids!`](crate::win_interface_ids) list is used by derived classes whose interface chains to this one.
    pub fn query_interface(iid: u32) -> bool {
        <WinBMP as crate::win::WinInterface>::class_interface_ids().contains(&iid)
    }

    /// Does nothing if already initialised. Otherwise sets the image area to the window's full size from the origin, then initialises the base window.
    pub fn init(this: &dyn WinBMPInterface) -> bool {
        if this.get_flag(crate::flags::INITIALIZED) {
            return true;
        }
        let r = Rect::new(0, 0, this.get_w(), this.get_h());
        set_source_buffer_area_from_window_area(this, &r);
        win::base::init(this.as_win())
    }

    /// Sets the image area to a rectangle at the origin with the size of `r`, clipped to the image size.
    pub fn set_source_buffer_area_from_window_area(this: &dyn WinBMPInterface, r: &Rect) {
        let d = this.win_bmp();
        let w = r.right.wrapping_sub(r.left);
        let h = r.bottom.wrapping_sub(r.top);
        let mut a = Rect::new(0, 0, w, h);
        d.image_area.set(a);
        let img = d.image.borrow().clone();
        let Some(img) = img else { return };
        if w > img.width().cast_signed() {
            a.right = img.width().cast_signed();
            d.image_area.set(a);
        }
        if a.bottom > img.height().cast_signed() {
            a.bottom = img.height().cast_signed();
            d.image_area.set(a);
        }
    }

    /// Releases the image (regardless of init state), then shuts down the base window.
    pub fn shutdown(this: &dyn WinBMPInterface) -> bool {
        let old = this.win_bmp().image.borrow_mut().take();
        drop(old);
        win::base::shutdown(this.as_win())
    }

    /// Fills the area with the fill colour unless `NO_FILL` is set.
    /// If there is an image, the source is the image area (when `USE_IMAGE_AREA` or `OFFSET_BY_IMAGE_AREA` is set) or the whole image buffer area.
    /// With `EDGE_BLT`, the source's right and bottom are divided by 3 and the image is drawn with an edge blit into the area.
    /// Otherwise a single blit goes to a destination rectangle at the area's top-left, sized to the source. With `OFFSET_BY_IMAGE_AREA`, the destination is offset by the source's top-left instead.
    pub fn on_paint(this: &dyn WinBMPInterface) -> bool {
        let d = this.win_bmp();
        let w = this.win();
        let dc = w.draw_context_ref();
        let area = WinInterface::get_area_to_draw_to(w);
        if d.flags.get() & bmp_flag::NO_FILL == 0 {
            // The original dereferences the draw context without a check.
            if let Some(dc) = dc.as_ref() {
                dc.set_color(this.get_fill_color_rgb());
                dc.fill(&area);
            }
        }
        let img = d.image.borrow().clone();
        let Some(img) = img else { return true };
        let mut src = if this.get_win_bmp_flag(bmp_flag::USE_IMAGE_AREA)
            || this.get_win_bmp_flag(bmp_flag::OFFSET_BY_IMAGE_AREA)
        {
            d.image_area.get()
        } else {
            img.get_buffer_area()
        };
        let Some(dc) = dc else { return true };
        if this.get_win_bmp_flag(bmp_flag::EDGE_BLT) {
            src.right /= 3;
            src.bottom /= 3;
            draw_support::draw_blt_edge(dc.as_ref(), &img, &src, &area, true);
            return true;
        }
        let (l, t) = (area.left, area.top);
        let r = src.right.wrapping_add(l);
        let b = src.bottom.wrapping_add(t);
        let mut dst = Rect::new(l, t, r.wrapping_sub(src.left), b.wrapping_sub(src.top));
        if this.get_win_bmp_flag(bmp_flag::OFFSET_BY_IMAGE_AREA) {
            dst = Rect::new(l.wrapping_add(src.left), t.wrapping_add(src.top), r, b);
        }
        dc.blt(&img, &src, &dst);
        true
    }

    /// Only in Avenue (live play): [`on_paint`] is pure. Hashes everything it reads: the flags (no fill, edge
    /// blit, image area use), the fill colour, the image and the image area (and the alpha settings, kept with
    /// them).
    pub fn paint_state(this: &dyn WinBMPInterface, h: &mut std::hash::DefaultHasher) -> bool {
        use crate::controls::paint_hash;
        use std::hash::Hash;
        let d = this.win_bmp();
        (d.flags.get(), d.alpha_blending.get()).hash(h);
        paint_hash::f32_bits(d.alpha.get(), h);
        paint_hash::rect(&d.image_area.get(), h);
        paint_hash::buffer(d.image.borrow().as_ref(), h);
        this.get_fill_color_rgb().hash(h);
        true
    }

    /// Does nothing if the image is unchanged. Otherwise it swaps in the new image, resets the image area to the window's full size and invalidates this window and its parents.
    pub fn set_bmp(this: &dyn WinBMPInterface, image: Option<Rc<dyn BufferInterface>>) {
        let d = this.win_bmp();
        let same = match (d.image.borrow().as_ref(), image.as_ref()) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let old = std::mem::replace(&mut *d.image.borrow_mut(), image);
        drop(old);
        let a = this.get_area();
        set_source_buffer_area_from_window_area(this, &a);
        this.invalidate_self_and_parents();
    }

    /// Returns None if there is no image; otherwise returns the image. The requested interface ID is not used here.
    pub fn get_bmp(this: &dyn WinBMPInterface, _iid: u32) -> Option<Rc<dyn BufferInterface>> {
        this.win_bmp().image.borrow().clone()
    }

    /// Stores the alpha blending settings and invalidates this window and its parents.
    pub fn set_alpha_blending(this: &dyn WinBMPInterface, on: bool, alpha: f32) {
        let d = this.win_bmp();
        d.alpha_blending.set(on);
        d.alpha.set(alpha);
        this.invalidate_self_and_parents();
    }

    /// Returns the stored alpha blending flag and alpha value.
    pub fn get_alpha_blending(this: &dyn WinBMPInterface) -> (bool, f32) {
        let d = this.win_bmp();
        (d.alpha_blending.get(), d.alpha.get())
    }

    /// Stores the image area. If there is an image, negative left/top are clamped to 0 and right/bottom are clipped to the image size.
    pub fn set_image_area(this: &dyn WinBMPInterface, r: &Rect) {
        let d = this.win_bmp();
        let mut a = *r;
        d.image_area.set(a);
        let img = d.image.borrow().clone();
        let Some(img) = img else { return };
        if a.left < 0 {
            a.left = 0;
        }
        if a.top < 0 {
            a.top = 0;
        }
        if a.right > img.width().cast_signed() {
            a.right = img.width().cast_signed();
        }
        if a.bottom > img.height().cast_signed() {
            a.bottom = img.height().cast_signed();
        }
        d.image_area.set(a);
    }

    /// Returns the image area.
    pub fn get_image_area(this: &dyn WinBMPInterface) -> Rect {
        this.win_bmp().image_area.get()
    }

    /// Reads the BMP-specific flags selected by `mask`.
    pub fn get_win_bmp_flag(this: &dyn WinBMPInterface, mask: u32) -> bool {
        this.win_bmp().flags.get() & mask != 0
    }

    /// Sets or clears the BMP flags selected by `mask`. Changing them has no side effects (no redraw is triggered).
    pub fn set_win_bmp_flag(this: &dyn WinBMPInterface, mask: u32, on: bool) {
        let d = this.win_bmp();
        if on {
            d.flags.set(d.flags.get() | mask);
        } else {
            d.flags.set(d.flags.get() & !mask);
        }
    }

    /// Key messages (types 5 and 6) return the base window's result.
    /// Left-button down, up and move messages (types 7, 10 and 13) first run the base window's handler, ignoring its result.
    /// All other messages, including those, then go to forwarding: if `FORWARD_TO_PARENT` is not set or there is no parent, returns false.
    /// Otherwise mouse messages (types 7 to 14) have their coordinates offset by the window's left and top, and the message is passed to the parent.
    pub fn do_message(this: &dyn WinBMPInterface, m: &mut Message) -> bool {
        let t = m.msg_type;
        if t <= 13 {
            if (0x2480u32 >> t) & 1 != 0 {
                win::base::do_message(this.as_win(), m);
            } else if (0x60u32 >> t) & 1 != 0 {
                return win::base::do_message(this.as_win(), m);
            }
        }
        if !this.get_win_bmp_flag(bmp_flag::FORWARD_TO_PARENT) {
            return false;
        }
        let Some(parent) = this.win().parent() else { return false };
        if m.msg_type.wrapping_sub(7) <= 7 {
            m.p1 = m.p1.wrapping_add(i64::from(this.get_l()).cast_unsigned());
            m.p2 = m.p2.wrapping_add(i64::from(this.get_t()).cast_unsigned());
        }
        parent.do_message(m)
    }

    /// Sends a key-down notification (type 5) with the key and flags to the notification target.
    pub fn on_key_down(this: &dyn WinBMPInterface, key: u32, flags: u32) -> bool {
        send_to_target(this, msg::KEY_DOWN, u64::from(key), u64::from(flags), 0)
    }

    /// Sends a key-up notification (type 6) with the key and flags to the notification target.
    pub fn on_key_up(this: &dyn WinBMPInterface, key: u32, flags: u32) -> bool {
        send_to_target(this, msg::KEY_UP, u64::from(key), u64::from(flags), 0)
    }

    /// Sends a message to the target window; returns false if the target is not a valid window (for example, null).
    fn send_to_target(this: &dyn WinBMPInterface, t: u32, p1: u64, p2: u64, p3: u64) -> bool {
        match this.win().notification_target() {
            Some(nt) => this.send_msg5(&nt, t, p1, p2, p3),
            None => false,
        }
    }

    /// Returns false if `NOT_HIT` is set; otherwise defers to the base window's check.
    pub fn is_point_in_window_screen_coordinates(this: &dyn WinBMPInterface, x: i32, y: i32) -> bool {
        if this.get_win_bmp_flag(bmp_flag::NOT_HIT) {
            return false;
        }
        win::base::is_point_in_window_screen_coordinates(this.as_win(), x, y)
    }

    /// Sends mouse-move message `0xC89155E3` with the coordinates and this window's ID to the notification target.
    pub fn on_mouse_move(this: &dyn WinBMPInterface, x: i32, y: i32) -> bool {
        send_to_target(
            this,
            notify::MOUSE_MOVE,
            i64::from(x).cast_unsigned(),
            i64::from(y).cast_unsigned(),
            u64::from(this.get_id()),
        )
    }

    /// Sends left-button-down message `0x68915615` with the coordinates and this window's ID to the notification target.
    pub fn on_mouse_down_l(this: &dyn WinBMPInterface, x: i32, y: i32) -> bool {
        send_to_target(
            this,
            notify::MOUSE_DOWN_L,
            i64::from(x).cast_unsigned(),
            i64::from(y).cast_unsigned(),
            u64::from(this.get_id()),
        )
    }

    /// Sends left-button-up message `0x28916985` with the coordinates and this window's ID to the notification target.
    pub fn on_mouse_up_l(this: &dyn WinBMPInterface, x: i32, y: i32) -> bool {
        send_to_target(
            this,
            notify::MOUSE_UP_L,
            i64::from(x).cast_unsigned(),
            i64::from(y).cast_unsigned(),
            u64::from(this.get_id()),
        )
    }
}

impl WinInterface for WinBMP {
    // Interface table for the interface lookup, checked in this order, followed by the base window's entries.
    crate::win_interface_ids! { WinBMP { dyn WinBMPInterface } }
    fn as_bmp_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn WinBMPInterface>> {
        Some(self)
    }
    crate::impl_win_plumbing!(win);

    fn do_message(&self, m: &mut Message) -> bool {
        base::do_message(self, m)
    }
    fn init(&self) -> bool {
        base::init(self)
    }
    fn shutdown(&self) -> bool {
        base::shutdown(self)
    }
    /// Forwards to the base window's `SetArea`.
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        win::base::set_area(self, l, t, r, b);
    }
    fn is_point_in_window_screen_coordinates(&self, x: i32, y: i32) -> bool {
        base::is_point_in_window_screen_coordinates(self, x, y)
    }
    fn on_paint(&self) -> bool {
        base::on_paint(self)
    }
    /// Only in Avenue (live play): see [`base::paint_state`].
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        base::paint_state(self, h)
    }
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        base::on_key_down(self, key, flags)
    }
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        base::on_key_up(self, key, flags)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        base::on_mouse_down_l(self, x, y)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, _flags: u32) -> bool {
        base::on_mouse_up_l(self, x, y)
    }
    fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        base::on_mouse_move(self, x, y)
    }
}

impl WinBMPInterface for WinBMP {
    fn win_bmp(&self) -> &WinBMP {
        self
    }
    fn as_bmp_dyn(&self) -> &dyn WinBMPInterface {
        self
    }
}

impl Drop for WinBMP {
    /// Releases the image, runs the base shutdown, then the embedded base window is dropped.
    fn drop(&mut self) {
        let old = self.image.get_mut().take();
        drop(old);
        win::base::shutdown(self);
    }
}

/// The interface lookup (WinBMPInterface): the window as the interface, if it answers IID -1054021101
/// (WinBMP or a derived class that declares the face with [`win_interface_ids!`](crate::win_interface_ids)).
pub fn as_bmp(w: &dyn WinInterface) -> Option<Rc<dyn WinBMPInterface>> {
    let this = w.win().this()?;
    crate::win::typed_face(&this, this.clone().as_bmp_win())
}

/// `CreateWinBMP`
// Registered as a class factory, whose signature returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create() -> Option<WinObject> {
    Some(WinObject::Win(WinBMP::new()))
}

/// WinCOMDirector: AddCls(-2097256252, `CreateWinBMP`).
pub fn register() {
    com::add_cls(CLSID_GZWINBMP, create);
    // sInterpretVocab: InterpretPropertiesWin* by the control IID.
    crate::script_props::register_interpreter(IID_IGZWINBMP, interpret_properties);
}

/// Applies BMP properties in two passes. The pre pass sets alpha, the three flags and the image; the post pass sets the image area.
pub fn interpret_properties(win: &WinRef, params: &[ScriptParam], pre: bool) {
    let Some(bmp) = as_bmp(win.as_win()) else { return };
    if pre {
        if let Some(v) = script_props::get_property_u32(params, prop::ALPHA) {
            let v = if v >= 256 { 255 } else { v };
            bmp.set_alpha_blending(true, v.to_f32_lossy() / 255.0);
        }
        if let Some(v) = script_props::get_property_u32(params, prop::FORWARD_TO_PARENT) {
            bmp.set_win_bmp_flag(bmp_flag::FORWARD_TO_PARENT, v != 0);
        }
        if let Some(v) = script_props::get_property_u32(params, prop::NO_FILL) {
            bmp.set_win_bmp_flag(bmp_flag::NO_FILL, v != 0);
        }
        if let Some(v) = script_props::get_property_u32(params, prop::EDGE_BLT) {
            bmp.set_win_bmp_flag(bmp_flag::EDGE_BLT, v != 0);
        }
        if let Some(s) = script_props::get_property_string(params, prop::IMAGE) {
            let (group, instance) = script_props::scan_hex_pair(s);
            let img = script_props::load_buffer(group, instance);
            if let Some(img) = img.as_ref() {
                bmp.set_bmp(Some(img.clone()));
                win.set_size(img.width().cast_signed(), img.height().cast_signed());
            }
            script_props::set_resource_key_param(
                win,
                prop::PARAM_IMAGE_KEY,
                &ResKey::new(script_props::RES_TYPE_IMAGE, group, instance),
            );
            script_props::set_gzwin_image(win, group, instance, 0);
        }
    } else if let Some(r) = script_props::get_property_rect(params, prop::IMAGE_AREA) {
        bmp.set_image_area(&r);
        bmp.set_win_bmp_flag(bmp_flag::USE_IMAGE_AREA, true);
    } else {
        bmp.set_win_bmp_flag(bmp_flag::USE_IMAGE_AREA, false);
    }
}
