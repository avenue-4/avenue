//! Edit-value dialog: shows the editor for a property's value, the help text, and the Okay / Cancel buttons, plus Add Value / Remove Value for variable-size lists.
//! The editor is held as `Rc`, not a raw pointer. The reference is released after `ChildAdd`, and the parent window keeps the editor alive.
//! Add Value / Remove Value build the new array in a `Vec` that lives until the end of the function, because the local variant only borrows it. The data come from the variant's `Ref*()` getter, which returns the data pointer for an array variant.

use std::cell::RefCell;
use std::rc::Rc;

use av_iface::*;
use av_win::controls::text::query_text;
use av_win::flags::INITIALIZED;
use av_win::win::{WinInterface, WinRef, Window, base};
use framework::string::EngineString;

use crate::property_view::{PropertyView, new_variant};
use av_win::draw::FontInterface;
use framework::cast::*;

/// Makes a label window from its text, an id and an optional font.
pub type CreateLabelFn = fn(&EngineString, u32, Option<Rc<dyn FontInterface>>) -> Option<WinRef>;
/// Finds the value editor view for a property type, its current value and an id.
pub type ValueEditorFn = fn(u32, Option<&dyn VariantInterface>, u32) -> Option<Rc<dyn ValueEditView>>;

/// Property-view helpers that `init` and `do_button_press` call: button creation, label creation, value-editor lookup, help-text lookup, and the variable-length-array check.
/// Test seam: tests replace these five helpers with fakes.
#[derive(Clone, Copy)]
pub struct PropertyViewStatics {
    pub create_button: fn(u32, u32, u32, &EngineString) -> Option<WinRef>,
    pub create_label: CreateLabelFn,
    pub get_value_editor: ValueEditorFn,
    pub help_text: fn(u32) -> Option<Vec<u8>>,
    pub is_variable_length_array: fn(u32) -> bool,
}

impl PropertyViewStatics {
    /// Os de cSCPropertyView.
    pub const REAL: PropertyViewStatics = PropertyViewStatics {
        create_button: PropertyView::create_button,
        create_label: PropertyView::create_label,
        get_value_editor: PropertyView::get_value_editor,
        help_text: PropertyView::help_text,
        is_variable_length_array: PropertyView::is_variable_length_array,
    };
}

#[cfg(test)]
thread_local! {
    static STATICS: std::cell::Cell<PropertyViewStatics> = const { std::cell::Cell::new(PropertyViewStatics::REAL) };
}

/// cSCPropertyView's statics the dialog calls (the unit tests' stand-ins under test).
fn statics() -> PropertyViewStatics {
    #[cfg(test)]
    return STATICS.with(std::cell::Cell::get);
    #[cfg(not(test))]
    PropertyViewStatics::REAL
}

/// The `OnCommand` code of a button (678582774).
pub const MSG_BUTTON_COMMAND: u32 = 678_582_774;
/// The group of the buttons' images (585025837).
pub const BUTTON_IMAGE_GROUP: u32 = 585_025_837;
/// The buttons' IDs: Okay, Cancel, Add Value, Remove Value.
pub const OK_ID: u32 = 650_185_275;
pub const CANCEL_ID: u32 = 650_185_276;
pub const ADD_VALUE_ID: u32 = 667_101_860;
/// Command id of the Remove Value button, -943510871 as a signed 32-bit value.
pub const REMOVE_VALUE_ID: u32 = 0xc7c3_2aa9;
/// O IID pedido ao `GetValueEditor` (113639291): cISCValueEditView.
pub const IID_VALUE_EDIT_VIEW: u32 = 113_639_291;
/// Tipo de mensagem que fecha o diálogo (`WinMsgPost`, slot 9 do window manager).
const MSG_CLOSE: u32 = 15;

/// cSCEditValueDlg.
pub struct EditValueDlg {
    win: Window,
    /// Reference to the property. The count is added in the constructor and released in the
    /// destructor.
    property: Rc<dyn PropertyInterface>,
    /// The view used to edit the value.
    editor: RefCell<Option<Rc<dyn ValueEditView>>>,
}

impl EditValueDlg {
    /// Creates the dialog for a property. The window base is initialised, the editor starts as `None`, and the property is held through a reference-counted `Rc`.
    pub fn new(property: Rc<dyn PropertyInterface>) -> Rc<Self> {
        let me = Rc::new(EditValueDlg { win: Window::new(), property, editor: RefCell::new(None) });
        let w: WinRef = me.clone();
        Window::attach(&w);
        me
    }

    pub fn editor(&self) -> Option<Rc<dyn ValueEditView>> {
        self.editor.borrow().clone()
    }

    /// Creates the button, puts it at (x, y) and adds it; returns its width (`GetW`, slot 41).
    fn add_button(&self, instance: u32, id: u32, caption: &str, right: i32, y: Option<i32>) -> (i32, i32, i32) {
        let b = (statics().create_button)(instance, BUTTON_IMAGE_GROUP, id, &EngineString::from_str(caption))
            .expect("createButton (the original dereferences it)");
        let h = b.get_h();
        let w = b.get_w();
        let y = y.unwrap_or(self.get_h() - 5 - h);
        let x = right - w;
        b.win_move_to(x, y);
        self.child_add(&b);
        (x, y, w)
    }

    /// Handles a button press identified by its command id.
    pub fn do_button_press(&self, id: u32) -> bool {
        match id {
            OK_ID => {
                let editor = self.editor();
                let ok = match editor {
                    None => false,
                    Some(ed) => {
                        let v = new_variant();
                        ed.get_value(&*v);
                        self.property.set_property_value(&*v);
                        true
                    }
                };
                let wm = self.get_window_manager().expect("GetWindowManager (the original dereferences it)");
                wm.win_msg_post(MSG_CLOSE, self.win.handle(), u64::from(ok))
            }
            CANCEL_ID => {
                let wm = self.get_window_manager().expect("GetWindowManager (the original dereferences it)");
                wm.win_msg_post(MSG_CLOSE, self.win.handle(), 0)
            }
            ADD_VALUE_ID | REMOVE_VALUE_ID => {
                let Some(ed) = self.editor() else { return true };
                let cur = new_variant();
                ed.get_value(&*cur);
                let count = cur.get_count();
                if id == REMOVE_VALUE_ID && count < 2 {
                    return true;
                }
                let next = new_variant();
                // Add: count + 1, o novo elemento zerado; Remove: os count - 1 primeiros.
                let n = if id == ADD_VALUE_ID { count + 1 } else { count - 1 };
                let _keep = ref_resized(&*cur, &*next, count, n);
                self.replace_editor(&*ed, &*next);
                true
            }
            _ => true,
        }
    }

    /// The common end of Add/Remove Value: keeps the editor's area (GetL/T/R/B, slots 43..46), removes the
    /// window (`ChildRemove`, slot 15), asks for a new editor with the new variant, puts it in the same area and
    /// adds it.
    fn replace_editor(&self, old: &dyn ValueEditView, value: &dyn VariantInterface) {
        let w = old.as_igz_win().expect("AsIGZWin");
        let (l, t, r, b) = (w.get_l(), w.get_t(), w.get_r(), w.get_b());
        self.child_remove(&w);
        let ed = (statics().get_value_editor)(self.property.get_property_id(), Some(value), IID_VALUE_EDIT_VIEW)
            .expect("GetValueEditor (the original dereferences the +0x158)");
        *self.editor.borrow_mut() = Some(ed.clone());
        let w = ed.as_igz_win().expect("AsIGZWin");
        w.set_area(l, t, r, b);
        self.child_add(&w);
    }
}

/// The `switch ((type & 0x7fff) - 1)` of doButtonPress: copies the `min(count, n)` first elements of
/// `cur` into an array of `n` (the rest zeroed) and does `next.Ref<T>(array, n)`. Types 8 and 9
/// (64 bits) and those outside 1..10 do nothing. Returns the array, which must live as long as `next`.
/// The array [`ref_resized`] hands the next variant, kept alive while it is used (one variant per
/// element type of the switch).
#[allow(dead_code, reason = "the value is held alive while the resized copy is in use")]
enum ResizedArray {
    Bool(Vec<bool>),
    U8(Vec<u8>),
    I8(Vec<i8>),
    U16(Vec<u16>),
    I16(Vec<i16>),
    U32(Vec<u32>),
    I32(Vec<i32>),
    F32(Vec<f32>),
}

fn ref_resized(cur: &dyn VariantInterface, next: &dyn VariantInterface, count: u32, n: u32) -> Option<ResizedArray> {
    fn copy<T: Copy + Default + 'static>(src: &[T], count: u32, n: u32) -> Vec<T> {
        let mut v = vec![T::default(); n as usize];
        let k = (count.min(n) as usize).min(src.len());
        v[..k].copy_from_slice(&src[..k]);
        v
    }
    let t = cur.get_type() & 0x7fff;
    match t {
        1 => {
            let v = copy(&cur.bool_values(), count, n);
            next.set_bool_values(&v);
            Some(ResizedArray::Bool(v))
        }
        2 => {
            let v = copy(&cur.uint8_values(), count, n);
            next.set_uint8_values(&v);
            Some(ResizedArray::U8(v))
        }
        3 => {
            let v = copy(&cur.sint8_values(), count, n);
            next.set_sint8_values(&v);
            Some(ResizedArray::I8(v))
        }
        4 => {
            let v = copy(&cur.uint16_values(), count, n);
            next.set_uint16_values(&v);
            Some(ResizedArray::U16(v))
        }
        5 => {
            let v = copy(&cur.sint16_values(), count, n);
            next.set_sint16_values(&v);
            Some(ResizedArray::I16(v))
        }
        6 => {
            let v = copy(&cur.uint32_values(), count, n);
            next.set_uint32_values(&v);
            Some(ResizedArray::U32(v))
        }
        7 => {
            let v = copy(&cur.sint32_values(), count, n);
            next.set_sint32_values(&v);
            Some(ResizedArray::I32(v))
        }
        10 => {
            let v = copy(&cur.float32_values(), count, n);
            next.set_float32_values(&v);
            Some(ResizedArray::F32(v))
        }
        _ => None,
    }
}

/// Releases the property reference (the `Rc` is dropped with the dialog) and then the window base.
impl Drop for EditValueDlg {
    fn drop(&mut self) {}
}

impl WinInterface for EditValueDlg {
    av_win::impl_win_plumbing!(win);

    fn query_interface(&self, iid: u32) -> bool {
        base::query_interface(iid)
    }

    /// Paints the dialog. If the buffer lock (`0x8001`) is granted, fills the area to draw with 0 and unlocks the buffer. The base window paint runs next, paints nothing, and returns true.
    fn on_paint(&self) -> bool {
        if let Some(buf) = self.win.buffer_to_draw_to_ref()
            && buf.lock(0x8001)
        {
            buf.fill(0, &self.win.area_to_draw_to(), None);
            buf.unlock(0x8001);
        }
        true
    }

    /// Initialises the dialog once; later calls return true immediately.
    /// Clears flag `0x800` and sets flag `0x1_0000`. Okay and Cancel sit in the bottom-right corner with a 5 px margin. For a variable-size list, Add Value and Remove Value sit to their left.
    /// The help text spans from (5, top of the buttons) to the left edge of the last button and down to H - 5, with text flag 4. The editor gets a copy of the property's value, placed from (5, 5) to (W - 5, top of the buttons). Then the base window init runs.
    fn init(&self) -> bool {
        if self.get_flag(INITIALIZED) {
            return true;
        }
        self.set_flag(0x800, false);
        self.set_flag(0x1_0000, true);
        let w = self.get_w();
        let (x, y, _) = self.add_button(8193, OK_ID, "Okay", w - 5, None);
        let (mut x, _, _) = self.add_button(8199, CANCEL_ID, "Cancel", x - 5, Some(y));
        let id = self.property.get_property_id();
        if (statics().is_variable_length_array)(id) {
            let (x2, _, _) = self.add_button(8208, ADD_VALUE_ID, "Add Value", x - 5, Some(y));
            let (x3, _, _) = self.add_button(8209, REMOVE_VALUE_ID, "Remove Value", x2 - 5, Some(y));
            x = x3;
        }
        let help = EngineString::from_str(&String::from_utf8_lossy(&(statics().help_text)(id).unwrap_or_default()));
        let black = self.make_fill_color(0, 0, 0);
        let label = (statics().create_label)(&help, black, None).expect("createLabel (the original dereferences it)");
        label.set_area(5, y, x, self.get_h() - 5);
        query_text(&*label).expect("cIGZWinText").set_win_text_flag(4, true);
        self.child_add(&label);
        let value = new_variant();
        // Uses the non-const get_property_value_mut(), like the original.
        value.copy_from(&*self.property.get_property_value_mut());
        if let Some(ed) = (statics().get_value_editor)(id, Some(&*value), IID_VALUE_EDIT_VIEW) {
            *self.editor.borrow_mut() = Some(ed.clone());
            let ew = ed.as_igz_win().expect("AsIGZWin");
            ew.set_area(5, 5, self.get_w() - 5, y);
            self.child_add(&ew);
        }
        base::init(self)
    }

    /// Forwards only the button code to `do_button_press`.
    fn on_command(&self, code: u32, button_id: u64) -> bool {
        if code != MSG_BUTTON_COMMAND {
            return false;
        }
        self.do_button_press(button_id.trunc::<u32>())
    }
}
