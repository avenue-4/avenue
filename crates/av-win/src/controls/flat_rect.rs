//! A filled rectangle with optional one-pixel outlines.
//! It is a base class: a derived type (such as the title bar) embeds it and overrides some methods. The behaviour lives in [`base`] as functions taking `this: &dyn WinFlatRectInterface`, the most derived object, so every vtable call reaches the derived override. A derived type embeds [`WinFlatRect`], implements [`WinInterface`] by forwarding the overridden slots to `base::*` (as [`WinFlatRect`] itself does below), implements [`WinFlatRectInterface`] (overriding what it overrides) and registers itself with [`register_derived`] so [`as_flat_rect`] can cast it.
//! Layout (the object starts with the window data, primary vtable = window slots plus the flat-rect virtuals):
//! - interface vtable pointer
//! - u8 size mode (`AutoSize`)
//! - u8 outline flags
//! - outline colours (left, top, right, bottom), packed `r << 16 | g << 8 | b`, used as draw colours as is

use std::cell::Cell;
use std::rc::Rc;

use framework::math::Rect;

use crate::com::{self, WinObject};
use crate::ids;
use crate::message::Message;
use crate::script_props::{self, ScriptParam};
use crate::services;
use crate::win::{self, WinInterface, WinRef, Window};
use framework::cast::*;

/// Interface ID of the flat-rect interface, as answered by the interface lookup.
pub const IID_IGZWINFLATRECT: u32 = ids::IID_IGZWINFLATRECT;
/// WinCOMDirector: AddCls(-1028675730, `CreateWinFlatRect`).
pub const CLSID_GZWINFLATRECT: u32 = ids::CLSID_GZWIN_FLAT_RECT;

/// Outline flag bits (`outline_flags`), as `Paint` and `SetOutlineFlags` test them.
pub mod outline {
    /// `Paint`: left edge, colour 0, `Line(l, t, l, b - 1)`.
    pub const LEFT: u8 = 0x01;
    /// `Paint`: top edge, colour 1, `Line(l, t, r - 1, t)`.
    pub const TOP: u8 = 0x02;
    /// `Paint`: right edge, colour 2, `Line(r - 1, t, r - 1, b - 1)`.
    pub const RIGHT: u8 = 0x04;
    /// `Paint`: bottom edge, colour 3, `Line(l, b - 1, r - 1, b - 1)`.
    pub const BOTTOM: u8 = 0x08;
    /// `SetOutlineFlags`: raised bevel (left/top light, right/bottom dark),
    /// then `|= 0xF`.
    pub const RAISED: u8 = 0x10;
    /// `SetOutlineFlags`: sunken bevel (left/top dark, right/bottom light),
    /// then `|= 0xF` (RAISED wins when both are set).
    pub const SUNKEN: u8 = 0x20;
    /// `Paint`: no background fill.
    pub const NO_FILL: u8 = 0x40;
}

/// `SetOutlineFlags`: `WCM()->DefaultColor(-1466548307`, r, g, b) (0xA8963FAD),
/// the dark bevel colour (default (64, 64, 64); (0, 0, 0) before the WCM
/// lookup).
pub const COLOR_BEVEL_DARK: i32 = -1466548307;
/// `SetOutlineFlags`: `WCM()->DefaultColor(144064431`, r, g, b) (0x08963FAF),
/// the light bevel colour (default (192, 192, 192); (255, 255, 255) before
/// the WCM lookup).
pub const COLOR_BEVEL_LIGHT: i32 = 144064431;

/// Property IDs recognised when interpreting flat-rect properties from a legacy control script.
pub mod prop {
    /// Outline style, repeatable uint32 (every entry is OR'ed in).
    pub const OUTLINE: u32 = 61445;
    /// Outline colour 0..3, "(r,g,b)" strings: SetOutlineColor(0..3, r, g, b).
    pub const OUTLINE_COLOR_LEFT: u32 = 512;
    pub const OUTLINE_COLOR_TOP: u32 = 513;
    pub const OUTLINE_COLOR_RIGHT: u32 = 514;
    pub const OUTLINE_COLOR_BOTTOM: u32 = 515;
    /// Values of OUTLINE and the bits they add.
    pub const OUTLINE_LEFT: u32 = 61446;
    pub const OUTLINE_TOP: u32 = 516;
    pub const OUTLINE_RIGHT: u32 = 61447;
    pub const OUTLINE_BOTTOM: u32 = 517;
    pub const OUTLINE_ALL: u32 = 518;
    pub const OUTLINE_NO_TOP: u32 = 519;
    pub const OUTLINE_NO_LEFT: u32 = 520;
    pub const OUTLINE_SUNKEN: u32 = 61451;
    pub const OUTLINE_RAISED: u32 = 61452;
    pub const OUTLINE_NO_FILL: u32 = 61454;
}

/// The WinFlatRect data (fields after the Window part).
pub struct WinFlatRect {
    pub win: Window,
    /// The `AutoSize` mode (ctor: 0)
    size_mode: Cell<u8>,
    /// Outline flags (ctor: 0)
    outline_flags: Cell<u8>,
    /// Colours of the left, top, right and bottom edges (ctor: 0)
    outline_colors: Cell<[u32; 4]>,
}

impl WinFlatRect {
    /// Constructs the flat-rect data without registering it, for derived types that embed it. They call `win::finish_new` on the outer object.
    pub fn new_data() -> WinFlatRect {
        WinFlatRect {
            win: Window::new(),
            size_mode: Cell::new(0),
            outline_flags: Cell::new(0),
            outline_colors: Cell::new([0; 4]),
        }
    }

    /// `new WinFlatRect()`.
    pub fn new() -> Rc<WinFlatRect> {
        win::finish_new(Self::new_data())
    }

    /// The `outline_flags` byte.
    pub fn outline_flags_raw(&self) -> u8 {
        self.outline_flags.get()
    }

    /// The four packed outline colours (left, top, right, bottom).
    pub fn outline_colors_raw(&self) -> [u32; 4] {
        self.outline_colors.get()
    }

    /// The `size_mode` byte.
    pub fn size_mode_raw(&self) -> u8 {
        self.size_mode.get()
    }

    fn set_color_slot(&self, idx: usize, v: u32) {
        let mut c = self.outline_colors.get();
        c[idx] = v;
        self.outline_colors.set(c);
    }
}

/// WinFlatRectInterface. Methods in interface vtable order; the offset in the
/// primary (Window) vtable of the same virtual is given second. Slots that
/// are Window methods too (the fill colours) carry an `iface_` prefix and
/// run the Window code, as WinFlatRect's overrides do.
pub trait WinFlatRectInterface: WinInterface {
    /// The WinFlatRect data of the object.
    fn flat_rect(&self) -> &WinFlatRect;
    /// `self` as the interface (what `base::*` take).
    fn as_flat_rect_dyn(&self) -> &dyn WinFlatRectInterface;

    /// Returns this window as an `WinInterface`.
    fn as_igz_win(&self) -> Option<WinRef> {
        self.win().this()
    }
    /// Sets the fill colour from separate red, green and blue components.
    fn iface_set_fill_color_rgb3(&self, r: u8, g: u8, b: u8) {
        self.set_fill_color_rgb3(r, g, b);
    }
    /// Gets the fill colour as separate red, green and blue components.
    fn iface_get_fill_color_rgb3(&self) -> (u8, u8, u8) {
        self.get_fill_color_rgb3()
    }
    /// Sets the outline colour of one edge, given as an edge index and red, green and blue values.
    fn set_outline_color_index(&self, edge: i32, r: u8, g: u8, b: u8) {
        base::set_outline_color_index(self.as_flat_rect_dyn(), edge, r, g, b);
    }
    /// Gets the outline colour of one edge as red, green and blue values. None for an edge
    /// outside 0..=3 (the outputs are left untouched).
    fn get_outline_color_index(&self, edge: i32) -> Option<(u8, u8, u8)> {
        base::get_outline_color_index(self.as_flat_rect_dyn(), edge)
    }
    /// Sets the outline colour of all four edges to red, green and blue values.
    fn set_outline_color_rgb(&self, r: u8, g: u8, b: u8) {
        base::set_outline_color_rgb(self.as_flat_rect_dyn(), r, g, b);
    }
    /// Sets the outline flags.
    fn set_outline_flags(&self, flags: i32) -> bool {
        base::set_outline_flags(self.as_flat_rect_dyn(), flags)
    }
    /// Gets the outline flags.
    fn get_outline_flags(&self) -> i32 {
        base::get_outline_flags(self.as_flat_rect_dyn())
    }
    /// Tests whether the outline flag in the given mask is set.
    fn get_outline_flag(&self, mask: i32) -> bool {
        base::get_outline_flag(self.as_flat_rect_dyn(), mask)
    }
    /// Sets the fill colour from a native colour value.
    fn iface_set_fill_color_native(&self, native: u32) {
        self.set_fill_color_native(native);
    }
    /// Gets the fill colour as a native colour value.
    fn iface_get_fill_color_native(&self) -> u32 {
        self.get_fill_color_native()
    }
    /// Sets the outline colour from a native colour value.
    fn set_outline_color_native(&self, native: u32) {
        base::set_outline_color_native(self.as_flat_rect_dyn(), native);
    }
    /// Sets the outline colours of the left, top, right and bottom edges from native colour values.
    fn set_outline_colors(&self, c0: u32, c1: u32, c2: u32, c3: u32) {
        base::set_outline_colors(self.as_flat_rect_dyn(), c0, c1, c2, c3);
    }
    /// Gets the native colours of the left, top, right and bottom edges. None without a graphic
    /// system (the outputs are left untouched).
    fn get_outline_colors(&self) -> Option<[u32; 4]> {
        base::get_outline_colors(self.as_flat_rect_dyn())
    }
    /// Automatically sizes the window for the given rectangle.
    fn auto_size(&self, r: &Rect) -> bool {
        base::auto_size(self.as_flat_rect_dyn(), r)
    }
    /// Sets the size mode.
    fn set_size_mode(&self, mode: i32) -> bool {
        base::set_size_mode(self.as_flat_rect_dyn(), mode)
    }
    /// Gets the size mode.
    fn get_size_mode(&self) -> i32 {
        base::get_size_mode(self.as_flat_rect_dyn())
    }
}
framework::interface_id!(dyn WinFlatRectInterface = IID_IGZWINFLATRECT);

/// The WinFlatRect implementations. `this` is the most derived object.
pub mod base {
    use super::*;

    /// Answers true for the flat-rect interface ID, otherwise defers to the base window's answer.
    /// Used as the IID table of the [`win_interface_ids!`](crate::win_interface_ids) list, for derived types whose interface chains to this one.
    pub fn query_interface(iid: u32) -> bool {
        <WinFlatRect as crate::win::WinInterface>::class_interface_ids().contains(&iid)
    }

    /// Does not dispatch through the base window. Without a parent the message is dropped (returns false). Otherwise mouse messages (types 7 to 14) have the window's relative origin added to their coordinates (x by left, y by top, using 64-bit adds of the sign-extended values), and the message is forwarded to the parent's `DoMessage`.
    pub fn do_message(this: &dyn WinFlatRectInterface, m: &mut Message) -> bool {
        let Some(parent) = this.win().parent() else { return false };
        if m.msg_type.wrapping_sub(7) <= 7 {
            m.p1 = m.p1.wrapping_add(i64::from(this.get_l()).cast_unsigned());
            m.p2 = m.p2.wrapping_add(i64::from(this.get_t()).cast_unsigned());
        }
        parent.do_message(m)
    }

    /// Paints the rectangle. Unless no-fill is set, sets the colour to the fill colour and fills the area to draw to. Then, if any flag other than no-fill is set, draws one line per edge flag in that edge's colour, setting the colour before each line.
    pub fn on_paint(this: &dyn WinFlatRectInterface) -> bool {
        let fr = this.flat_rect();
        let w = this.win();
        let dc = w.draw_context_ref();
        // The Window data, read directly through its own getter.
        let a = WinInterface::get_area_to_draw_to(w);
        let Some(dc) = dc else {
            // The original dereferences the null draw context.
            return true;
        };
        if fr.outline_flags.get() & outline::NO_FILL == 0 {
            dc.set_color(this.get_fill_color_rgb());
            dc.fill(&a);
        }
        if fr.outline_flags.get() & !outline::NO_FILL == 0 {
            return true;
        }
        let (l, t, r, b) = (a.left, a.top, a.right, a.bottom.wrapping_sub(1));
        let c = fr.outline_colors.get();
        if fr.outline_flags.get() & outline::LEFT != 0 {
            dc.set_color(c[0]);
            dc.line(l, t, l, b);
        }
        let r = r.wrapping_sub(1);
        if fr.outline_flags.get() & outline::TOP != 0 {
            dc.set_color(c[1]);
            dc.line(l, t, r, t);
        }
        if fr.outline_flags.get() & outline::RIGHT != 0 {
            dc.set_color(c[2]);
            dc.line(r, t, r, b);
        }
        if fr.outline_flags.get() & outline::BOTTOM == 0 {
            return true;
        }
        dc.set_color(c[3]);
        dc.line(l, b, r, b);
        true
    }

    /// Only in Avenue (live play): [`on_paint`] is pure. Hashes everything it reads: the outline flags (which
    /// edges, no fill), the four edge colours and the fill colour (and the size mode, kept with them).
    pub fn paint_state(this: &dyn WinFlatRectInterface, h: &mut std::hash::DefaultHasher) -> bool {
        use std::hash::Hash;
        let fr = this.flat_rect();
        (fr.size_mode.get(), fr.outline_flags.get(), fr.outline_colors.get()).hash(h);
        this.get_fill_color_rgb().hash(h);
        true
    }

    /// Forwards a key-down as a message (type 5) carrying the key and flags to the notification target's `DoMessage`. There is no validity check; a missing target returns false.
    pub fn on_key_down(this: &dyn WinFlatRectInterface, key: u32, flags: u32) -> bool {
        forward_key(this, crate::message::msg::KEY_DOWN, key, flags)
    }

    /// Forwards a key-up as a message (type 6) carrying the key and flags, as `gz_on_key_down` does.
    pub fn on_key_up(this: &dyn WinFlatRectInterface, key: u32, flags: u32) -> bool {
        forward_key(this, crate::message::msg::KEY_UP, key, flags)
    }

    fn forward_key(this: &dyn WinFlatRectInterface, t: u32, key: u32, flags: u32) -> bool {
        let mut m = Message::new(t, u64::from(key), u64::from(flags), 0);
        match this.win().notification_target() {
            Some(nt) => nt.do_message(&mut m),
            None => false,
        }
    }

    /// Stores the low byte of the flags. When raised or sunken, the four edge colours are set from the bevel colours (raised: light, light, dark, dark; sunken: dark, dark, light, light) through the per-edge colour setter, and all four edge flags are set.
    pub fn set_outline_flags(this: &dyn WinFlatRectInterface, flags: i32) -> bool {
        let fr = this.flat_rect();
        fr.outline_flags.set(flags.trunc::<u8>());
        if (flags.trunc::<u8>()) & (outline::RAISED | outline::SUNKEN) == 0 {
            return true;
        }
        let mut dark = (0u8, 0u8, 0u8);
        let mut light = (255u8, 255u8, 255u8);
        if let Some(wcm) = services::wcm() {
            dark = wcm.default_color_rgb(COLOR_BEVEL_DARK);
            light = wcm.default_color_rgb(COLOR_BEVEL_LIGHT);
        }
        let f = fr.outline_flags.get();
        if f & outline::RAISED != 0 {
            this.set_outline_color_index(0, light.0, light.1, light.2);
            this.set_outline_color_index(1, light.0, light.1, light.2);
            this.set_outline_color_index(2, dark.0, dark.1, dark.2);
            this.set_outline_color_index(3, dark.0, dark.1, dark.2);
        } else if f & outline::SUNKEN != 0 {
            this.set_outline_color_index(0, dark.0, dark.1, dark.2);
            this.set_outline_color_index(1, dark.0, dark.1, dark.2);
            this.set_outline_color_index(2, light.0, light.1, light.2);
            this.set_outline_color_index(3, light.0, light.1, light.2);
        }
        fr.outline_flags.set(fr.outline_flags.get() | 0x0F);
        true
    }

    /// Returns the outline flags as an integer (the stored byte, zero-extended).
    pub fn get_outline_flags(this: &dyn WinFlatRectInterface) -> i32 {
        i32::from(this.flat_rect().outline_flags.get())
    }

    /// Returns whether the flag bit(s) in `mask` are set.
    pub fn get_outline_flag(this: &dyn WinFlatRectInterface, mask: i32) -> bool {
        i32::from(this.flat_rect().outline_flags.get()) & mask != 0
    }

    /// Sets all four edge colours from a native colour value, converting it to packed RGB through the graphics service first. With no graphics service present the colour becomes (0, 0, 0), as the fill-colour setter does in the core.
    pub fn set_outline_color_native(this: &dyn WinFlatRectInterface, native: u32) {
        let (r, g, b) = services::gs().map_or((0, 0, 0), |gs| gs.convert_native_value_to_rgb(native));
        this.set_outline_color_rgb(r, g, b);
    }

    /// Sets all four edges to the same packed colour from the given components.
    pub fn set_outline_color_rgb(this: &dyn WinFlatRectInterface, r: u8, g: u8, b: u8) {
        let v = crate::types::pack_rgb(r, g, b);
        this.flat_rect().outline_colors.set([v; 4]);
    }

    /// Does nothing without a graphics service. Otherwise converts each of the four native colours to packed RGB and stores them as the edge colours.
    pub fn set_outline_colors(this: &dyn WinFlatRectInterface, c0: u32, c1: u32, c2: u32, c3: u32) {
        let Some(gs) = services::gs() else { return };
        let fr = this.flat_rect();
        for (i, c) in [c0, c1, c2, c3].into_iter().enumerate() {
            let (r, g, b) = gs.convert_native_value_to_rgb(c);
            fr.set_color_slot(i, crate::types::pack_rgb(r, g, b));
        }
    }

    /// Converts each stored packed edge colour to a native value via the graphics service.
    pub fn get_outline_colors(this: &dyn WinFlatRectInterface) -> Option<[u32; 4]> {
        let gs = services::gs()?;
        let c = this.flat_rect().outline_colors.get();
        Some(
            c.map(|v| gs.convert_rgb_value_to_native((v >> 16).trunc::<u8>(), (v >> 8).trunc::<u8>(), v.trunc::<u8>())),
        )
    }

    /// Sets the colour of one edge (0 to 3: left, top, right, bottom). Other edge indices are ignored.
    pub fn set_outline_color_index(this: &dyn WinFlatRectInterface, edge: i32, r: u8, g: u8, b: u8) {
        if (edge.cast_unsigned()) <= 3 {
            this.flat_rect().set_color_slot(edge.wrap::<usize>(), crate::types::pack_rgb(r, g, b));
        }
    }

    /// Returns the colour of one edge (index 0 to 3) as (r, g, b), taken from bytes 2, 1 and 0 of the packed value.
    pub fn get_outline_color_index(this: &dyn WinFlatRectInterface, edge: i32) -> Option<(u8, u8, u8)> {
        if (edge.cast_unsigned()) > 3 {
            return None;
        }
        Some(crate::types::unpack_rgb(this.flat_rect().outline_colors.get()[edge.wrap::<usize>()]))
    }

    /// Sets the size mode, storing the low byte.
    pub fn set_size_mode(this: &dyn WinFlatRectInterface, mode: i32) -> bool {
        this.flat_rect().size_mode.set(mode.trunc::<u8>());
        true
    }

    /// Returns the size mode (the stored byte, zero-extended).
    pub fn get_size_mode(this: &dyn WinFlatRectInterface) -> i32 {
        i32::from(this.flat_rect().size_mode.get())
    }

    /// Adjusts the current area to fit the given rectangle according to the size mode, then applies it. Mode 0 succeeds without change. Modes 1, 2 and 6 keep the current area. Mode 3 sets right to the rectangle's right; mode 4 sets bottom to its bottom; mode 5 sets left and right to its left and right. Any other mode fails. Bottom and right are clamped to be at least top and left, and the result is applied through the area setter.
    pub fn auto_size(this: &dyn WinFlatRectInterface, r: &Rect) -> bool {
        let mode = this.flat_rect().size_mode.get();
        if mode == 0 {
            return true;
        }
        let mut a = this.get_area();
        match mode.wrapping_sub(1) {
            0 | 1 | 5 => {}
            2 => a.right = r.right,
            3 => a.bottom = r.bottom,
            4 => {
                a.left = r.left;
                a.right = r.right;
            }
            _ => return false,
        }
        if a.bottom < a.top {
            a.bottom = a.top;
        }
        if a.right < a.left {
            a.right = a.left;
        }
        this.set_area(a.left, a.top, a.right, a.bottom);
        true
    }
}

impl WinInterface for WinFlatRect {
    // Interface lookup, in the order the entries are compared. The window's own entries follow.
    crate::win_interface_ids! { WinFlatRect { dyn WinFlatRectInterface } }
    fn as_flat_rect_win(self: ::std::rc::Rc<Self>) -> Option<::std::rc::Rc<dyn WinFlatRectInterface>> {
        Some(self)
    }
    crate::impl_win_plumbing!(win);

    /// Delegates to the flat-rect message handler.
    fn do_message(&self, m: &mut Message) -> bool {
        base::do_message(self, m)
    }
    /// Delegates to the flat-rect paint handler.
    fn on_paint(&self) -> bool {
        base::on_paint(self)
    }
    /// Only in Avenue (live play): see [`base::paint_state`].
    fn paint_state(&self, h: &mut std::hash::DefaultHasher) -> bool {
        base::paint_state(self, h)
    }
    /// Delegates to the flat-rect key-down handler.
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        base::on_key_down(self, key, flags)
    }
    /// Delegates to the flat-rect key-up handler.
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        base::on_key_up(self, key, flags)
    }
    // The fill colour get and set overrides only call the Window versions, which are the WinInterface
    // defaults.
}

impl WinFlatRectInterface for WinFlatRect {
    fn flat_rect(&self) -> &WinFlatRect {
        self
    }
    fn as_flat_rect_dyn(&self) -> &dyn WinFlatRectInterface {
        self
    }
}

impl Drop for WinFlatRect {
    /// Shuts the window down while the flat-rect vtable is still in place, then drops the embedded window data.
    fn drop(&mut self) {
        win::base::shutdown(self);
    }
}

/// The interface lookup (WinFlatRectInterface): the window as the interface (WinFlatRect or a derived
/// class that declares the face with [`win_interface_ids!`](crate::win_interface_ids)).
pub fn as_flat_rect(w: &dyn WinInterface) -> Option<Rc<dyn WinFlatRectInterface>> {
    let this = w.win().this()?;
    crate::win::typed_face(&this, this.clone().as_flat_rect_win())
}

/// `CreateWinFlatRect`
// Registered as a class factory, whose signature returns an `Option`.
#[allow(
    clippy::unnecessary_wraps,
    reason = "used as a fn() -> Option<_> constructor value in a class table or factory"
)]
fn create() -> Option<WinObject> {
    Some(WinObject::Win(WinFlatRect::new()))
}

/// WinCOMDirector: AddCls(-1028675730, `CreateWinFlatRect`).
pub fn register() {
    com::add_cls(CLSID_GZWINFLATRECT, create);
    // sInterpretVocab: InterpretPropertiesWin* by the control IID.
    crate::script_props::register_interpreter(IID_IGZWINFLATRECT, interpret_properties);
}

/// Applies the flat-rect properties from a script, only when `pre` is set and the window answers the flat-rect interface ID. Each outline value ORs its bits into the outline flags. The outline flags setter is called even when the value is 0. Then the four edge colours given as '(r,g,b)' are applied.
pub fn interpret_properties(win: &WinRef, params: &[ScriptParam], pre: bool) {
    let Some(fr) = as_flat_rect(win.as_win()) else { return };
    if !pre {
        return;
    }
    let mut flags: u8 = 0;
    for v in script_props::get_property_u32_all(params, prop::OUTLINE) {
        flags |= match v {
            prop::OUTLINE_LEFT => 0x01,
            prop::OUTLINE_TOP => 0x02,
            prop::OUTLINE_RIGHT => 0x04,
            prop::OUTLINE_SUNKEN => 0x20,
            prop::OUTLINE_RAISED => 0x10,
            prop::OUTLINE_NO_FILL => 0x40,
            prop::OUTLINE_BOTTOM => 0x08,
            prop::OUTLINE_ALL => 0x0F,
            prop::OUTLINE_NO_TOP => 0x0D,
            prop::OUTLINE_NO_LEFT => 0x0E,
            _ => 0,
        };
    }
    fr.set_outline_flags(i32::from(flags));
    for (edge, id) in
        [prop::OUTLINE_COLOR_LEFT, prop::OUTLINE_COLOR_TOP, prop::OUTLINE_COLOR_RIGHT, prop::OUTLINE_COLOR_BOTTOM]
            .into_iter()
            .enumerate()
    {
        if let Some((r, g, b)) = script_props::get_property_color(params, id) {
            fr.set_outline_color_index(edge.trunc::<i32>(), r, g, b);
        }
    }
}
