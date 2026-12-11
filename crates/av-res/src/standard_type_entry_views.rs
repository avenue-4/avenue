//! The value editing views (each a window and a value edit view) implement the window trait (`impl WinInterface`) and the value edit view trait (`impl ISCValueEditView`).

use std::cell::Cell;

/// The own fields of cSCStandardTypeEntryView (after the Window, 0x150 B; sizeof 384).
pub struct StandardTypeEntryView {
    /// Fill colors of the constructor, as RGB: (0, 0, 0), (0, 0, 128) and (255, 255, 255).
    pub colors: [Cell<u32>; 3],
    pub property_id: Cell<u32>,
}

impl Default for StandardTypeEntryView {
    fn default() -> Self {
        Self::new()
    }
}

impl StandardTypeEntryView {
    /// Builds the view with a default window, the `value` variant passed to `with_base`, and property ID 0.
    /// The fill colors (black, navy and white) go through the base window's fill-color mapping. With no drawing buffer yet, that reduces to the graphics system's RGB-to-native conversion, or 0 when no graphics system is present.
    /// The caller builds the window separately (`Window::default()`), which does not depend on the graphics system at construction.
    pub fn new() -> Self {
        let color = |r: u8, g: u8, b: u8| -> u32 {
            av_win::services::gs().map_or(0, |gs| gs.convert_rgb_value_to_native(r, g, b))
        };
        let c0 = color(0, 0, 0);
        let c1 = color(0, 0, 128);
        let c2 = color(255, 255, 255);
        StandardTypeEntryView { colors: [Cell::new(c0), Cell::new(c1), Cell::new(c2)], property_id: Cell::new(0) }
    }

    /// Stores the property ID.
    pub fn set_property_id(&self, id: u32) {
        self.property_id.set(id);
    }

    /// Reads the property ID into the output.
    pub fn get_property_id(&self, out: &mut u32) {
        *out = self.property_id.get();
    }

    /// Empty: the additional view parameters are ignored.
    pub fn set_additional_view_parameters(&self, _params: &str) {}

    /// Adds a flat-rectangle background control covering the whole view, if the window factory can create one; otherwise does nothing.
    /// The rectangle is sized to the view and filled light grey (224, 224, 224), with flag 0x800 cleared.
    /// Its outline is black, with size mode 0 and outline flags 15. The graphics system lookup for the outline color is not checked for failure.
    /// The rectangle is then added as a child of the view and released. Returns nothing.
    pub fn add_background_fill_control(&self, this: &dyn WinInterface) {
        use av_win::controls::flat_rect::{self};
        let Some(obj) = av_win::com::get_class_object(flat_rect::CLSID_GZWINFLATRECT, flat_rect::IID_IGZWINFLATRECT)
        else {
            return;
        };
        let w = obj.as_win().expect("AsIGZWin of cGZWinFlatRect");
        let fr = flat_rect::as_flat_rect(&*w).expect("cIGZWinFlatRect");
        w.set_area(0, 0, this.get_w(), this.get_h());
        w.set_fill_color_rgb3(224, 224, 224);
        w.set_flag(FLAG_OFF, false);
        let gs = av_win::services::gs().expect("cIGZGraphicSystem (GetSystemService 0x73283c)");
        let black = gs.convert_rgb_value_to_native(0, 0, 0);
        drop(gs);
        fr.set_outline_color_native(black);
        fr.set_size_mode(0);
        fr.set_outline_flags(15);
        this.child_add(&w);
    }
}

// Default type views (text, spinner and combo) over the variant `value`. Each view is a window plus the value edit view and holds an `Rc<dyn VariantInterface>` as `value`, since the concrete variant type is not yet in the framework.
// Raw reads of the variant's data become the trait accessors of the same type (`RefSint64()`, `GetValUint32()`, ...), which give the same value when the type matches what the view expects.
// `GetValue`: each child is looked up by ID, its control is queried, read (text, spinner value or combo selection) and released. The logic is in `get_value_from`, which takes the child's read as a closure.
// Unlike the original game, `GetValue`'s array is allocated without initialization. An element whose child is missing or whose query fails keeps heap garbage there, while here it is 0.
// The original does not check the combo index (it reads out of bounds for -1). Here it is a `Vec` index, so an out-of-range index panics.

use std::cell::RefCell;
use std::ffi::{CString, c_char, c_int};
use std::rc::Rc;

use av_iface::*;
use av_win::controls::combo::{WinCombo, WinComboInterface, as_combo};
use av_win::controls::grid::{IID_IGZWINGRID, WinGrid, WinGridInterface, query_grid};
use av_win::controls::spinner::{WinSpinnerInterface, as_spinner};
use av_win::controls::text_edit::query_text_edit;
use av_win::flags::INITIALIZED;
use av_win::win::{WinInterface, WinRef, Window};
use framework::string::EngineString;

use crate::property_view::PropertyView;
use framework::cast::*;

/// The IDs of the child controls (the first one; element `i` of an array uses `id + i`).
pub const ID_STRING: u32 = 4_192_397_796; // -102569500 as a signed value
pub const ID_SINT64: u32 = 1225655194;
/// Uint32, Sint32 and Sint8 views share this ID.
pub const ID_INT_TEXT: u32 = 1512651012;
pub const ID_BOOL: u32 = 1740855911;
pub const ID_FLOAT32: u32 = 3_662_657_270; // -632310026 as a signed value
pub const ID_UINT32_SPINNER: u32 = 3_123_264_932; // -1171702364 as a signed value
pub const ID_UINT32_COMBO: u32 = 1187384767;
pub const ID_UINT8_COMBO: u32 = 3_351_464_730; // -943502566 as a signed value

/// The window flags that every Init turns off (0x800) and turns on (`0x1_0000`)
/// before creating the child windows.
const FLAG_OFF: u32 = 2048;
const FLAG_ON: u32 = 65536;

/// The bytes that `ToChar()` would give: the `std::string` up to the first NUL.
fn c_bytes(s: &[u8]) -> &[u8] {
    let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    &s[..n]
}

fn c_string(s: &[u8]) -> CString {
    CString::new(c_bytes(s)).expect("no NUL in c_bytes")
}

/// libc atol, a que o original importa.
fn c_atol(s: &[u8]) -> i64 {
    av_core::cstr::atol(s)
}

/// libc atof, a que o original importa.
fn c_atof(s: &[u8]) -> f64 {
    av_core::cstr::atof(s)
}

/// Parses a string as an unsigned integer. It is base 16 if it starts with `0x` or `0X`, or if an A-F/a-f letter appears before the first byte that is neither a digit nor a hex letter. Otherwise it is base 10, converted with `strtoul` semantics.
/// Duplicates the private helper in `property_view.rs`.
fn convert_to_uint_ptr_a(s: &[u8]) -> u64 {
    av_core::cstr::convert_to_uint_ptr(s)
}

/// The child edit field: `get_child_window_from_id`, the interface lookup (588913751),
/// reading its text and releasing the reference. None without the child or without the interface.
fn text_edit_text(this: &dyn WinInterface, id: u32) -> Option<Vec<u8>> {
    let w = this.get_child_window_from_id(id)?;
    let t = query_text_edit(&*w)?;
    Some(t.get_text_string().into_bytes())
}

/// O valor do spinner filho (a busca da interface 1630331075).
fn spinner_value(this: &dyn WinInterface, id: u32) -> Option<i32> {
    let w = this.get_child_window_from_id(id)?;
    let s = as_spinner(&*w)?;
    Some(s.get_value())
}

/// O item selecionado do combo filho (a busca da interface 1093461142).
fn combo_selection(this: &dyn WinInterface, id: u32) -> Option<i32> {
    let w = this.get_child_window_from_id(id)?;
    let c = as_combo(&*w)?;
    Some(c.get_selection())
}

/// `get_init_flag()` inline: the kInitialized bit of the Window's flags.
fn init_flag(this: &dyn WinInterface) -> bool {
    this.win().flags() & INITIALIZED != 0
}

/// `new VariantValue()`: the concrete VariantInterface is missing from the framework (the same seam as
/// `happiness_curve_entry_view.rs` and `property_view.rs`).
fn new_variant() -> Rc<dyn VariantInterface> {
    crate::property_view::new_variant()
}

/// Creates a line text input at (x, y) under the parent window, with the given ID, text and color. Implemented in `property_view.rs`; returns nothing.
fn create_line_input(x: i32, y: i32, parent: &dyn WinInterface, id: u32, text: &EngineString, color: u32) {
    crate::property_view::PropertyView::create_line_input(x, y, parent, id, text, color);
}
/// Creates a spinner at (x, y) under the parent window, with the given ID, min, max and initial value. Implemented in `property_view.rs`.
fn create_spinner(x: i32, y: i32, parent: &dyn WinInterface, id: u32, min: i32, max: i32, value: i32) {
    crate::property_view::PropertyView::create_spinner(x, y, parent, id, min, max, value);
}

/// The common start of every Init: clears the flag `FLAG_OFF` and sets the flag `FLAG_ON`, then
/// adds the background fill control.
fn init_prologue(this: &dyn WinInterface, base: &StandardTypeEntryView) {
    this.set_flag(FLAG_OFF, false);
    this.set_flag(FLAG_ON, true);
    base.add_background_fill_control(this);
}

/// Init for the numeric text views (Sint64, Uint32, Sint32, Sint8, Float32).
/// For a scalar value, shows the property value as text in a line input at (5, 5).
/// Otherwise, for each element (the count is re-read on each pass), creates a new variant holding that element, and puts its text in a line input at (5, y(i)) with ID `id + i`.
/// Then the base window's Init runs.
fn numeric_text_init(
    this: &dyn WinInterface,
    base: &StandardTypeEntryView,
    value: &dyn VariantInterface,
    scalar: u16,
    id: u32,
    y_of: impl Fn(u32) -> i32,
    set_elem: impl Fn(&dyn VariantInterface, &dyn VariantInterface, u32),
) -> bool {
    if init_flag(this) {
        return true;
    }
    init_prologue(this, base);
    let pid = base.property_id.get();
    let color = base.colors[0].get();
    let mut s = EngineString::new();
    if value.get_type().trunc::<u16>() == scalar {
        PropertyView::get_property_value_str(pid, value, &mut s);
        create_line_input(5, 5, this, id, &s, color);
    } else {
        let mut i = 0u32;
        while i < value.get_count() {
            let v = new_variant();
            set_elem(&*v, value, i);
            PropertyView::get_property_value_str(pid, &*v, &mut s);
            create_line_input(5, y_of(i), this, id.wrapping_add(i), &s, color);
            i += 1;
        }
    }
    av_win::win::base::init(this)
}

/// y do elemento `i` com o contador `int` (5, 25, 45...).
fn y_int(i: u32) -> i32 {
    5i32.wrapping_add(20i32.wrapping_mul(i.cast_signed()))
}

/// Element `i` of an array read from the variant; an array shorter than the index reads as 0.
fn elem<T: Copy + Default>(values: &[T], i: u32) -> T {
    values.get(i as usize).copied().unwrap_or_default()
}

macro_rules! entry_view {
    ($(#[$m:meta])* $name:ident { $($(#[$fm:meta])* $f:ident : $t:ty),* }) => {
        $(#[$m])*
        pub struct $name {
            pub win: Window,
            pub base: StandardTypeEntryView,
            /// O valor editado.
            pub value: Rc<dyn VariantInterface>,
            $($(#[$fm])* pub $f: $t,)*
        }

        impl $name {
            /// The own part of the ctor over an already built base (the fields of the derived one
            /// start empty).
            pub fn with_base(win: Window, base: StandardTypeEntryView, value: Rc<dyn VariantInterface>) -> Rc<Self> {
                av_win::win::finish_new($name { win, base, value, $($f: Default::default()),* })
            }

            /// Returns the view's own window.
            pub fn as_igzwin_view(&self) -> &dyn WinInterface {
                self
            }
        }

        impl WinInterface for $name {
            av_win::impl_win_plumbing!(win);

            fn init(&self) -> bool {
                self.init_view()
            }
        }

        impl Object for $name {
            // The interface lookup: the value edit interface returns the view itself; the window and unknown interfaces are handled by the base window. Reference counting is handled by the `Rc`.
            framework::interfaces! { $name {
                dyn ValueEditView,
                dyn Object,
                dyn WinInterface,
            } }
        }

        impl ValueEditView for $name {
            /// Returns the view's own window as an optional shared handle.
            fn as_igz_win(&self) -> Option<Rc<dyn WinInterface>> {
                self.win.this()
            }
            /// Sets the property ID.
            fn set_property_id(&self, id: u32) {
                self.base.set_property_id(id)
            }
            /// Reads the property ID.
            fn get_property_id(&self, id: &mut u32) {
                self.base.get_property_id(id)
            }
            /// The view's `SetValue` (its slot of the cISCValueEditView vtable).
            fn set_value(&self, v: &dyn VariantInterface) {
                $name::set_value(self, v)
            }
            /// The view's `GetValue` (its slot of the cISCValueEditView vtable); its result is not
            /// part of the interface's slot.
            fn get_value(&self, v: &dyn VariantInterface) {
                let _ = $name::get_value(self, v);
            }
            /// Empty: the parameters are ignored.
            fn set_additional_view_parameters(&self, params: &EngineString) {
                self.base.set_additional_view_parameters(params.as_str())
            }
        }
    };
}

// ---------------------------------------------------------------------------------------------
// cSCStringEntryView
// ---------------------------------------------------------------------------------------------

entry_view! {
    /// cSCStringEntryView.
    SCStringEntryView {}
}

impl SCStringEntryView {
    /// Init: reads the value as a string, regardless of its type, and shows it in a line input at (5, 5) with the string ID. Then the base window's Init runs.
    pub fn init_view(&self) -> bool {
        if init_flag(self) {
            return true;
        }
        init_prologue(self, &self.base);
        let mut s = EngineString::new();
        self.value.get_val_string(&mut s);
        create_line_input(5, 5, self, ID_STRING, &s, self.base.colors[0].get());
        av_win::win::base::init(self)
    }

    /// Replaces the stored value with a copy of `v`.
    pub fn set_value(&self, v: &dyn VariantInterface) {
        self.value.copy_from(v);
    }

    /// Writes the current value to `out` (see `get_value_from`).
    pub fn get_value(&self, out: &dyn VariantInterface) {
        self.get_value_from(out, &|id| text_edit_text(self, id));
    }

    /// Body of `GetValue`, given the child's text: when text is available it is stored as the string value. The value is then copied to `out`.
    pub fn get_value_from(&self, out: &dyn VariantInterface, text: &dyn Fn(u32) -> Option<Vec<u8>>) {
        if let Some(t) = text(ID_STRING) {
            self.value.set_val_string(&EngineString::from_str(&String::from_utf8_lossy(c_bytes(&t))));
        }
        out.copy_from(&*self.value);
    }
}

// Drop: only the base view's fields are released.

// ---------------------------------------------------------------------------------------------
// The numeric text views. GetValue: with the scalar type, the text of child `id` converted and
// SetValX; otherwise `new T[count]`, for each i < count (reread at each pass) the text of child
// `id + i` converted, then the array is stored back into the variant. At the end, `out = value`.
// ---------------------------------------------------------------------------------------------

/// The array loop common to the `GetValue` functions: one element per child control, `get_count()`
/// of them (the count is reread at each pass).
fn read_array<T: Copy + Default, R>(
    value: &dyn VariantInterface,
    id: u32,
    read: &dyn Fn(u32) -> Option<R>,
    conv: impl Fn(R) -> T,
) -> Vec<T> {
    let mut a = vec![T::default(); value.get_count() as usize];
    let mut i = 0u32;
    while i < value.get_count() {
        if let Some(r) = read(id.wrapping_add(i)) {
            a[i as usize] = conv(r);
        }
        i += 1;
    }
    a
}

entry_view! {
    /// cSCSint64TextEntryView.
    SCSint64TextEntryView {}
}

impl SCSint64TextEntryView {
    /// Init: scalar type 9 (SINT64). Each element is set as a signed 64-bit value.
    pub fn init_view(&self) -> bool {
        numeric_text_init(self, &self.base, &*self.value, 9, ID_SINT64, y_int, |v, src, i| {
            v.set_val_sint64(elem(&src.sint64_values(), i));
        })
    }

    /// Replaces the stored value with a copy of `v`.
    pub fn set_value(&self, v: &dyn VariantInterface) {
        self.value.copy_from(v);
    }

    /// Writes the current value to `out` (see `get_value_from`).
    pub fn get_value(&self, out: &dyn VariantInterface) {
        self.get_value_from(out, &|id| text_edit_text(self, id));
    }

    /// Body of `GetValue`: scalars are parsed with `atol`-style parsing, arrays with the 64-bit parser `Atoi64A`.
    pub fn get_value_from(&self, out: &dyn VariantInterface, text: &dyn Fn(u32) -> Option<Vec<u8>>) {
        if self.value.get_type().trunc::<u16>() == 9 {
            if let Some(t) = text(ID_SINT64) {
                self.value.set_val_sint64(c_atol(&t));
            }
        } else {
            let a = read_array(&*self.value, ID_SINT64, text, |t| framework::xglobal::atoi64(c_bytes(&t)));
            self.value.set_sint64_values(&a);
        }
        out.copy_from(&*self.value);
    }
}

// Drop: releases the fields.

entry_view! {
    /// cSCUint32TextEntryView.
    SCUint32TextEntryView {}
}

impl SCUint32TextEntryView {
    /// Init: scalar type 6 (UINT32). Each element is set as an unsigned 32-bit value.
    pub fn init_view(&self) -> bool {
        numeric_text_init(self, &self.base, &*self.value, 6, ID_INT_TEXT, y_int, |v, src, i| {
            v.set_val_uint32(elem(&src.uint32_values(), i));
        })
    }

    /// Replaces the stored value with a copy of `v`.
    pub fn set_value(&self, v: &dyn VariantInterface) {
        self.value.copy_from(v);
    }

    /// Writes the current value to `out` (see `get_value_from`).
    pub fn get_value(&self, out: &dyn VariantInterface) {
        self.get_value_from(out, &|id| text_edit_text(self, id));
    }

    /// Body of `GetValue`: both cases use the unsigned parser, keeping the low 32 bits.
    pub fn get_value_from(&self, out: &dyn VariantInterface, text: &dyn Fn(u32) -> Option<Vec<u8>>) {
        if self.value.get_type().trunc::<u16>() == 6 {
            if let Some(t) = text(ID_INT_TEXT) {
                self.value.set_val_uint32(convert_to_uint_ptr_a(&t).trunc::<u32>());
            }
        } else {
            let a = read_array(&*self.value, ID_INT_TEXT, text, |t| convert_to_uint_ptr_a(&t).trunc::<u32>());
            self.value.set_uint32_values(&a);
        }
        out.copy_from(&*self.value);
    }
}

// Drop: releases the fields.

entry_view! {
    /// cSCSint32TextEntryView.
    SCSint32TextEntryView {}
}

impl SCSint32TextEntryView {
    /// Init: scalar type 7 (SINT32). Each element is set as a signed 32-bit value.
    pub fn init_view(&self) -> bool {
        numeric_text_init(self, &self.base, &*self.value, 7, ID_INT_TEXT, y_int, |v, src, i| {
            v.set_val_sint32(elem(&src.sint32_values(), i));
        })
    }

    /// Replaces the stored value with a copy of `v`.
    pub fn set_value(&self, v: &dyn VariantInterface) {
        self.value.copy_from(v);
    }

    /// Writes the current value to `out` (see `get_value_from`).
    pub fn get_value(&self, out: &dyn VariantInterface) {
        self.get_value_from(out, &|id| text_edit_text(self, id));
    }

    /// Body of `GetValue`: scalars are parsed as signed (`atol`), while arrays use the unsigned parser, so `-5` becomes a truncated unsigned value. The asymmetry is preserved as is.
    pub fn get_value_from(&self, out: &dyn VariantInterface, text: &dyn Fn(u32) -> Option<Vec<u8>>) {
        if self.value.get_type().trunc::<u16>() == 7 {
            if let Some(t) = text(ID_INT_TEXT) {
                self.value.set_val_sint32(c_atol(&t).trunc::<i32>());
            }
        } else {
            let a = read_array(&*self.value, ID_INT_TEXT, text, |t| convert_to_uint_ptr_a(&t).trunc::<i32>());
            self.value.set_sint32_values(&a);
        }
        out.copy_from(&*self.value);
    }
}

// Drop: releases the fields.

entry_view! {
    /// cSCSint8TextEntryView.
    SCSint8TextEntryView {}
}

impl SCSint8TextEntryView {
    /// Init: scalar type 3 (SINT8). Each element is set as a signed 8-bit value.
    /// The y coordinate is a signed byte, so it wraps from 125 to -111 at the seventh element.
    pub fn init_view(&self) -> bool {
        numeric_text_init(
            self,
            &self.base,
            &*self.value,
            3,
            ID_INT_TEXT,
            |i| i32::from(y_int(i).trunc::<i8>()),
            |v, src, i| {
                v.set_val_sint8(elem(&src.sint8_values(), i));
            },
        )
    }

    /// Replaces the stored value with a copy of `v`.
    pub fn set_value(&self, v: &dyn VariantInterface) {
        self.value.copy_from(v);
    }

    pub fn get_value(&self, out: &dyn VariantInterface) {
        self.get_value_from(out, &|id| text_edit_text(self, id));
    }

    /// Body of `get_value`: for a scalar the text is parsed with `atol`; for an array it uses `ConvertToUintPtrA`. The low byte is kept in both cases.
    pub fn get_value_from(&self, out: &dyn VariantInterface, text: &dyn Fn(u32) -> Option<Vec<u8>>) {
        if self.value.get_type().trunc::<u16>() == 3 {
            if let Some(t) = text(ID_INT_TEXT) {
                self.value.set_val_sint8(c_atol(&t).trunc::<i8>());
            }
        } else {
            let a = read_array(&*self.value, ID_INT_TEXT, text, |t| {
                (convert_to_uint_ptr_a(&t).trunc::<u8>()).cast_signed()
            });
            self.value.set_sint8_values(&a);
        }
        out.copy_from(&*self.value);
    }
}

// Dropping the view drops its fields.

// ---------------------------------------------------------------------------------------------
// cSCUint8TextEntryView (sheet R2-O1-09b)
// ---------------------------------------------------------------------------------------------

entry_view! {
    /// cSCUint8TextEntryView.
    SCUint8TextEntryView {}
}

impl SCUint8TextEntryView {
    /// Scalar type 2 (UINT8); each element is set with `SetValUint8` from the byte at its element index.
    /// The counter is `unsigned int`, but y is an `unsigned char` advancing by 20 per element, so it wraps from 245 to 9 at the thirteenth element.
    pub fn init_view(&self) -> bool {
        numeric_text_init(
            self,
            &self.base,
            &*self.value,
            2,
            ID_INT_TEXT,
            |i| i32::from(y_int(i).trunc::<u8>()),
            |v, src, i| {
                v.set_val_uint8(elem(&src.uint8_values(), i));
            },
        )
    }

    /// Copies the given variant into the stored value.
    pub fn set_value(&self, v: &dyn VariantInterface) {
        self.value.copy_from(v);
    }

    pub fn get_value(&self, out: &dyn VariantInterface) {
        self.get_value_from(out, &|id| text_edit_text(self, id));
    }

    /// Body of `get_value`: `ConvertToUintPtrA` is used and the low byte kept in both cases (the scalar does not use atol). A scalar is written with `SetValUint8`; an array element with `RefUint8(array, n)`.
    pub fn get_value_from(&self, out: &dyn VariantInterface, text: &dyn Fn(u32) -> Option<Vec<u8>>) {
        if self.value.get_type().trunc::<u16>() == 2 {
            if let Some(t) = text(ID_INT_TEXT) {
                self.value.set_val_uint8(convert_to_uint_ptr_a(&t).trunc::<u8>());
            }
        } else {
            let a = read_array(&*self.value, ID_INT_TEXT, text, |t| convert_to_uint_ptr_a(&t).trunc::<u8>());
            self.value.set_uint8_values(&a);
        }
        out.copy_from(&*self.value);
    }
}

// Teardown only runs the base view's destructor; here that is the drop of the fields.

entry_view! {
    /// cSCFloat32TextEntryView.
    SCFloat32TextEntryView {}
}

impl SCFloat32TextEntryView {
    /// Scalar type 10 (FLOAT32); each element is set with `SetValFloat32`.
    pub fn init_view(&self) -> bool {
        numeric_text_init(self, &self.base, &*self.value, 10, ID_FLOAT32, y_int, |v, src, i| {
            v.set_val_float32(elem(&src.float32_values(), i));
        })
    }

    /// Copies the given variant into the stored value.
    pub fn set_value(&self, v: &dyn VariantInterface) {
        self.value.copy_from(v);
    }

    pub fn get_value(&self, out: &dyn VariantInterface) {
        self.get_value_from(out, &|id| text_edit_text(self, id));
    }

    /// Body of `get_value`: parses the text with `atof` and casts to `f32` in both cases.
    pub fn get_value_from(&self, out: &dyn VariantInterface, text: &dyn Fn(u32) -> Option<Vec<u8>>) {
        if self.value.get_type().trunc::<u16>() == 10 {
            if let Some(t) = text(ID_FLOAT32) {
                self.value.set_val_float32(c_atof(&t).to_f32_lossy());
            }
        } else {
            let a = read_array(&*self.value, ID_FLOAT32, text, |t| c_atof(&t).to_f32_lossy());
            self.value.set_float32_values(&a);
        }
        out.copy_from(&*self.value);
    }
}

// Dropping the view drops its fields.

// ---------------------------------------------------------------------------------------------
// cSCBoolTextEntryView
// ---------------------------------------------------------------------------------------------

entry_view! {
    /// cSCBoolTextEntryView.
    SCBoolTextEntryView {}
}

/// Sprintf("true") / Sprintf("false").
fn bool_text(b: bool) -> EngineString {
    EngineString::from_str(if b { "true" } else { "false" })
}

impl SCBoolTextEntryView {
    /// Scalar type 1 (BOOL); the text is "true" or "false" according to the byte value (not via `GetPropertyValueStr`), with one single-line input per element.
    pub fn init_view(&self) -> bool {
        if init_flag(self) {
            return true;
        }
        init_prologue(self, &self.base);
        let color = self.base.colors[0].get();
        if self.value.get_type().trunc::<u16>() == 1 {
            let s = bool_text(self.value.get_val_bool_2());
            create_line_input(5, 5, self, ID_BOOL, &s, color);
        } else {
            let mut i = 0u32;
            while i < self.value.get_count() {
                let s = bool_text(elem(&self.value.bool_values(), i));
                create_line_input(5, y_int(i), self, ID_BOOL.wrapping_add(i), &s, color);
                i += 1;
            }
        }
        av_win::win::base::init(self)
    }

    /// Left-trims spaces and tabs from the string itself; an empty string is false.
    /// The first alphabetic byte decides the result: it is true when `toupper(c) == 'T'`. Only ASCII letters count as alphabetic in the C locale; bytes >= 0x80 do not.
    /// If there is no alphabetic byte, the result is whether `ConvertToUintPtrA` is non-zero (64-bit).
    pub fn convert_to_bool(s: &mut Vec<u8>) -> bool {
        let n = s.iter().take_while(|&&c| c == b' ' || c == b'\t').count();
        s.drain(..n);
        if s.is_empty() {
            return false;
        }
        let c = s[0];
        if c < 0x80 && c.is_ascii_alphabetic() { c.eq_ignore_ascii_case(&b'T') } else { convert_to_uint_ptr_a(s) != 0 }
    }

    /// Copies the given variant into the stored value.
    pub fn set_value(&self, v: &dyn VariantInterface) {
        self.value.copy_from(v);
    }

    pub fn get_value(&self, out: &dyn VariantInterface) {
        self.get_value_from(out, &|id| text_edit_text(self, id));
    }

    /// Body of `get_value`: `convert_to_bool` is used in both cases. A scalar is written with `SetValBool`; an array element with `RefBool(array, n)`.
    pub fn get_value_from(&self, out: &dyn VariantInterface, text: &dyn Fn(u32) -> Option<Vec<u8>>) {
        if self.value.get_type().trunc::<u16>() == 1 {
            if let Some(mut t) = text(ID_BOOL) {
                self.value.set_val_bool(Self::convert_to_bool(&mut t));
            }
        } else {
            let a = read_array(&*self.value, ID_BOOL, text, |mut t| Self::convert_to_bool(&mut t));
            self.value.set_bool_values(&a);
        }
        out.copy_from(&*self.value);
    }
}

// Dropping the view drops its fields.

// ---------------------------------------------------------------------------------------------
// cSCUint32SpinnerEntryView
// ---------------------------------------------------------------------------------------------

entry_view! {
    /// cSCUint32SpinnerEntryView.
    SCUint32SpinnerEntryView {}
}

impl SCUint32SpinnerEntryView {
    /// Scalar type 6; one spinner per element, created with `createSpinner(5, y, this, id, 0, 255, value)`.
    pub fn init_view(&self) -> bool {
        if init_flag(self) {
            return true;
        }
        init_prologue(self, &self.base);
        if self.value.get_type().trunc::<u16>() == 6 {
            create_spinner(5, 5, self, ID_UINT32_SPINNER, 0, 255, self.value.get_val_uint32_2().cast_signed());
        } else {
            let mut i = 0u32;
            while i < self.value.get_count() {
                let v = elem(&self.value.uint32_values(), i).cast_signed();
                create_spinner(5, y_int(i), self, ID_UINT32_SPINNER.wrapping_add(i), 0, 255, v);
                i += 1;
            }
        }
        av_win::win::base::init(self)
    }

    /// Copies the given variant into the stored value.
    pub fn set_value(&self, v: &dyn VariantInterface) {
        self.value.copy_from(v);
    }

    /// Returns 0.
    pub fn get_value(&self, out: &dyn VariantInterface) -> u32 {
        self.get_value_from(out, &|id| spinner_value(self, id))
    }

    /// Body of `get_value`: reads the spinner's value through its getter, then writes it with `SetValUint32` for a scalar or `RefUint32(array, n)` for an array element.
    pub fn get_value_from(&self, out: &dyn VariantInterface, read: &dyn Fn(u32) -> Option<i32>) -> u32 {
        if self.value.get_type().trunc::<u16>() == 6 {
            if let Some(v) = read(ID_UINT32_SPINNER) {
                self.value.set_val_uint32(v.cast_unsigned());
            }
        } else {
            let a = read_array(&*self.value, ID_UINT32_SPINNER, read, i32::cast_unsigned);
            self.value.set_uint32_values(&a);
        }
        out.copy_from(&*self.value);
        0
    }
}

// Dropping the view drops its fields.

// ---------------------------------------------------------------------------------------------
// cSCUint32ComboBoxEntryView, cSCUint8ComboBoxEntryView
// ---------------------------------------------------------------------------------------------

entry_view! {
    /// cSCUint32ComboBoxEntryView (sizeof 408).
    SCUint32ComboBoxEntryView {
        /// A list of unsigned integers: the values of the property's map, in the order of the keys
        /// (the combo index is the index here).
        index_values: RefCell<Vec<u32>>
    }
}

/// The newly created combo: sets its id (`set_id`) and moves the window to position (5, y)
/// within its window (`as_igzwin`, requested twice) and releases the reference.
fn place_combo(c: &WinCombo, id: u32, y: i32) {
    if let Some(w) = c.as_igzwin() {
        w.set_id(id);
    }
    if let Some(w) = c.as_igzwin() {
        w.win_move_to(5, y);
    }
}

/// Common tail of combo-box creation: the combo's text edit (from `GetTextEdit`) gets `SetFontColor(0, ConvertRGBValueToNative(0, 0, 0))`, i.e. black text.
/// The graphics service is fetched through `GetFramework()->GetSystemService(...)` without a null check.
fn combo_text_edit_black(c: &WinCombo) {
    let te = c.get_text_edit().expect("GetTextEdit of cGZWinCombo");
    let gs = av_win::services::gs().expect("cIGZGraphicSystem (GetSystemService 0x73283c)");
    let black = gs.convert_rgb_value_to_native(0, 0, 0);
    drop(gs);
    query_text_edit(&*te).expect("cIGZWinTextEdit").set_font_color_idx(0, black);
}

impl SCUint32ComboBoxEntryView {
    /// Allocates the view (a 408-byte allocation), initialises the base entry view and an empty vector.
    /// Returns the value-edit-view subobject, here as an `Rc`.
    pub fn create() -> Rc<Self> {
        let base = StandardTypeEntryView::new();
        Self::with_base(Window::default(), base, new_variant())
    }

    /// Pushes each key of the property's value map (`GetPropertyValueMap(propertyID)`, a `map<unsigned, EngineString>`, in key order) onto the vector.
    /// The vector is not cleared first, so repeated calls append.
    pub fn populate_index_value(&self) {
        if let Some(m) = PropertyView::property_value_map_u32(self.base.property_id.get()) {
            self.index_values.borrow_mut().extend(m.keys().copied());
        }
    }

    /// Creates the combo box for the given value. A fresh temporary variant is made with `new_variant()`, and the work is done in [`Self::create_combo_box_with`].
    pub fn create_combo_box(&self, v: &dyn VariantInterface) -> Rc<WinCombo> {
        let tmp = new_variant();
        self.create_combo_box_with(v, &*tmp)
    }

    /// Body of `create_combo_box`, given the temporary variant: creates the combo box through `COM()` (returns false without one) and sets its area to (0, 0, window width, 18), non-editable.
    /// For each value (the size is re-read on every pass) it stores the value in the temporary with `SetValUint32` and appends its display string with `InsertString(-2)`. The selected index is the last one whose value equals the given variant's value.
    /// Then it adds the combo as a child of the window, sets its font colour and highlight colour from the colour set, sets the window's fill to (224, 224, 224), selects the chosen index with `SetSelection(index, false)`, and sets the text edit to black via [`combo_text_edit_black`].
    /// Returns the new combo box.
    pub fn create_combo_box_with(&self, v: &dyn VariantInterface, tmp: &dyn VariantInterface) -> Rc<WinCombo> {
        let c = WinCombo::new(true);
        let w = c.as_igzwin().expect("AsIGZWin of cGZWinCombo");
        w.set_area(0, 0, self.get_w(), 18);
        c.set_editable(false);
        let pid = self.base.property_id.get();
        let mut s = EngineString::new();
        let mut sel = 0u32;
        let mut i = 0usize;
        loop {
            let Some(&x) = self.index_values.borrow().get(i) else { break };
            tmp.set_val_uint32(x);
            if x == v.get_val_uint32_2() {
                sel = i.trunc::<u32>();
            }
            PropertyView::get_property_value_str(pid, tmp, &mut s);
            c.insert_string(s.as_str(), -2);
            i += 1;
        }
        self.child_add(&w);
        c.set_font_color(0, self.base.colors[0].get());
        w.set_fill_color_rgb3(224, 224, 224);
        c.set_highlight_color(self.base.colors[1].get());
        c.set_selection(sel.cast_signed(), false);
        combo_text_edit_black(&c);
        c
    }

    /// Populates the index values first.
    /// Scalar type 6: creates one combo box for the value with `ID_UINT32_COMBO` at (5, 5).
    /// Otherwise creates one per element, each with a new variant set via `SetValUint32`, id `ID + i`, and y advancing by 20 per element even when no combo box was created.
    pub fn init_view(&self) -> bool {
        if init_flag(self) {
            return true;
        }
        self.populate_index_value();
        init_prologue(self, &self.base);
        if self.value.get_type().trunc::<u16>() == 6 {
            place_combo(&self.create_combo_box(&*self.value), ID_UINT32_COMBO, 5);
        } else {
            let mut i = 0u32;
            while i < self.value.get_count() {
                let v = new_variant();
                v.set_val_uint32(elem(&self.value.uint32_values(), i));
                place_combo(&self.create_combo_box(&*v), ID_UINT32_COMBO.wrapping_add(i), y_int(i));
                i += 1;
            }
        }
        av_win::win::base::init(self)
    }

    /// Copies the given variant into the stored value.
    pub fn set_value(&self, v: &dyn VariantInterface) {
        self.value.copy_from(v);
    }

    pub fn get_value(&self, out: &dyn VariantInterface) {
        self.get_value_from(out, &|id| combo_selection(self, id));
    }

    /// Body of `get_value`: the value is the stored entry `vetor[GetSelection()]`.
    /// The array loop is a do-while with the count read beforehand, so a count of 0 still gives `RefUint32(arr, 0)`.
    pub fn get_value_from(&self, out: &dyn VariantInterface, read: &dyn Fn(u32) -> Option<i32>) {
        let at = |sel: i32| self.index_values.borrow()[i64::from(sel).wrap::<usize>()];
        if self.value.get_type().trunc::<u16>() == 6 {
            if let Some(sel) = read(ID_UINT32_COMBO) {
                self.value.set_val_uint32(at(sel));
            }
        } else {
            let a = read_array(&*self.value, ID_UINT32_COMBO, read, at);
            self.value.set_uint32_values(&a);
        }
        out.copy_from(&*self.value);
    }
}

// Dropping the view frees its vector and then the base view; here this is the drop of the fields.

entry_view! {
    /// cSCUint8ComboBoxEntryView (sizeof 408).
    SCUint8ComboBoxEntryView {
        /// Unsigned byte list: the keys of the property map.
        index_values: RefCell<Vec<u8>>
    }
}

impl SCUint8ComboBoxEntryView {
    /// Allocates the view (a 408-byte allocation), initialises the base entry view and an empty vector.
    pub fn create() -> Rc<Self> {
        let base = StandardTypeEntryView::new();
        Self::with_base(Window::default(), base, new_variant())
    }

    /// Same as the uint32 version, but over a `map<unsigned char, EngineString>`.
    pub fn populate_index_value(&self) {
        if let Some(m) = PropertyView::property_value_map_u8(self.base.property_id.get()) {
            self.index_values.borrow_mut().extend(m.keys().copied());
        }
    }

    /// Creates the combo box for the given value; the work is done in [`Self::create_combo_box_with`].
    pub fn create_combo_box(&self, v: &dyn VariantInterface) -> Rc<WinCombo> {
        let tmp = new_variant();
        self.create_combo_box_with(v, &*tmp)
    }

    /// Like the uint32 version, using `SetValUint8` and `GetValUint8`, but without the fill colour on the window, and with the tail steps in a different order: font colour, highlight colour, child add, then selection.
    /// The counter is a `u8`, so the element and chosen index are `i as u8`, and with 256 values the loop never ends.
    pub fn create_combo_box_with(&self, v: &dyn VariantInterface, tmp: &dyn VariantInterface) -> Rc<WinCombo> {
        let c = WinCombo::new(true);
        let w = c.as_igzwin().expect("AsIGZWin of cGZWinCombo");
        w.set_area(0, 0, self.get_w(), 18);
        c.set_editable(false);
        let pid = self.base.property_id.get();
        let mut s = EngineString::new();
        let mut sel = 0u8;
        if !self.index_values.borrow().is_empty() {
            let mut i = 0u8;
            loop {
                let x = self.index_values.borrow()[i as usize];
                tmp.set_val_uint8(x);
                if x == v.get_val_uint8_2() {
                    sel = i;
                }
                PropertyView::get_property_value_str(pid, tmp, &mut s);
                c.insert_string(s.as_str(), -2);
                let n = i.wrapping_add(1);
                if self.index_values.borrow().len() <= n as usize {
                    break;
                }
                i = n;
            }
        }
        c.set_font_color(0, self.base.colors[0].get());
        c.set_highlight_color(self.base.colors[1].get());
        self.child_add(&w);
        c.set_selection(i32::from(sel), false);
        combo_text_edit_black(&c);
        c
    }

    /// Like the uint32 version, with scalar type 2 and `SetValUint8`.
    /// The loop counter is a `u8`, so with more than 255 elements the loop never ends.
    pub fn init_view(&self) -> bool {
        if init_flag(self) {
            return true;
        }
        self.populate_index_value();
        init_prologue(self, &self.base);
        if self.value.get_type().trunc::<u16>() == 2 {
            place_combo(&self.create_combo_box(&*self.value), ID_UINT8_COMBO, 5);
        } else {
            let mut i = 0u8;
            let mut y = 5i32;
            while self.value.get_count() > u32::from(i) {
                let v = new_variant();
                v.set_val_uint8(elem(&self.value.uint8_values(), u32::from(i)));
                place_combo(&self.create_combo_box(&*v), ID_UINT8_COMBO.wrapping_add(u32::from(i)), y);
                y = y.wrapping_add(20);
                i = i.wrapping_add(1);
            }
        }
        av_win::win::base::init(self)
    }

    /// Copies the given variant into the stored value.
    pub fn set_value(&self, v: &dyn VariantInterface) {
        self.value.copy_from(v);
    }

    /// Writes the selected value into `out`; returns nothing, since the assignment's result has no meaning here.
    pub fn get_value(&self, out: &dyn VariantInterface) {
        self.get_value_from(out, &|id| combo_selection(self, id));
    }

    /// The value is `vector[GetSelection()]`. The loop is a do-while: the count is read beforehand, so a count of 0 still reads `RefUint8(arr, 0)`. The counter is an `unsigned char`: the ID is `id + i` and the index is `(u8)i`. With more than 255 elements the loop never ends. The count is reread on each pass and passed to `RefUint8`.
    pub fn get_value_from(&self, out: &dyn VariantInterface, read: &dyn Fn(u32) -> Option<i32>) {
        let at = |sel: i32| self.index_values.borrow()[i64::from(sel).wrap::<usize>()];
        if self.value.get_type().trunc::<u16>() == 2 {
            if let Some(sel) = read(ID_UINT8_COMBO) {
                self.value.set_val_uint8(at(sel));
            }
        } else {
            let count = self.value.get_count();
            let mut a = vec![0u8; count as usize];
            if count != 0 {
                let mut i = 0u8;
                loop {
                    if let Some(sel) = read(ID_UINT8_COMBO.wrapping_add(u32::from(i))) {
                        a[i as usize] = at(sel);
                    }
                    let n = self.value.get_count();
                    i = i.wrapping_add(1);
                    if n <= u32::from(i) {
                        break;
                    }
                }
            }
            self.value.set_uint8_values(&a);
        }
        out.copy_from(&*self.value);
    }
}

// Dropping the view frees its vector field; in Rust this is the automatic drop of the fields.

// ---------------------------------------------------------------------------------------------
// 16-column grid entry view (card R-O0-01)
// ---------------------------------------------------------------------------------------------
//
// A 16-column grid over an array of the variant of `value`: element `i` is in column `i % 16`,
// row `i / 16`; only the `count >> 4` complete rows appear. Types handled (`type - 0x8002 <= 8`,
// masks 21 and 42): 0x8002/0x8004/0x8006 unsigned ("%u"), 0x8003/0x8005/0x8007
// signed ("%d") and 0x800a float ("%.3g"). The others (scalars, 0x8008,
// 0x8009...) give an empty grid.
//
// The original reads the array pointer raw: here it is the pointer of RefUint8(), the
// same address for any array type.

/// O ID da grade filha (`SetID` em Init, `GetChildAs` em GetValue): -1442206989.
pub const ID_GRID: u32 = 2_852_760_307; // -1442206989 as a signed value

unsafe extern "C" {
    fn snprintf(buf: *mut c_char, n: usize, fmt: *const c_char, ...) -> c_int;
}

/// O argumento de [`rz_sprintf`].
enum SprintfArg {
    Int(i32),
    Double(f64),
}

/// Formats like libc `snprintf`. The formats used here (`%d`, `%u`, `%.3g`) are the standard printf ones; this is the same shortcut as in `property_view.rs`.
fn sprintf(fmt: &[u8], value_arg: &SprintfArg) -> Vec<u8> {
    let f = c_string(fmt);
    let mut buf = vec![0u8; 512];
    let p = buf.as_mut_ptr().cast::<c_char>();
    let len = buf.len();
    // SAFETY (each arm): `p`/`len` describe a valid writable buffer, `f` is a NUL-terminated C string, and the
    // argument type is the one the original passes.
    let n = match *value_arg {
        // SAFETY: see above (int argument).
        SprintfArg::Int(i) => unsafe { snprintf(p, len, f.as_ptr(), i as c_int) },
        // SAFETY: see above (double argument); the "C" locale keeps the decimal point '.' on every host.
        SprintfArg::Double(d) => unsafe { framework::string::c_locale::snprintf_f64(p, len, f.as_ptr(), d) },
    };
    buf.truncate((n.max(0).wrap::<usize>()).min(len - 1));
    buf
}

/// Os grupos do switch de tipo de Init/GetValue (`type + 0x7ffe <= 8`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum GridKind {
    /// 0x8002, 0x8004, 0x8006 (máscara 21)
    Unsigned,
    /// 0x8003, 0x8005, 0x8007 (máscara 42)
    Signed,
    /// 0x800a
    Float,
    None,
}

fn grid_kind(ty: u16) -> GridKind {
    let k = ty.wrapping_add(32766);
    if k > 8 {
        GridKind::None
    } else if (21u64 >> k) & 1 != 0 {
        GridKind::Unsigned
    } else if (42u64 >> k) & 1 != 0 {
        GridKind::Signed
    } else if k == 8 {
        GridKind::Float
    } else {
        GridKind::None
    }
}

entry_view! {
    SC16ColumnGridEntryView {}
}

impl SC16ColumnGridEntryView {
    /// Allocates the view (384 bytes) and returns it as an `Rc`, the value-edit view interface.
    pub fn create() -> Rc<Self> {
        let base = StandardTypeEntryView::new();
        Self::with_base(Window::default(), base, new_variant())
    }

    /// The texts of the cells written by `init_view`, in order (row by row, column 0..15): (column, row, text).
    /// Signed values: the array becomes a `Vec<i32>` of length `count & !15`, sign-extended from 8 and 16 bits, and formatted with `%d`. Unsigned values: the same, zero-extended, formatted with `%u`. Floats: formatted with `%.3g` from each element converted to `f64`, read directly.
    pub fn cell_texts(&self) -> Vec<(i32, i32, Vec<u8>)> {
        let ty = self.value.get_type().trunc::<u16>();
        let count = self.value.get_count();
        let rows = count >> 4;
        let n = (count & 0xffff_fff0) as usize;
        let floats = if grid_kind(ty) == GridKind::Float { self.value.float32_values() } else { Vec::new() };
        let mut out = Vec::new();
        let kind = grid_kind(ty);
        if kind == GridKind::None {
            return out;
        }
        let (fmt, vals): (&[u8], Vec<i32>) = match kind {
            GridKind::Float => (b"%.3g", Vec::new()),
            _ => (if kind == GridKind::Signed { b"%d" } else { b"%u" }, {
                // Each element is read from the array of the matching width; a short array reads as 0.
                let mut v = vec![0i32; n];
                let values: Vec<i32> = match ty {
                    0x8007 => self.value.sint32_values(),
                    0x8006 => self.value.uint32_values().into_iter().map(u32::cast_signed).collect(),
                    0x8003 => self.value.sint8_values().into_iter().map(i32::from).collect(),
                    0x8005 => self.value.sint16_values().into_iter().map(i32::from).collect(),
                    0x8002 => self.value.uint8_values().into_iter().map(i32::from).collect(),
                    0x8004 => self.value.uint16_values().into_iter().map(i32::from).collect(),
                    _ => Vec::new(),
                };
                for (e, x) in v.iter_mut().zip(values) {
                    *e = x;
                }
                v
            }),
        };
        for r in 0..rows {
            for c in 0..16u32 {
                let i = (r * 16 + c) as usize;
                let s = if kind == GridKind::Float {
                    let f = floats.get(i).copied().unwrap_or_default();
                    sprintf(fmt, &SprintfArg::Double(f64::from(f)))
                } else {
                    sprintf(fmt, &SprintfArg::Int(vals[i]))
                };
                out.push((c.cast_signed(), r.cast_signed(), s));
            }
        }
        out
    }

    /// Returns true at once if the init flag is already set. Otherwise it runs the common setup and creates a grid window; without a grid, only the plain window setup runs.
    /// Gives the window the ID `ID_GRID` and sets its area to a 5-pixel inset, ending 5 pixels from the right and 23 pixels from the bottom.
    /// With the graphic system, black, white and light gray (224, 224, 224) are converted to native colours.
    /// On the grid: flags 8, 16 and 1 are set; the default font colours are black for index 0 and white for index 1; grid lines are black; the background is gray.
    /// The default row height `h` is used for the header sizes. Column 0 gets the width parameters 16 and `h << 1`. Selection rules are 2 and 1.
    /// Each of the `count >> 4` rows gets a `%d` row heading; each of the 16 columns gets a `%d` column heading.
    /// Cells are filled from [`Self::cell_texts`]. Then the children are added and the base init runs.
    pub fn init_view(&self) -> bool {
        if init_flag(self) {
            return true;
        }
        init_prologue(self, &self.base);
        let count = self.value.get_count();
        let g = WinGrid::new();
        let w: WinRef = g.clone();
        w.set_id(ID_GRID);
        w.set_area(5, 5, self.get_w().wrapping_sub(5), self.get_h().wrapping_sub(23));
        let gs = av_win::services::gs().expect("cIGZGraphicSystem (GetSystemService 0x73283c)");
        let black = gs.convert_rgb_value_to_native(0, 0, 0);
        let white = gs.convert_rgb_value_to_native(255, 255, 255);
        let grey = gs.convert_rgb_value_to_native(224, 224, 224);
        g.set_grid_flag(8);
        g.set_grid_flag(16);
        g.set_grid_flag(1);
        g.set_default_font_color(black, 0);
        g.set_default_font_color(white, 1);
        g.set_grid_colors(black, black);
        g.set_background_color(grey);
        let h = g.get_default_row_height();
        g.set_header_sizes(h, h);
        g.set_column_width(0, 16, h << 1);
        g.set_selection_rules(2, 1);
        let rows = count >> 4;
        for r in 0..rows {
            let s = sprintf(b"%d", &SprintfArg::Int(r.cast_signed()));
            g.set_row_heading(r.cast_signed(), &String::from_utf8_lossy(&s));
        }
        for c in 0..16 {
            let s = sprintf(b"%d", &SprintfArg::Int(c));
            g.set_column_heading(c, &String::from_utf8_lossy(&s));
        }
        for (c, r, s) in self.cell_texts() {
            g.set_cell_text_value(c, r, Some(&s), 0, 1, true);
        }
        self.child_add(&w);
        drop(gs);
        av_win::win::base::init(self)
    }

    /// Copies the given variant into the stored value field.
    pub fn set_value(&self, v: &dyn VariantInterface) {
        self.value.copy_from(v);
    }

    /// Reads the cell values from the grid child window and writes them into `out`. Returns 0.
    pub fn get_value(&self, out: &dyn VariantInterface) -> u32 {
        let child = self.get_child_as(ID_GRID, IID_IGZWINGRID);
        let read = |c: i32, r: i32| -> Option<Vec<u8>> {
            // the original does not test the grid pointer.
            let w = child.as_ref().expect("GetChildAs(ID_GRID, cIGZWinGrid)");
            let g = query_grid(&**w).expect("cIGZWinGrid");
            g.get_cell_text_value(c, r).map(String::into_bytes)
        };
        self.get_value_from(out, &read)
    }

    /// `read` gives the text of cell (column, row); `None` counts as an empty string. For the `count >> 4` rows and 16 columns, the text is parsed by type: floats as `f32`, signed values as `i64` truncated to `i32`, unsigned values as a pointer-sized unsigned value truncated to `i32`.
    /// Signed and unsigned values are collected in a `Vec<i32>` of length `count & !15` and copied back: 32-bit values by whole-word copy, 8- and 16-bit values by the low byte or halfword. Finally the stored value is assigned into `out`.
    pub fn get_value_from(&self, out: &dyn VariantInterface, read: &dyn Fn(i32, i32) -> Option<Vec<u8>>) -> u32 {
        let ty = self.value.get_type().trunc::<u16>();
        let count = self.value.get_count();
        let rows = count >> 4;
        let kind = grid_kind(ty);
        let text = |c: i32, r: u32| read(c, r.cast_signed()).unwrap_or_default();
        match kind {
            GridKind::Float => {
                let mut a = self.value.float32_values();
                for r in 0..rows {
                    for c in 0..16 {
                        let f = framework::xglobal::parse_float_english(c_bytes(&text(c, r))).to_f32_lossy();
                        if let Some(e) = a.get_mut((r * 16) as usize + c.wrap::<usize>()) {
                            *e = f;
                        }
                    }
                }
                self.value.set_float32_values(&a);
            }
            GridKind::Signed | GridKind::Unsigned => {
                let n = (count & 0xffff_fff0) as usize;
                let mut v = vec![0i32; n];
                for r in 0..rows {
                    for c in 0..16 {
                        let t = text(c, r);
                        let x = if kind == GridKind::Signed {
                            framework::xglobal::atoi64(c_bytes(&t)).trunc::<i32>()
                        } else {
                            convert_to_uint_ptr_a(&t).trunc::<i32>()
                        };
                        v[(r * 16) as usize + c.wrap::<usize>()] = x;
                    }
                }
                // The array already has the element type of `ty`; each of the first `n` elements is overwritten.
                match ty {
                    0x8006 => {
                        let mut a = self.value.uint32_values();
                        a.iter_mut().zip(&v).for_each(|(e, &x)| *e = x.cast_unsigned());
                        self.value.set_uint32_values(&a);
                    }
                    0x8007 => {
                        let mut a = self.value.sint32_values();
                        a.iter_mut().zip(&v).for_each(|(e, &x)| *e = x);
                        self.value.set_sint32_values(&a);
                    }
                    0x8002 => {
                        let mut a = self.value.uint8_values();
                        a.iter_mut().zip(&v).for_each(|(e, &x)| *e = x.trunc::<u8>());
                        self.value.set_uint8_values(&a);
                    }
                    0x8003 => {
                        let mut a = self.value.sint8_values();
                        a.iter_mut().zip(&v).for_each(|(e, &x)| *e = x.trunc::<i8>());
                        self.value.set_sint8_values(&a);
                    }
                    0x8004 => {
                        let mut a = self.value.uint16_values();
                        a.iter_mut().zip(&v).for_each(|(e, &x)| *e = x.trunc::<u16>());
                        self.value.set_uint16_values(&a);
                    }
                    0x8005 => {
                        let mut a = self.value.sint16_values();
                        a.iter_mut().zip(&v).for_each(|(e, &x)| *e = x.trunc::<i16>());
                        self.value.set_sint16_values(&a);
                    }
                    _ => {}
                }
            }
            GridKind::None => {}
        }
        out.copy_from(&*self.value);
        0
    }
}

// Has no cleanup of its own: the base view's cleanup destroys the stored variant and the window. In the port, this is the Drop of the fields.
// The AddRef and Release of the value-edit view interface forward to the window's reference counting; in the port, this is the `Rc` of the view.
// Returns the view itself as the window interface: the `as_igzwin_view` of every view (macro `entry_view!`).
