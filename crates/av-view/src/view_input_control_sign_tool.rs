//! Differences from the original design:
//! The view-input-control slots are inherent methods, and the message target is passed in as `target`.
//! The clipboard manager comes from `av_iface::prelude::ctx().service_any` as `dyn Any`. The message server is the registered `av_win::rz::MessageServer`.
//! The sound service has no trait here, so the sound in `OnMouseUpL` stays `todo!`.
//! Strings hold UTF-8 bytes. The sign text goes through `from_utf8_lossy` when a cut splits a character. The byte accumulator in `OnCharacter` is a `Vec<u8>` because it can hold a lone lead byte.
//! The occupant filter's base and macro are in `view_input_control_query.rs`.

use av_iface::msg::{self, MessageId};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ::av_lib::view_input_control::ViewInputControl;
use av_iface::sl;
use av_win::controls::text_edit::ClipboardManagerInterface;
use av_win::controls::text_edit::string_helpers::{
    get_follow_byte_count, get_glyph_count_from_string, get_previous_char_length, is_lead_byte,
};
use av_win::controls::value_support::{get_char_length, get_current_framework_code_page};

use av_iface::*;

use crate::view_input_control_query::{OCCUPANT_TYPE_PROP, OccupantFilter, occ_ref};

/// SignpostFilter (sizeof 0x18).
#[derive(Default)]
pub struct SignpostFilter {
    pub base: OccupantFilter,
}
::av_lib::occupant_filter_com!(SignpostFilter, base, into_rc);

// Dropping the filter needs no extra work.

impl OccupantFilterInterface for SignpostFilter {
    /// Includes only occupants that answer the signpost occupant interface (`0x4b44fbe2`).
    fn is_occupant_included(&self, occupant: Option<&Rc<dyn OccupantInterface>>) -> bool {
        let occ = occ_ref(occupant);
        if occ.get_type() != OCCUPANT_TYPE_PROP {
            return false;
        }
        occ.as_signpost_occupant().is_some()
    }
    framework::delegate! { to self.base;
        fn is_occupant_type_included(&self, occupant_type: u32) -> bool;
        fn is_property_holder_included(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>) -> bool;
    }
}

/// Sets the tool ID (low 32 bits) and cursor (high 32 bits) in one 64-bit write.
pub const SIGN_TOOL_ID: u32 = 0x8b4ce5a0;
pub const SIGN_TOOL_CURSOR_ID: u32 = 0x6b72fecf;
/// ClipboardManagerInterface: GetSystemService(0x27ebfffd, 0x07ec0010).
pub const CLIPBOARD_SERVICE: (u32, u32) = (0x27ebfffd, 0x07ec0010);
/// MessageServer: GetSystemService(0x64063387, 0xc1085722) e AddNotification(0x0be10a20).
pub const MESSAGE_SERVER_SERVICE: (u32, u32) = (0x64063387, 0xc1085722);
pub const SIGN_TOOL_NOTIFICATION: u32 = <msg::SignToolNotification as MessageId>::ID;
/// Sound effects go through the sound service using group `0xea451903`. `0x2c16da29` plays when creating a sign (mouse down) and when opening the edit (mouse up). `0x2c16da45` plays when picking up an existing sign (mouse down).
pub const SIGN_TOOL_SOUND: (u32, u32) = (0xea451903, 0x2c16da29);
pub const SIGN_TOOL_SOUND_PICK: u32 = 0x2c16da45;
/// `OnKeyDown` keys: Esc, 'V' (with Ctrl: `(modifiers & 7) == 2`) and Delete.
const KEY_ESCAPE: u32 = 27;
const KEY_V: u32 = 86;
const KEY_DELETE: u32 = 46;

fn play_sign_sound(ss: &dyn sl::SndSysInterface, id: u32) {
    sl::ss_post_event_data(ss, SIGN_TOOL_SOUND.0, id, 0, 0, 0);
}

/// Creates a new signpost occupant and returns it with one reference added.
fn new_signpost_occupant() -> Rc<dyn SignpostOccupantInterface> {
    let s = ::av_lib::signpost_occupant::SignpostOccupantObject::new();
    s.sign.add_ref();
    s as Rc<dyn SignpostOccupantInterface>
}

fn renderer() -> Option<Rc<dyn Render3DInterface>> {
    ctx().try_renderer()
}

use framework::cast::*;
use framework::x86::cvttss2si;

/// Converts a float to u64 following clang's conversion sequence. Values below 2^63 convert directly. Larger values are offset by 2^63, converted, and the top bit is set back. NaN takes the offset path.
fn f32_to_u64(v: f32) -> u64 {
    const TWO63: f32 = 9.223372e18;
    let cvt = |f: f32| -> i64 { if f.is_nan() || f >= TWO63 || f < -TWO63 { i64::MIN } else { f.trunc_sat::<i64>() } };
    if v < TWO63 { cvt(v).cast_unsigned() } else { (cvt(v - TWO63).cast_unsigned()) ^ 0x8000_0000_0000_0000 }
}

/// The message target stored in `target`, holding the tool weakly.
struct SignToolTarget(std::rc::Weak<ViewInputControlSignTool>);

impl av_win::rz::MessageTarget for SignToolTarget {
    /// Forwards the message to the tool's own handler.
    fn do_message(&self, msg: &mut av_win::message::Message) -> bool {
        self.0.upgrade().is_some_and(|t| t.do_message(msg))
    }
}

fn same_sign(a: Option<&Rc<dyn SignpostOccupantInterface>>, b: Option<&Rc<dyn SignpostOccupantInterface>>) -> bool {
    a.map(|r| Rc::as_ptr(r).cast::<u8>()) == b.map(|r| Rc::as_ptr(r).cast::<u8>())
}

/// ViewInputControlSignTool (sizeof 0xe8).
pub struct ViewInputControlSignTool {
    /// The shared base view-input-control data.
    pub base: ViewInputControl,
    /// Current mode: 0 for nothing, 1 or 2 for placing, 3 for editing.
    pub state: Cell<i32>,
    /// The selected sign, held as a shared reference.
    pub selection: RefCell<Option<Rc<dyn SignpostOccupantInterface>>>,
    /// The text of the sign, held as a string.
    pub text: RefCell<EngineString>,
    pub text_aux_80: Cell<i32>,
    /// The text from before the edit, held as a string.
    pub old_text: RefCell<EngineString>,
    pub old_text_aux_a8: Cell<i32>,
    /// The sign projected on the screen minus the click point (`OnMouseDownL`); added
    /// to the mouse while dragging (`OnMouseMove`).
    pub click_offset_x: Cell<i32>,
    pub click_offset_y: Cell<i32>,
    /// The framework's code page, set in Init.
    pub code_page: Cell<i32>,
    /// The bytes of a multibyte character still
    /// incomplete (`OnCharacter`).
    pub pending: RefCell<Vec<u8>>,
    pub field_d8: Cell<u64>,
    /// The clipboard manager, held as a shared reference.
    pub clipboard: RefCell<Option<Rc<dyn ClipboardManagerInterface>>>,
    /// The message target that Init registers with the message server; set by
    /// [`Self::new_rc`]. The server keeps a `Weak`.
    pub target: RefCell<Option<Rc<dyn av_win::rz::MessageTarget>>>,
}

impl Default for ViewInputControlSignTool {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewInputControlSignTool {
    /// Starts in state 0 with no selection, three empty strings, and no clipboard manager.
    pub fn new() -> Self {
        Self {
            base: ViewInputControl::new(),
            state: Cell::new(0),
            selection: RefCell::new(None),
            text: RefCell::new(EngineString::new()),
            text_aux_80: Cell::new(0),
            old_text: RefCell::new(EngineString::new()),
            old_text_aux_a8: Cell::new(0),
            click_offset_x: Cell::new(0),
            click_offset_y: Cell::new(0),
            code_page: Cell::new(0),
            pending: RefCell::new(Vec::new()),
            field_d8: Cell::new(0),
            clipboard: RefCell::new(None),
            target: RefCell::new(None),
        }
    }

    /// Releases the clipboard manager and the selection (without clearing the field), empties the strings, then drops the base.
    pub fn drop_d2(&self) {
        let o = self.clipboard.borrow_mut().take();
        drop(o);
        self.pending.borrow_mut().clear();
        *self.old_text.borrow_mut() = EngineString::new();
        *self.text.borrow_mut() = EngineString::new();
        let o = self.selection.borrow_mut().take();
        drop(o);
    }

    /// Sets the tool ID and cursor, takes the framework's code page, takes a reference to the clipboard manager, registers for notification `0x0be10a20` on the message server, turns on signs-and-labels display in the developer property, then runs the base init.
    pub fn init(&self) -> bool {
        if self.base.initialized.get() {
            return true;
        }
        self.base.id.set(SIGN_TOOL_ID);
        self.base.cursor_id.set(SIGN_TOOL_CURSOR_ID);
        self.code_page.set(get_current_framework_code_page());
        let cb = av_iface::prelude::ctx().try_clipboard_manager();
        let same = match (&*self.clipboard.borrow(), &cb) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = std::mem::replace(&mut *self.clipboard.borrow_mut(), cb);
            drop(old);
        }
        let ms = av_iface::prelude::ctx().try_ms_service();
        if let Some(ms) = ms {
            let t = self.target.borrow().clone().expect("this+0x40 (cIGZMessageTarget) placed by the owner");
            ms.add_notification(&t, SIGN_TOOL_NOTIFICATION);
        }
        ctx().prop_developer().show_signs_and_labels(true);
        self.base.init();
        true
    }

    /// A new `ViewInputControlSignTool` in an Rc, with `target` (the message target
    /// subobject) pointing back at it weakly (the v1 message server keeps a `Weak` of it).
    pub fn new_rc() -> Rc<Self> {
        let rc = Self::new().into_rc();
        let t: Rc<dyn av_win::rz::MessageTarget> = Rc::new(SignToolTarget(Rc::downgrade(&rc)));
        *rc.target.borrow_mut() = Some(t);
        rc
    }

    /// Handles only notification `0x0be10a20` while editing a sign. Marks the message handled and returns in its x and y fields the screen point above the sign's top centre. That point is the bounding box's centre x, its max y, and its centre z, projected to 2D viewport coordinates, with each coordinate converted from float to unsigned long. Always returns false.
    pub fn do_message(&self, m: &mut av_win::message::Message) -> bool {
        if m.msg_type != SIGN_TOOL_NOTIFICATION || self.state.get() != 3 {
            return false;
        }
        let Some(sel) = self.selection.borrow().clone() else { return false };
        m.p1 = 1;
        // Min starts at (1, 1, 1) and max at (0, 0, 0) before the bounding box call fills them.
        let mut mn = [1.0f32; 3];
        let mut mx = [0.0f32; 3];
        sel.as_occupant().expect("AsOccupant (the original does not test)").get_bounding_box(&mut mn, &mut mx);
        let mut p = [(mn[0] + mx[0]) * 0.5, mx[1], (mn[2] + mx[2]) * 0.5];
        av_iface::services::ctx().view_utility_statics().project_point_to_viewport_coordinates_2d(&mut p);
        m.p2 = f32_to_u64(p[0]);
        m.p3 = f32_to_u64(p[1]);
        false
    }

    /// Does nothing if the selection is unchanged. If the old sign has no text, it is removed from the city. Otherwise it is set non-dynamic. The reference is swapped: the new sign gains a reference, the old one is released, and the new one is set dynamic.
    pub fn set_selection(&self, p: Option<&Rc<dyn SignpostOccupantInterface>>) {
        let ptr = |o: Option<&Rc<dyn SignpostOccupantInterface>>| o.map(|r| Rc::as_ptr(r).cast::<u8>());
        let cur = self.selection.borrow().clone();
        if ptr(cur.as_ref()) == ptr(p) {
            return;
        }
        if let Some(c) = &cur {
            let mut t = EngineString::new();
            c.get_text(&mut t);
            if t.strlen() == 0 {
                let pm = ctx().prop_manager();
                pm.remove_prop_a(c.as_occupant().as_ref());
            } else {
                c.set_dynamic(false);
            }
        }
        let old = self.selection.borrow().clone();
        if ptr(old.as_ref()) != ptr(p) {
            *self.selection.borrow_mut() = p.cloned();
            drop(old);
        }
        drop(cur);
        if let Some(p) = p {
            p.set_dynamic(true);
        }
    }

    /// In state 2, reads the sign's text and plays the sound if the sound service exists. With no text, it enters editing. In state 1, it enters editing directly. Entering editing sets state 3, copies the sign's text into the edit buffer, turns edit mode on, and saves a copy of the text. Outside editing, the state returns to 0. Always returns true.
    pub fn on_mouse_up_l(&self, _x: i32, _y: i32, _k: u32) -> bool {
        let st = self.state.get();
        let edit = if st == 2 {
            let sel = self.selection.borrow().clone().expect("+0x50 selection plate (the original does not test)");
            let mut t = EngineString::new();
            sel.get_text(&mut t);
            let len = t.strlen();
            if let Some(ss) = ctx().try_ss() {
                play_sign_sound(&*ss, SIGN_TOOL_SOUND.1);
            }
            len == 0
        } else {
            st == 1
        };
        if edit {
            self.state.set(3);
            let sel = self.selection.borrow().clone().expect("+0x50 selection plate (the original does not test)");
            let mut t = EngineString::new();
            sel.get_text(&mut t);
            *self.text.borrow_mut() = t;
            sel.set_edit_mode(true);
            let c = EngineString::from_str(self.text.borrow().as_str());
            *self.old_text.borrow_mut() = c;
        }
        if self.state.get() == 3 {
            return true;
        }
        self.state.set(0);
        true
    }

    /// If the new text is non-empty and the buffer holds up to 32 glyphs, appends its characters one glyph at a time, skipping newlines, up to 33 glyphs or the end. Glyph length follows the code page. Then sets the sign's text to the buffer.
    pub fn append_text(&self, s: &EngineString) {
        self.append_text_bytes(s.as_str().as_bytes());
    }

    /// Does the work of appending over the string's raw bytes.
    fn append_text_bytes(&self, src: &[u8]) {
        let cp = self.code_page.get();
        let glyphs = {
            let t = self.text.borrow();
            let b = t.as_str().as_bytes();
            get_glyph_count_from_string(b, b.len().trunc::<u32>(), cp)
        };
        let n = src.len().trunc::<u32>();
        if n != 0 && glyphs <= 32 {
            let mut count = glyphs + 1;
            let mut at = 0u32;
            loop {
                let len = get_char_length(&src[at as usize..], n - at, cp);
                if src[at as usize] != b'\n' {
                    let end = ((at + len) as usize).min(src.len());
                    let piece = String::from_utf8_lossy(&src[at as usize..end]).into_owned();
                    self.text.borrow_mut().append(&piece);
                }
                at += len;
                if n <= at {
                    break;
                }
                let cont = count < 33;
                count += 1;
                if !cont {
                    break;
                }
            }
        }
        let sel = self.selection.borrow().clone().expect("+0x50 selection plate (the original does not test)");
        let mut t = EngineString::from_str(self.text.borrow().as_str());
        sel.set_text(&mut t);
    }
}

impl ViewInputControlSignTool {
    fn sel(&self) -> Rc<dyn SignpostOccupantInterface> {
        self.selection.borrow().clone().expect("+0x50 selection plate (the original does not test)")
    }

    /// If initialized: while editing, turns edit mode off and sets the sign dynamic. Clears the selection, releases the clipboard manager, removes the notification registration from the message server, and runs the base shutdown. Returns true.
    pub fn shutdown(&self) -> bool {
        if !self.base.initialized.get() {
            return true;
        }
        if self.state.get() == 3 {
            let sel = self.sel();
            sel.set_edit_mode(false);
            sel.set_dynamic(true);
        }
        self.set_selection(None);
        let cb = self.clipboard.borrow_mut().take();
        drop(cb);
        let ms = av_iface::prelude::ctx().try_ms_service();
        if let Some(ms) = ms
            && let Some(t) = self.target.borrow().clone()
        {
            ms.remove_notification(&t, SIGN_TOOL_NOTIFICATION);
        }
        self.base.shutdown();
        true
    }

    /// While editing, a click ends editing: state 0, edit mode off, sign set dynamic, returns true. With no renderer, returns true. Otherwise, picks the model under the cursor with a signpost filter. If it hits a model whose owner is a signpost occupant, enters state 1, selects that sign, stores the offset between the sign's projected screen position and the click in the drag offset, and plays the pick-up sound. The picked model is not released, which leaks it.
    /// On a miss, picks the terrain at the click position. If nothing is hit, returns false. Otherwise creates a new sign in the city at the higher of sea level and the altitude at its x and z, selects it, enters state 3, clears the two strings, sets its text to the edit buffer, turns edit mode on, and plays the create sound. The filter is released at the end. Returns true.
    pub fn on_mouse_down_l(&self, x: i32, y: i32, _k: u32) -> bool {
        if self.state.get() == 3 {
            self.state.set(0);
            let sel = self.sel();
            sel.set_edit_mode(false);
            sel.set_dynamic(true);
            return true;
        }
        let Some(r) = renderer() else { return true };
        let filter: Rc<dyn OccupantFilterInterface> = SignpostFilter::default().into_rc();
        let mut model: Option<Rc<dyn ModelInstanceInterface>> = None;
        if r.pick(x, y, Some(&filter), &mut model) {
            // The owner is fetched twice: once to test that it exists and once to query the interface.
            let owner = model.as_ref().filter(|m| m.get_owner().is_some()).and_then(|m| m.get_owner());
            if let Some(owner) = owner
                && let Some(s) = av_iface::handle_occupant(&owner).and_then(|o| o.as_signpost_occupant())
            {
                let cur = self.selection.borrow().clone();
                if !same_sign(cur.as_ref(), Some(&s)) || self.state.get() != 3 {
                    self.state.set(1);
                    self.set_selection(Some(&s));
                    let mut p = [0.0f32; 3];
                    s.as_occupant().expect("AsOccupant (the original does not test)").get_position(&mut p);
                    av_iface::services::ctx().view_utility_statics().project_point_to_viewport_coordinates_2d(&mut p);
                    self.click_offset_x.set(cvttss2si(p[0]).wrapping_sub(x));
                    self.click_offset_y.set(cvttss2si(p[1]).wrapping_sub(y));
                    if let Some(ss) = ctx().try_ss() {
                        play_sign_sound(&*ss, SIGN_TOOL_SOUND_PICK);
                    }
                }
                drop(s);
            }
            // The picked model is deliberately not released here.
            std::mem::forget(model);
        } else {
            let mut v = [0.0f32; 3];
            if !r.pick_terrain_screen(x, y, &mut v, false, true) {
                return false;
            }
            let s = new_signpost_occupant();
            let pm = ctx().prop_manager();
            pm.add_city_prop_occupant(s.as_occupant().as_ref());
            self.set_selection(Some(&s));
            let terrain = ctx().terrain();
            let alt = terrain.get_altitude(v[0], v[2]);
            let sea = terrain.get_sea_level();
            // Takes the higher of sea level and altitude. The altitude is used unless sea level is strictly greater, so NaN gives the altitude.
            v[1] = if sea > alt { sea } else { alt };
            s.as_occupant().expect("AsOccupant (the original does not test)").set_position(&v);
            self.state.set(3);
            *self.text.borrow_mut() = EngineString::new();
            *self.old_text.borrow_mut() = EngineString::new();
            let mut t = EngineString::from_str(self.text.borrow().as_str());
            s.set_text(&mut t);
            s.set_edit_mode(true);
            if let Some(ss) = ctx().try_ss() {
                play_sign_sound(&*ss, SIGN_TOOL_SOUND.1);
            }
            drop(s);
        }
        true
    }

    /// A press moved from state 1 switches to state 2. While dragging, with no renderer it returns true. Otherwise it picks the terrain at the cursor offset by `click_offset_x` and `click_offset_y`, and moves the sign there if it hits. In state 0, picks with a signpost filter regardless of the renderer. A miss clears the selection. A hit on a model selects its owner if that owner is a signpost occupant, and ignores other owners. The model is released. Returns true.
    pub fn on_mouse_move(&self, x: i32, y: i32, _k: u32) -> bool {
        let st = self.state.get();
        let drag = if st == 1 {
            if self.selection.borrow().is_some() {
                self.state.set(2);
                true
            } else {
                false
            }
        } else {
            st == 2
        };
        if drag {
            let Some(r) = renderer() else { return true };
            let mut v = [0.0f32; 3];
            let hit = r.pick_terrain_screen(
                self.click_offset_x.get().wrapping_add(x),
                self.click_offset_y.get().wrapping_add(y),
                &mut v,
                false,
                true,
            );
            if hit && let Some(sel) = self.selection.borrow().clone() {
                sel.as_occupant().expect("AsOccupant (the original does not test)").set_position(&v);
            }
        }
        if self.state.get() != 0 {
            return true;
        }
        let r = renderer().expect("SL::spRenderer (the original does not test)");
        let filter: Rc<dyn OccupantFilterInterface> = SignpostFilter::default().into_rc();
        let mut model: Option<Rc<dyn ModelInstanceInterface>> = None;
        if !r.pick(x, y, Some(&filter), &mut model) {
            self.set_selection(None);
        } else if let Some(m) = &model {
            // GetOwner twice: the test and the QI (as in OnMouseDownL).
            if let Some(owner) = m.get_owner().and_then(|_| m.get_owner()) {
                let s = av_iface::handle_occupant(&owner).and_then(|o| o.as_signpost_occupant());
                if let Some(s) = &s {
                    self.set_selection(Some(s));
                }
                drop(s);
            }
        }
        drop(model);
        true
    }

    /// Returns false outside editing. Multibyte code pages are those equal to 8 or above 99. Enter (13) ends editing: edit mode off, sign set dynamic, selection cleared, state 0. Other control characters from 0 to 31 do nothing. Backspace (8) does nothing without text. Otherwise it removes one byte, or one previous character in multibyte, and updates the sign's text. For other characters in multibyte, a lead byte with an empty accumulator stays in it. Otherwise the byte joins the accumulator and waits for the full sequence length (the lead byte's follow count plus one). When complete, the sequence is appended and the accumulator cleared. Returns true.
    pub fn on_character(&self, c: i8) -> bool {
        if self.state.get() != 3 {
            return false;
        }
        let cp = self.code_page.get();
        let mbcs = cp == 8 || cp > 99;
        match c {
            13 => {
                let sel = self.sel();
                sel.set_edit_mode(false);
                sel.set_dynamic(true);
                self.set_selection(None);
                self.state.set(0);
                true
            }
            8 => {
                let bytes = self.text.borrow().as_str().as_bytes().to_vec();
                let len = bytes.len().trunc::<i32>();
                if len <= 0 {
                    return true;
                }
                let new_len = if mbcs {
                    len - get_previous_char_length(&bytes, len.wrap::<usize>(), len.cast_unsigned(), cp).cast_signed()
                } else {
                    len - 1
                };
                let new_len = new_len.max(0).wrap::<usize>();
                let t = String::from_utf8_lossy(&bytes[..new_len.min(bytes.len())]).into_owned();
                *self.text.borrow_mut() = EngineString::from_str(&t);
                let sel = self.sel();
                let mut t = EngineString::from_str(self.text.borrow().as_str());
                sel.set_text(&mut t);
                true
            }
            0..=31 => true,
            _ => {
                if mbcs {
                    let empty = self.pending.borrow().is_empty();
                    if empty && is_lead_byte(c, cp) {
                        *self.pending.borrow_mut() = vec![c.cast_unsigned()];
                        return true;
                    }
                    self.pending.borrow_mut().push(c.cast_unsigned());
                    let (n, first) = {
                        let p = self.pending.borrow();
                        (p.len(), p[0].cast_signed())
                    };
                    if (n as u64) < u64::from(get_follow_byte_count(first, cp)) + 1 {
                        return true;
                    }
                } else {
                    *self.pending.borrow_mut() = vec![c.cast_unsigned()];
                }
                let p = self.pending.borrow().clone();
                self.append_text_bytes(&p);
                self.pending.borrow_mut().clear();
                true
            }
        }
    }

    /// While editing, Ctrl+V (key 86 with modifier bits `(mod & 7) == 2`) pastes the clipboard text with `append_text`. Other keys except Escape return true. Escape with a sign restores the sign's text and the edit buffer from the saved copy, and editing continues in the same state. Delete (46) with a sign takes a reference to its occupant, clears the selection, removes the sign from the city, and returns to state 0. Returns true. Everything else returns false.
    pub fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        if self.state.get() == 3 {
            if vkey != KEY_ESCAPE {
                if vkey != KEY_V || (modifiers & 7) != 2 {
                    return true;
                }
                let cb = self.clipboard.borrow().clone();
                if let Some(cb) = cb {
                    let mut out: Vec<u8> = Vec::new();
                    if cb.get_clipboard_text(&mut out, 0) {
                        self.append_text_bytes(&out);
                    }
                }
                return true;
            }
            if let Some(sel) = self.selection.borrow().clone() {
                let mut old = EngineString::from_str(self.old_text.borrow().as_str());
                sel.set_text(&mut old);
                let c = EngineString::from_str(self.old_text.borrow().as_str());
                *self.text.borrow_mut() = c;
            }
        }
        let Some(sel) = self.selection.borrow().clone() else { return false };
        if vkey != KEY_DELETE {
            return false;
        }
        let occ = sel.as_occupant();
        drop(sel);
        self.set_selection(None);
        let pm = ctx().prop_manager();
        pm.remove_prop_a(occ.as_ref());
        self.state.set(0);
        drop(occ);
        true
    }
}

impl Object for ViewInputControlSignTool {
    // The interface lookup and `AddRef` are inherited from the base tool.
    crate::com_macros::view_input_control_faces!(ViewInputControlSignTool);
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.base.add_ref(),
            // `Release` is inherited from the base tool.
            framework::refcount::Op::Release => {
                self.base.release_with(|| self.base.final_release_with(|| self.base.shutdown()))
            }
            framework::refcount::Op::Get => self.base.ref_count.get(),
        }
    }
}
crate::com_macros::view_input_control_into_rc!(ViewInputControlSignTool);

// ---- P-tools: the tool as a COM object (ViewInputControlInterface vtable) ----

/// ViewInputControlInterface of `ViewInputControlSignTool`: the class's own overrides, the rest from ViewInputControl.
impl ::av_iface::ViewInputControlInterface for ViewInputControlSignTool {
    fn init(&self) -> bool {
        ViewInputControlSignTool::init(self)
    }
    fn shutdown(&self) -> bool {
        ViewInputControlSignTool::shutdown(self)
    }
    fn get_id(&self) -> u32 {
        ::av_iface::ViewInputControlInterface::get_id(&self.base)
    }
    fn set_id(&self, id: u32) {
        ::av_iface::ViewInputControlInterface::set_id(&self.base, id);
    }
    fn get_cursor(&self) -> Option<::std::rc::Rc<dyn ::av_iface::CursorInterface>> {
        ::av_iface::ViewInputControlInterface::get_cursor(&self.base)
    }
    fn set_cursor(&self, cursor: Option<&::std::rc::Rc<dyn ::av_iface::CursorInterface>>) {
        ::av_iface::ViewInputControlInterface::set_cursor(&self.base, cursor);
    }
    fn set_cursor_by_id(&self, cursor_by_id: u32) {
        ::av_iface::ViewInputControlInterface::set_cursor_by_id(&self.base, cursor_by_id);
    }
    fn set_window(&self, win: Option<&::std::rc::Rc<dyn ::av_iface::WinInterface>>) {
        ::av_iface::ViewInputControlInterface::set_window(&self.base, win);
    }
    fn is_self_scrolling_view(&self) -> bool {
        ::av_iface::ViewInputControlInterface::is_self_scrolling_view(&self.base)
    }
    fn should_stack(&self) -> bool {
        ::av_iface::ViewInputControlInterface::should_stack(&self.base)
    }
    fn on_character(&self, character: i8) -> bool {
        ViewInputControlSignTool::on_character(self, character)
    }
    fn on_key_down(&self, vkey: u32, modifiers: u32) -> bool {
        ViewInputControlSignTool::on_key_down(self, vkey, modifiers)
    }
    fn on_key_up(&self, key_code: u32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_key_up(&self.base, key_code, modifiers)
    }
    fn on_mouse_down_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlSignTool::on_mouse_down_l(self, x, y, modifiers)
    }
    fn on_mouse_down_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_down_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_up_l(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlSignTool::on_mouse_up_l(self, x, y, modifiers)
    }
    fn on_mouse_up_r(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_up_r(&self.base, x, y, modifiers)
    }
    fn on_mouse_move(&self, x: i32, y: i32, modifiers: u32) -> bool {
        ViewInputControlSignTool::on_mouse_move(self, x, y, modifiers)
    }
    fn on_mouse_wheel(&self, x: i32, y: i32, modifiers: u32, wheel_delta: i32) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_wheel(&self.base, x, y, modifiers, wheel_delta)
    }
    fn on_mouse_exit(&self) -> bool {
        ::av_iface::ViewInputControlInterface::on_mouse_exit(&self.base)
    }
    fn activate(&self) {
        ::av_iface::ViewInputControlInterface::activate(&self.base);
    }
    fn deactivate(&self) {
        ::av_iface::ViewInputControlInterface::deactivate(&self.base);
    }
    fn am_capturing(&self) -> bool {
        ::av_iface::ViewInputControlInterface::am_capturing(&self.base)
    }
}
