//! The cheat entry box: a dialog with a text edit whose messages it filters, two sound IDs (zeroed on construction) and its position in the shared history.

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_win::controls::gen_dlg::{self, WinGenDlg, WinGenDlgInterface};
use av_win::controls::text_edit::query_text_edit;
use av_win::message::Message;
use av_win::win::{WinInterface, WinMessageFilter, WinRef, Window};
use framework::cast::*;
use framework::math::Rect;

/// The message filter interface, obtained via the interface lookup.
pub const IID_IGZWINMESSAGEFILTER: u32 = 0xc6ae_7085;
/// The text edit's "enter" message `DoMessage` handles (`cmpl $-0x64eb6e2b`).
// const initialiser: `as` is the only conversion available in a const context.
#[allow(clippy::cast_sign_loss)]
pub const MSG_TEXT_EDIT_ENTER: u32 = -1693101355i32 as u32;
/// `WinMsgPost` type that closes the dialog (wparam this, lparam 1 after a cheat).
pub const MSG_CLOSE: u32 = 15;
/// Flags that Init sets on the text edit.
pub const EDIT_FLAGS: u32 = 6081;
/// `WCM()->SystemFont` id Init uses.
pub const FONT_ID: i32 = 1754676300;
/// Interface ID for creating `PlaySound` sound events.
pub const SND_EVENT_IID: u32 = 1532115876;

thread_local! {
    /// Shared history of entered cheat codes, a string vector that starts empty and is dropped at exit.
    static HISTORY: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn history_len() -> usize {
    HISTORY.with(|h| h.borrow().len())
}

fn history_get(i: usize) -> Option<String> {
    HISTORY.with(|h| h.borrow().get(i).cloned())
}

fn history_push(s: String) -> usize {
    HISTORY.with(|h| {
        let mut h = h.borrow_mut();
        h.push(s);
        h.len()
    })
}

/// Calls into the SL globals (`SL::spCCM` and `SL::spCommandServer` are `dyn Any` holding the
/// trait objects) and `DoPopupStringListMenu` (another module's).
mod seams {
    use av_iface::prelude::ctx;
    use framework::cast::*;
    use std::rc::Rc;

    /// `SL::spView3DWin`.
    pub fn view3d_win() -> Option<av_win::win::WinRef> {
        ctx().try_view3d_win()
    }
    /// Asks the app whether the debug/cheat popup is allowed.
    /// The original does not check the app handle before asking.
    pub fn app_allows_popup() -> bool {
        ctx().sc4().get_debug_functionality_enabled()
    }
    fn ccm() -> Rc<dyn av_iface::sl::CheatCodeManagerInterface> {
        (ctx().ccm()) as _
    }
    /// Asks the cheat code manager for the list of all cheat strings, twice: first with a null
    /// array and count 0 to get the number, then into a newly allocated array of that size.
    /// The names are the first `count` entries (the array is never freed in the original).
    pub fn ccm_cheat_names() -> Vec<String> {
        let ccm = ccm();
        let mut n = 0u32;
        n = ccm.get_list_of_all_cheat_strings(None, &mut n);
        let mut v = Vec::with_capacity(n as usize);
        ccm.get_list_of_all_cheat_strings(Some(&mut v), &mut n);
        v.truncate(n as usize);
        v
    }
    /// Asks the cheat code manager to process the text as a default cheat code, storing the
    /// resulting id in a local that starts at 0. The result is not tested.
    pub fn ccm_match(text: &str) -> u32 {
        let mut id = 0u32;
        ccm().do_default_cheat_code_processing(text, &mut id);
        id
    }
    /// Runs the text as a command through the command server, passing its byte length and no
    /// extra argument. The original does not check the command server before calling it.
    pub fn command_server_execute(text: &[u8]) -> i32 {
        let cs = ctx().command_server();
        cs.execute_command(&String::from_utf8_lossy(text), text.len().trunc::<u32>(), None)
    }
    /// Shows a popup string-list menu at a position and copies the chosen string back.
    /// The caller compares the int result as unsigned.
    pub fn do_popup_string_list_menu(
        parent: Option<&av_win::win::WinRef>,
        x: i32,
        y: i32,
        items: &[String],
        out: &mut String,
        flags: u32,
    ) -> u32 {
        let v: Vec<framework::EngineString> = items.iter().map(|s| framework::EngineString::from_str(s)).collect();
        let mut o = framework::EngineString::new();
        let r = ::av_lib::utility::do_popup_string_list_menu(parent, x, y, &v, Some(&mut o), flags);
        *out = o.as_str().to_string();
        r.cast_unsigned()
    }
}

/// Offers a submitted line to the mod that registered its first word as a cheat. True when a mod took it; with no
/// mod loaded this is one flag test.
pub(crate) fn mod_cheat(text: &str) -> bool {
    av_mods::site::active()
        && av_mods::site::with_session(|mods, world, out| mods.cheat_code(world, text, out)) == Some(true)
}

/// Runs one submitted line: a mod's cheat is consumed, any other line goes to `game`. False when nothing knows it.
fn submit(text: &str, game: impl FnOnce(&str) -> bool) -> bool {
    mod_cheat(text) || game(text)
}

/// The game's own handling of a line: a registered cheat code, else a command of the command server (whose result 2
/// means it does not know the line).
fn game_cheat(text: &str) -> bool {
    seams::ccm_match(text) != 0 || seams::command_server_execute(text.as_bytes()) != 2
}

pub struct CheatCodeEntryDialog {
    me: Weak<CheatCodeEntryDialog>,
    /// The generic window dialog base, with the window as its first part and the dialog
    /// interface further in.
    pub dlg: WinGenDlg,
    /// The text edit window made by `AddTextEdit`.
    text_edit: RefCell<Option<WinRef>>,
    /// The sound IDs played by `PlaySoundA`, at index 0 and index 1.
    sound_ids: Cell<[u32; 2]>,
    /// Current position in the cheat code history.
    history_index: Cell<i32>,
}

impl CheatCodeEntryDialog {
    /// Creates the dialog with no parent, zeroing its text edit and sound fields and setting the history position to the history length.
    pub fn new() -> Rc<CheatCodeEntryDialog> {
        let rc = Rc::new_cyclic(|me| CheatCodeEntryDialog {
            me: me.clone(),
            dlg: WinGenDlg::new_data(0),
            text_edit: RefCell::new(None),
            sound_ids: Cell::new([0, 0]),
            history_index: Cell::new(history_len().trunc::<i32>()),
        });
        let w: WinRef = rc.clone();
        Window::attach(&w);
        rc
    }

    fn text_edit_win(&self) -> Option<WinRef> {
        self.text_edit.borrow().clone()
    }

    /// Posts the close message (`MSG_CLOSE`, 15) to the window manager with this window and lparam,
    /// then sets focus to the 3D view window.
    fn close(&self, lparam: u64) {
        if let Some(wm) = self.get_window_manager() {
            wm.win_msg_post(MSG_CLOSE, self.win().handle(), lparam);
            if let Some(v) = seams::view3d_win() {
                wm.set_focus(Some(&v));
            }
        }
    }

    /// Returns true if not initialised. Otherwise releases the background, drops the message filter from the text edit, clears flag 1, then shuts down the base dialog.
    fn shutdown_impl(&self) -> bool {
        if !self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        gen_dlg::base::set_background(self, None);
        let te = self.text_edit.borrow_mut().take();
        if let Some(te) = te
            && let (Some(t), Some(me)) = (query_text_edit(&*te), self.me.upgrade())
        {
            let f: Rc<dyn WinMessageFilter> = me;
            t.as_igz_win().remove_message_filter(&f);
        }
        self.set_flag(1, false);
        gen_dlg::base::shutdown(self)
    }

    /// Plays a sound by ID; returns false for ID 0 or when no sound system is available.
    /// Otherwise creates a sound event for the ID, runs it and releases it.
    pub fn play_sound(&self, which: usize) -> bool {
        let id = self.sound_ids.get()[which];
        if id == 0 {
            return false;
        }
        let Some(ss) = av_win::services::ss() else { return false };
        let Some(ev) = ss.event_create(1, SND_EVENT_IID, id, 0, 0, 0) else { return false };
        ss.do_event(&ev);
        true
    }

    /// Opens a sorted popup of the registered cheat-code names at the cursor, relative to the parent.
    /// Needs the game and command-center services.
    /// A chosen name is written into the text edit with the insertion point set; returns true.
    pub fn do_popup_string_list_menu(&self) -> bool {
        if !seams::app_allows_popup() {
            return false;
        }
        if ctx().try_ccm().is_none() {
            return false;
        }
        let mut names = seams::ccm_cheat_names();
        framework::libcxx::sort(&mut names, |a: &String, b: &String| a.as_bytes() < b.as_bytes());
        let parent = self.get_parent_win();
        let (x, y) = match (self.get_window_manager(), parent.as_ref()) {
            (Some(wm), Some(p)) => wm.get_cursor_relative_position(p),
            _ => (0, 0),
        };
        let mut out = String::new();
        let sel = seams::do_popup_string_list_menu(parent.as_ref(), x, y, &names, &mut out, 0);
        if (sel as usize) < names.len()
            && let Some(te) = self.text_edit_win()
            && let Some(t) = query_text_edit(&*te)
        {
            t.set_text_string(&out, false);
            t.set_insertion_index(out.len().trunc::<u32>());
        }
        true
    }

    /// Text edit SetText(history[i], false) and the insertion point at its end.
    fn show_history(&self, i: usize) {
        if let (Some(te), Some(s)) = (self.text_edit_win(), history_get(i))
            && let Some(t) = query_text_edit(&*te)
        {
            t.set_text_string(&s, false);
            let cur = history_get(self.history_index.get().wrap::<usize>()).map_or(0, |s| s.len());
            t.set_insertion_index(cur.trunc::<u32>());
        }
    }

    /// Walks the history: up goes back while above the start; down goes forward, clearing the text past the end. Other keys play sound 1.
    fn history_key(&self, key: u32) -> bool {
        let n = history_len();
        if n == 0 {
            return true;
        }
        let index = self.history_index.get();
        if key == 38 {
            if index > 0 {
                self.history_index.set(index - 1);
                self.show_history((index - 1).wrap::<usize>());
                return true;
            }
        } else if (n as u64) > (i64::from(index).cast_unsigned()) {
            let next_index = index.wrapping_add(1);
            self.history_index.set(next_index);
            if (n as u64) > (i64::from(next_index).cast_unsigned()) {
                self.show_history(next_index.wrap::<usize>());
                return true;
            }
            if let Some(te) = self.text_edit_win()
                && let Some(t) = query_text_edit(&*te)
            {
                t.set_text(&[], 0, false);
            }
            return true;
        }
        self.play_sound(1);
        true
    }
}

impl CheatCodeEntryDialog {
    /// Reports the reference count; here that is the Rc's strong count, so it does not change it.
    pub fn add_ref(&self) -> u32 {
        self.me.strong_count().trunc::<u32>()
    }

    /// Reports the strong count; releasing happens by dropping the Rc.
    pub fn release(&self) -> u32 {
        self.me.strong_count().trunc::<u32>()
    }
}

impl Drop for CheatCodeEntryDialog {
    /// Shuts the dialog down, then drops the base dialog's fields.
    fn drop(&mut self) {
        self.shutdown_impl();
    }
}

impl WinMessageFilter for CheatCodeEntryDialog {
    /// Dispatches messages: type 5 goes to key-down handling; type 8 goes to right-mouse-down handling with the parameters and 16-bit flags; anything else returns false.
    fn do_message(&self, _win: Option<&WinRef>, msg: &mut Message) -> bool {
        if msg.msg_type == 5 {
            return self.on_key_down(msg.p1.trunc::<u32>(), msg.p2.trunc::<u32>());
        }
        if msg.msg_type != 8 {
            return false;
        }
        let flags = ((msg.p3 >> 16) & 0xffff) as u32;
        self.on_mouse_down_r(
            i32::from((msg.p1.trunc::<u16>()).cast_signed()),
            i32::from((msg.p2.trunc::<u16>()).cast_signed()),
            flags,
        )
    }
}

impl WinGenDlgInterface for CheatCodeEntryDialog {
    fn gen_dlg(&self) -> &WinGenDlg {
        &self.dlg
    }
    fn as_gen_dlg_dyn(&self) -> &dyn WinGenDlgInterface {
        self
    }
}

// Reference counting is delegated to the Rc held by the window reference.

impl WinInterface for CheatCodeEntryDialog {
    av_win::win_interface_ids! { CheatCodeEntryDialog { dyn av_win::controls::gen_dlg::WinGenDlgInterface } }
    fn as_gen_dlg_win(
        self: ::std::rc::Rc<Self>,
    ) -> Option<::std::rc::Rc<dyn av_win::controls::gen_dlg::WinGenDlgInterface>> {
        Some(self)
    }
    av_win::impl_win_plumbing!(dlg.win);

    /// The message-filter IID returns the filter; other IIDs fall to the base dialog.
    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_IGZWINMESSAGEFILTER || gen_dlg::base::query_interface(iid)
    }

    /// Returns true if already initialised. A window under 17x17 is first set to area 8, 8, 248, 28.
    /// Then: base init; transparent private buffer; text edit at (4, 6, 308, 26), flags 6081, system font, black fill, this as message filter; focus it; size 312x28; magenta fill. Returns true.
    fn init(&self) -> bool {
        if self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        if self.get_w() < 17 || self.get_h() <= 16 {
            self.set_area(8, 8, 248, 28);
        }
        gen_dlg::base::init(self);
        self.private_buffer(true);
        av_win::win::base::fill_private_buffer_with_transparent_color(self);
        av_win::win::base::set_private_buffer_transparency(self, true);
        let r = Rect { left: 4, top: 6, right: 308, bottom: 26 };
        let w = self.add_text_edit(&r, "");
        if let Some(w) = w.as_ref()
            && w.query_interface(av_win::ids::IID_IGZWINTEXTEDIT)
        {
            *self.text_edit.borrow_mut() = Some(w.clone());
        }
        if let Some(te) = self.text_edit_win()
            && let Some(t) = query_text_edit(&*te)
        {
            t.set_edit_flags(EDIT_FLAGS);
            if let Some(f) = av_win::services::wcm().and_then(|m| m.system_font(FONT_ID)) {
                t.set_font(Some(f));
            }
            let black = self.make_fill_color(0, 0, 0);
            t.set_font_color_idx(0, black);
            if let Some(me) = self.me.upgrade() {
                t.as_igz_win().add_message_filter(me);
            }
        }
        if let Some(wm) = self.get_window_manager() {
            wm.set_focus(w.as_ref());
        }
        self.set_w(r.right + 8 - r.left);
        self.set_h(r.bottom + 8 - r.top);
        let magenta = self.make_fill_color(255, 0, 255);
        self.set_fill_color_native(magenta);
        true
    }

    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }

    /// Painting is inherited; not overridden here.
    fn on_paint(&self) -> bool {
        gen_dlg::base::on_paint(self)
    }

    /// Key 112 opens the popup menu and returns true.
    /// Escape, or Alt (flags & 4) with key 115, posts close message 15 and focuses the 3D view; returns true.
    /// Up (38) and down (40) walk the history; other keys return false.
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        if key == 112 {
            self.do_popup_string_list_menu();
            return true;
        }
        if key == 27 || (key == 115 && (flags.trunc::<u8>()) & 4 != 0) {
            self.close(0);
            return true;
        }
        if key == 40 || key == 38 {
            return self.history_key(key);
        }
        false
    }

    /// Right-click opens the popup menu and returns true.
    fn on_mouse_down_r(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        self.do_popup_string_list_menu();
        true
    }

    /// Handles the dialog's own messages. Type 17 focuses the text edit; other messages go to the base dialog.
    /// On Enter: if the command center is unavailable, closes the dialog and returns false; if the text is empty, closes and returns true.
    /// A cheat a mod registered goes to that mod and counts as accepted.
    /// Otherwise checks for a matching cheat code; if none, sends the text to the command server, where a result of 2 plays sound 1 and returns true, and any other result gives -1.
    /// The text is appended to the history. If neither Ctrl (17) nor Shift (16) is held, it plays sound 0, posts message 15 with parameter 1 and focuses the 3D view. If one is held, it clears the text and plays sound 0. Returns true.
    fn do_message(&self, m: &mut Message) -> bool {
        if m.msg_type != MSG_TEXT_EDIT_ENTER {
            if m.msg_type == 17
                && let (Some(wm), Some(te)) = (self.get_window_manager(), self.text_edit_win())
            {
                wm.set_focus(Some(&te));
            }
            return av_win::win::base::do_message(self, m);
        }
        if ctx().try_ccm().is_none() {
            self.close(0);
            return false;
        }
        let Some(te) = self.text_edit_win() else { return false };
        let Some(t) = query_text_edit(&*te) else { return false };
        let text = t.get_text_string();
        if text.is_empty() {
            self.close(0);
            return true;
        }
        if !submit(&text, game_cheat) {
            self.play_sound(1);
            return true;
        }
        let kb = self.get_keyboard();
        let ctrl = kb.as_ref().is_some_and(|k| k.is_key_down(17));
        let shift = !ctrl && kb.as_ref().is_some_and(|k| k.is_key_down(16));
        let n = history_push(text);
        self.history_index.set(n.trunc::<i32>());
        if !ctrl && !shift {
            self.play_sound(0);
            self.close(1);
            return true;
        }
        t.set_text(&[], 0, false);
        self.play_sound(0);
        true
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use av_mods::{
        ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, WorldView, run_inline, site,
    };
    use avenue_mod_api::{
        API, CheatCodeEvent, CheatCommand, Command, Date, Hook, Hooks, Money, NativeMod, ObjRef, Registrar, SimHost,
    };

    use super::submit;

    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());

    struct Cheater;

    impl Hooks for Cheater {
        fn register(&self, r: &mut dyn Registrar) {
            r.subscribe(Hook::CityOpened);
            r.subscribe(Hook::CheatCode);
        }
        fn city_opened(&self, host: &mut dyn SimHost) {
            host.command(Command::Cheat(CheatCommand::Register { code: "growify".to_owned(), help: String::new() }));
        }
        fn cheat_code(&self, _host: &mut dyn SimHost, e: &mut CheatCodeEvent) {
            HEARD.lock().unwrap().push(format!("{} {}", e.code, e.args));
        }
    }

    struct NoWorld;

    impl WorldView for NoWorld {
        fn date(&self) -> Date {
            Date::default()
        }
        fn funds(&self) -> Money {
            Money(0)
        }
        fn residential_population(&self) -> u32 {
            0
        }
        fn city_cells(&self) -> (u32, u32) {
            (0, 0)
        }
        fn zone_at(&self, _cell: avenue_mod_api::CellXZ) -> Option<avenue_mod_api::ZoneType> {
            None
        }
        fn saved_id(&self, _object: ObjRef) -> Option<u64> {
            None
        }
    }

    const MANIFEST: &str = "id = \"cheater\"\nname = \"Cheater\"\nversion = \"0.1.0\"\nauthors = [\"t\"]\ndescription = \"d\"\napi = \"1.0\"\nkind = \"native\"\ncapabilities = [\"ui\"]\n[native]\nbuild = \"test\"\n";

    fn entry() -> NativeMod {
        NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Cheater) } }
    }

    #[test]
    fn a_mod_cheat_is_consumed_and_other_lines_reach_the_game() {
        let dir = tempfile::tempdir().unwrap();
        let paths = ModPaths { mods_dir: dir.path().join("Mods"), settings_dir: dir.path().join("Settings") };
        std::fs::create_dir_all(&paths.mods_dir).unwrap();
        std::fs::create_dir_all(&paths.settings_dir).unwrap();
        let mut choices = Choices::default();
        choices.set_enabled(ModId::new("cheater").unwrap(), true);
        choices.set_trusted("cheater@0.1.0".to_owned(), true);
        ChoiceStore::in_folder(&paths.settings_dir).save(&choices).unwrap();
        let mods = Mods::load(LoadOptions {
            paths: Some(paths),
            linked: vec![Linked { manifest: MANIFEST, entry, locales: &[] }],
            build: "test".to_owned(),
            timing: Timing::Deterministic,
            spawn: run_inline(),
        });
        site::install(site::Session { mods, world: Box::new(NoWorld) });
        site::city_opened(Vec::new());
        let mut game = Vec::new();
        assert!(submit("GROWIFY r1", |line| {
            game.push(line.to_owned());
            false
        }));
        assert!(submit("weaknesspays", |line| {
            game.push(line.to_owned());
            true
        }));
        assert!(!submit("nothing knows this", |_| false));
        site::uninstall();
        assert_eq!(*HEARD.lock().unwrap(), ["growify r1"]);
        assert_eq!(game, ["weaknesspays"]);
        assert!(!submit("growify r1", |_| false), "with no mod the line is the game's");
    }
}
