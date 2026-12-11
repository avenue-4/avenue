//! The dialog that asks for a resource key: type and group as labels, the instance in a text edit plus a spinner, a name edit and the resulting file name.
//! Child controls are held as `WinRef` and cast to their interface where an interface slot is called.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::PersistResourceKey;
use av_lib::sl_buffer::SLBuffer;
use av_win::com;
use av_win::controls::btn::{WinBtnInterface, as_btn};
use av_win::controls::flat_rect::as_flat_rect;
use av_win::controls::grid::script::convert_to_uint_ptr_a;
use av_win::controls::spinner::WinSpinnerInterface;
use av_win::controls::text::query_text;
use av_win::controls::text_edit::query_text_edit;
use av_win::flags::INITIALIZED;
use av_win::ids;
use av_win::message::Message;
use av_win::services;
use av_win::win::{WinInterface, WinRef, Window, base, from_handle};
use framework::cast::*;
use framework::math::Rect;

/// `SetID` in Init (2047990766).
pub const WIN_ID: u32 = 0x7a12_25ee;
/// The spinner's ID (80293944).
pub const SPINNER_ID: u32 = 80293944;
/// The instance text edit's control ID, matched when handling messages.
pub const INSTANCE_EDIT_ID: u32 = 0xe83b_22ee;
/// The name text edit's ID (674976462).
pub const NAME_EDIT_ID: u32 = 674976462;
/// The OK / Cancel buttons (617164824 / 617164825).
pub const OK_BUTTON_ID: u32 = 617164824;
pub const CANCEL_BUTTON_ID: u32 = 617164825;
/// The buttons' image group (585025837).
pub const BUTTON_IMAGE_GROUP: u32 = 585025837;
/// WCM()->SystemFont(-929678244).
pub const LABEL_FONT_ID: i32 = -929678244;
/// `OnCommand` code for a button press (678582774).
pub const MSG_BUTTON_COMMAND: u32 = 678582774;
/// WinSpinnerInterface value-changed notification (1747482313).
pub const MSG_SPINNER_CHANGED: u32 = 1747482313;
/// The message forwarded to `MS()` (1128837393).
pub const MSG_FORWARDED: u32 = 1128837393;

/// cSCResKeyInputView.
pub struct ResKeyInputView {
    win: Window,
    /// A copy of the window's area that is drawn to, filled by `Paint`.
    paint_rect: Cell<Rect>,
    /// Set while the spinner is updated from code.
    in_update: Cell<bool>,
    /// The key (type, group, instance).
    key: Cell<PersistResourceKey>,
    /// A string holding the file name.
    file_name: RefCell<String>,
    /// The instance edit, a text edit window.
    instance_edit: RefCell<Option<WinRef>>,
    /// The name edit, a text edit window.
    name_edit: RefCell<Option<WinRef>>,
    /// The file name label, a text window.
    file_label: RefCell<Option<WinRef>>,
}

impl ResKeyInputView {
    /// Creates the dialog for the given resource key.
    pub fn new(key: &PersistResourceKey) -> Rc<Self> {
        let me: Rc<Self> = Rc::new(ResKeyInputView {
            win: Window::new(),
            paint_rect: Cell::new(Rect::new(0, 0, 0, 0)),
            in_update: Cell::new(false),
            key: Cell::new(*key),
            file_name: RefCell::new(String::new()),
            instance_edit: RefCell::new(None),
            name_edit: RefCell::new(None),
            file_label: RefCell::new(None),
        });
        let w: WinRef = me.clone();
        Window::attach(&w);
        me
    }

    pub fn key(&self) -> PersistResourceKey {
        self.key.get()
    }

    pub fn file_name(&self) -> String {
        self.file_name.borrow().clone()
    }

    /// Creates a button. The image is a buffer built from group and instance. Without an image the button is 26x16; with one, it takes the buffer and its area.
    pub fn create_button(&self, instance: u32, group: u32, id: u32) -> Option<WinRef> {
        let image = SLBuffer::from_ids(0, group, instance, 1, false);
        let wcm = services::wcm()?;
        match image.buffer.clone() {
            None => {
                let b = wcm.create_button_style(2, id, "", None, None, 0);
                if let Some(b) = &b {
                    b.set_size(26, 16);
                }
                b
            }
            Some(buf) => {
                // The window manager creates the button (type 2, empty caption) with the buffer and its area. The buffer is shared with the window system through a bridge that forwards the slots.
                let area = buf.get_buffer_area();
                let image: Rc<dyn av_win::draw::BufferInterface> = Rc::new(av_win::graphic_bind::GBuf(buf));
                wcm.create_button_style(2, id, "", Some(image), Some(&area), 0)
            }
        }
    }

    /// Creates a text label with flags 2 and 4 cleared, the system font, the given colour and caption, fit to the text, and a private buffer.
    pub fn create_label(&self, caption: &str, color: u32) -> Option<WinRef> {
        let w = com::get_class_object(ids::CLSID_GZWIN_TEXT, ids::IID_IGZWINTEXT)?.as_win()?;
        {
            let t = query_text(&*w)?;
            t.set_win_text_flag(2, false);
            t.set_win_text_flag(4, false);
            t.set_font(services::wcm().and_then(|m| m.system_font(LABEL_FONT_ID)));
            t.set_text_color_native(color);
            t.as_igz_win().set_caption(caption);
            t.fit_window_to_text(false, false);
            t.as_igz_win().set_flag(0x1_0000, true);
        }
        Some(w)
    }

    fn add_label(&self, caption: &str, color: u32) -> WinRef {
        let l = self.create_label(caption, color).expect("createLabel failed (the original dereferences it)");
        self.child_add(&l);
        l
    }

    fn text_edit(slot: &RefCell<Option<WinRef>>) -> WinRef {
        slot.borrow().clone().expect("null cIGZWinTextEdit (the original dereferences it)")
    }

    pub fn set_file_name(&self) {
        let edit = Self::text_edit(&self.name_edit);
        let te = query_text_edit(&*edit).expect("cIGZWinTextEdit");
        let text = if te.get_text_length() == 0 { None } else { Some(te.get_text()) };
        let name = file_name_for(text.as_deref(), self.key.get().instance_id);
        *self.file_name.borrow_mut() = name.clone();
        let label = self.file_label.borrow().clone().expect("null cIGZWinText (the original dereferences it)");
        query_text(&*label).expect("cIGZWinText").as_igz_win().set_caption(&name);
    }

    /// Asks the resource manager whether a key exists, via the `TestForKey` slot in `exemplar_cache::sp_rm_slots`.
    pub fn get_next_id(&self, id: u32) -> u32 {
        let rm = crate::exemplar_cache::sp_rm_slots().expect("SL::spRM");
        let k = self.key.get();
        get_next_id_with(k.type_id, k.group_id, k.instance_id, id, |key| rm.test_for_key(key))
    }

    fn set_spinner_value(&self, v: u32) {
        let spinner = self.get_child_window_from_id(SPINNER_ID).expect("spinner (the original dereferences it)");
        self.in_update.set(true);
        if spinner.query_interface(ids::IID_IGZWINSPINNER)
            && let Some(s) = av_win::controls::spinner::as_spinner(&*spinner)
        {
            s.set_value(v.cast_signed());
        }
        self.in_update.set(false);
    }

    pub fn do_spinner_change(&self, id: u32, value: u32) -> bool {
        if id != SPINNER_ID {
            return false;
        }
        if self.in_update.get() {
            return true;
        }
        let mut value = value;
        let next = self.get_next_id(value);
        let mut k = self.key.get();
        k.instance_id = next;
        self.key.set(k);
        if next != value {
            self.set_spinner_value(next);
            value = self.key.get().instance_id;
        }
        let edit = Self::text_edit(&self.instance_edit);
        {
            let te = query_text_edit(&*edit).expect("cIGZWinTextEdit");
            te.set_text_string(&format!("{}", value.cast_signed()), false);
            te.set_selection(0, te.get_text_length());
        }
        if let Some(wm) = self.get_window_manager() {
            wm.set_focus(Some(&edit));
        }
        self.set_file_name();
        false
    }

    /// Posts message 15 to this window, with parameter 0 for OK and 1 otherwise.
    pub fn do_button_press(&self, id: u32) -> bool {
        let cancel = match id {
            OK_BUTTON_ID => 0,
            CANCEL_BUTTON_ID => 1,
            _ => return false,
        };
        let wm = self.get_window_manager().expect("window manager");
        wm.win_msg_post(15, self.win.handle(), cancel)
    }

    fn shutdown_members(&self) {
        let e = self.instance_edit.borrow_mut().take();
        if let Some(e) = e {
            e.shutdown();
        }
        let e = self.name_edit.borrow_mut().take();
        if let Some(e) = e {
            e.shutdown();
        }
        let t = self.file_label.borrow_mut().take();
        if let Some(t) = t {
            t.shutdown();
        }
    }
}

/// Builds the file name: the instance as `%08x`, or, when a name is given, the name with every byte that is not an ASCII letter replaced by `_`, followed by `_%08x` of the instance.
pub fn file_name_for(text: Option<&[u8]>, instance: u32) -> String {
    match text {
        None => format!("{instance:08x}"),
        Some(t) => {
            let len = t.iter().position(|&b| b == 0).unwrap_or(t.len());
            let s: String =
                t[..len].iter().map(|&b| if (b & 0xdf).wrapping_sub(65) >= 26 { '_' } else { b as char }).collect();
            format!("{s}_{instance:08x}")
        }
    }
}

/// Searches for a free instance, starting from `id` clamped to 1..=32767 (0 becomes 32767, above 32767 becomes 1). It steps +1 when the current instance is at or below `id`, otherwise -1, wrapping 32767 to 0 and 0 to 32767, while the key exists.
pub fn get_next_id_with(
    type_id: u32,
    group_id: u32,
    instance: u32,
    id: u32,
    exists: impl Fn(&PersistResourceKey) -> bool,
) -> u32 {
    let step: i32 = if instance <= id { 1 } else { -1 };
    let clamped = if id <= 32767 { id.cast_signed() } else { 1 };
    let mut candidate = if id > 0 { clamped } else { 32767 };
    let mut key = PersistResourceKey { type_id, group_id, instance_id: candidate.cast_unsigned() };
    while exists(&key) {
        let next = candidate.wrapping_add(step);
        let wrapped = if next > 32767 { 0 } else { next };
        candidate = if next > 0 { wrapped } else { 32767 };
        key.instance_id = candidate.cast_unsigned();
    }
    key.instance_id
}

impl Drop for ResKeyInputView {
    /// Shuts the dialog down, then drops its members. Hiding the window and clearing its notification target need the `Rc`, which is no longer available here, so only the members are released.
    fn drop(&mut self) {
        self.shutdown_members();
    }
}

impl WinInterface for ResKeyInputView {
    av_win::impl_win_plumbing!(win);

    /// Interface queries are handled by the base window. Reference counting is handled by the `Rc`.
    fn query_interface(&self, iid: u32) -> bool {
        base::query_interface(iid)
    }

    fn do_message(&self, m: &mut Message) -> bool {
        let t = m.msg_type;
        if (t.cast_signed()) < MSG_FORWARDED.cast_signed() {
            if t == av_win::controls::text_edit::notify::CHANGED {
                let id = from_handle(m.p1).map(|w| w.get_id()).expect("text edit (the original dereferences it)");
                if id == INSTANCE_EDIT_ID {
                    let edit = Self::text_edit(&self.instance_edit);
                    let text = query_text_edit(&*edit).expect("cIGZWinTextEdit").get_text();
                    let mut k = self.key.get();
                    k.instance_id = convert_to_uint_ptr_a(&text).trunc::<u32>();
                    self.key.set(k);
                    self.set_spinner_value(k.instance_id);
                } else if id != NAME_EDIT_ID {
                    return true;
                }
                self.set_file_name();
                return true;
            }
        } else if t == MSG_SPINNER_CHANGED {
            return self.do_spinner_change(m.p1.trunc::<u32>(), m.p2.trunc::<u32>());
        }
        if t != MSG_FORWARDED {
            return base::do_message(self, m);
        }
        if let Some(ms) = services::ms() {
            ms.message_send(m);
        }
        true
    }

    fn init(&self) -> bool {
        let label_color = self.make_fill_color(0, 0, 0);
        let gray = self.make_fill_color(224, 224, 224);
        let outline = self.make_fill_color(0, 0, 0).trunc::<u16>();
        if self.get_flag(INITIALIZED) {
            return true;
        }
        self.set_id(WIN_ID);
        self.set_flag(0x800, false);
        self.set_flag(0x1_0000, true);
        self.set_fill_color_native(gray);
        if let Some(fr) =
            com::get_class_object(ids::CLSID_GZWIN_FLAT_RECT, ids::IID_IGZWINFLATRECT).and_then(|o| o.as_win())
        {
            fr.set_area(0, 0, self.get_w(), self.get_h());
            fr.set_fill_color_native(gray);
            fr.set_flag(0x800, false);
            if let Some(f) = as_flat_rect(&*fr) {
                f.set_outline_color_native(u32::from(outline));
                f.set_size_mode(0);
                f.set_outline_flags(15);
            }
            self.child_add(&fr);
        }
        self.paint_rect.set(self.win.area_to_draw_to());
        let w = self.get_w();
        let h = self.get_h();
        let ok = self.create_button(8193, BUTTON_IMAGE_GROUP, OK_BUTTON_ID).expect("CreateButton");
        let (iw, ih) = {
            let b = as_btn(&*ok).expect("cIGZWinBtn");
            (b.get_image_w(), b.get_image_h())
        };
        self.child_add(&ok);
        let x = w - 5 - iw;
        let y = h - 5 - ih;
        ok.win_move_to(x, y);
        let cancel = self.create_button(8199, BUTTON_IMAGE_GROUP, CANCEL_BUTTON_ID).expect("CreateButton");
        let iw2 = as_btn(&*cancel).expect("cIGZWinBtn").get_image_w();
        self.child_add(&cancel);
        cancel.win_move_to(x - 5 - iw2, y);

        let key = self.key.get();
        let l = self.add_label("Group:", label_color);
        l.win_move_to(60 - l.get_w(), 10);
        let l = self.add_label(&format!("0x{:08X}", key.group_id), label_color);
        l.win_move_to(60, 10);
        let h37 = l.get_h();
        let l = self.add_label("Type:", label_color);
        let y44 = h37 + 15;
        l.win_move_to(60 - l.get_w(), y44);
        let l = self.add_label(&format!("0x{:08X}", key.type_id), label_color);
        l.win_move_to(60, y44);
        let h49 = l.get_h();
        let l = self.add_label("Instance:", label_color);
        let y56 = h37 + h49 + 20;
        l.win_move_to(60 - l.get_w(), y56);

        let font = || services::wcm().and_then(|m| m.system_font(LABEL_FONT_ID));
        let mut x60 = 60;
        let need_instance = self.instance_edit.borrow().is_none();
        if need_instance
            && let Some(e) =
                com::get_class_object(ids::CLSID_GZWIN_TEXT_EDIT, ids::IID_IGZWINTEXTEDIT).and_then(|o| o.as_win())
        {
            *self.instance_edit.borrow_mut() = Some(e.clone());
            {
                let te = query_text_edit(&*e).expect("cIGZWinTextEdit");
                let ew = te.as_igz_win();
                ew.set_id(INSTANCE_EDIT_ID);
                ew.set_area(60, y56, 170, y56 + 18);
                te.set_edit_flag(1);
                te.set_edit_flag(512);
                te.set_edit_flag(2048);
                te.set_font(font());
                te.set_text_string(&format!("{}", self.key.get().instance_id.cast_signed()), false);
                te.set_selection(0, te.get_text_length());
            }
            self.child_add(&e);
            {
                let te = query_text_edit(&*e).expect("cIGZWinTextEdit");
                te.set_font_color_idx(0, label_color);
                te.set_font_color_idx(4, label_color);
            }
            if let Some(wm) = self.get_window_manager() {
                wm.set_focus(Some(&e));
            }
            x60 = 170;
        }
        if let Some(wcm) = services::wcm()
            && let Some(sp) = wcm.create_spinner(SPINNER_ID, 0, 1, 65535, 1, self.key.get().instance_id.cast_signed())
        {
            if let Some(s) = av_win::controls::spinner::as_spinner(&*sp) {
                s.set_spinner_flag(1, true);
                s.set_spinner_flag(2, true);
            }
            sp.set_fill_color_native(gray);
            sp.set_area(x60, y56, x60 + 60, y56 + 20);
            self.child_add(&sp);
        }
        let has_instance = self.instance_edit.borrow().is_some();
        let (mut y82, x83) = if has_instance { (y56 + 23, x60 - 110) } else { (y56, x60) };
        let l = self.add_label("Name:", label_color);
        l.win_move_to(x83 - l.get_w(), y82);
        let need_name = self.name_edit.borrow().is_none();
        if need_name
            && let Some(e) =
                com::get_class_object(ids::CLSID_GZWIN_TEXT_EDIT, ids::IID_IGZWINTEXTEDIT).and_then(|o| o.as_win())
        {
            *self.name_edit.borrow_mut() = Some(e.clone());
            {
                let te = query_text_edit(&*e).expect("cIGZWinTextEdit");
                let ew = te.as_igz_win();
                ew.set_id(NAME_EDIT_ID);
                ew.set_area(x83, y82, x83 + 110, y82 + 18);
                te.set_edit_flag(1);
                te.set_edit_flag(512);
                te.set_edit_flag(2048);
                te.set_font(font());
            }
            self.child_add(&e);
            query_text_edit(&*e).expect("cIGZWinTextEdit").set_font_color_idx(0, label_color);
            y82 += 23;
        }
        let l = self.add_label("File:", label_color);
        l.win_move_to(x83 - l.get_w(), y82);
        let f = self.create_label("00000000_something with a long name", label_color);
        *self.file_label.borrow_mut() = f.clone();
        let f = f.expect("createLabel failed (the original dereferences it)");
        self.child_add(&f);
        f.win_move_to(x83, y82);
        query_text(&*f).expect("cIGZWinText").as_igz_win().set_caption("");
        base::init(self)
    }

    /// Shuts down and releases the two edit controls and the label, then runs the base window shutdown. The edit controls are shut down through `WinInterface::shutdown`, as is the window's own shutdown.
    fn shutdown(&self) -> bool {
        self.hide_window();
        self.set_notification_target(None);
        self.shutdown_members();
        base::shutdown(self)
    }

    /// Paints by locking the drawing surface (flag 0x8001), filling it, and unlocking it.
    fn on_paint(&self) -> bool {
        if let Some(buf) = self.win.buffer_to_draw_to_ref()
            && buf.lock(0x8001)
        {
            buf.fill(0, &self.paint_rect.get(), None);
            buf.unlock(0x8001);
        }
        // Returns true, the base window's default.
        true
    }

    /// Sends message 5 to the target window on key down.
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        match self.get_notification_target() {
            Some(t) => self.send_msg5(
                &t,
                5,
                i64::from(key.cast_signed()).cast_unsigned(),
                i64::from(flags.cast_signed()).cast_unsigned(),
                0,
            ),
            None => false,
        }
    }

    /// Sends message 6 to the target window on key up.
    fn on_key_up(&self, key: u32, flags: u32) -> bool {
        match self.get_notification_target() {
            Some(t) => self.send_msg5(
                &t,
                6,
                i64::from(key.cast_signed()).cast_unsigned(),
                i64::from(flags.cast_signed()).cast_unsigned(),
                0,
            ),
            None => false,
        }
    }

    /// Returns true.
    fn on_mouse_down_l(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        true
    }

    fn on_command(&self, code: u32, button_id: u64) -> bool {
        if code != MSG_BUTTON_COMMAND {
            return false;
        }
        self.do_button_press(button_id.trunc::<u32>())
    }
}

#[cfg(test)]
mod tests_do_message;
