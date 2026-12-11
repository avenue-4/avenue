//! The app object implements the window message filter interface (IID 0xc6ae7085) and handles messages for the "load height field" button window 0x27df05be.

use av_iface::prelude::ctx;
use std::rc::Rc;

use av_win::Message;
use av_win::win::{WinMessageFilter, WinRef};
use framework::ini::IniFile;

use super::Application;

/// Interface ID of the window message filter. The app's interface query matches this value, given as the signed number -961646459.
pub const IID_IGZWIN_MESSAGE_FILTER: u32 = 0xc6ae_7085;
/// The window the filter answers for; its id is compared against `WIN_ID`.
pub const WIN_ID: u32 = 0x27df_05be;
/// Message 3 (command) with p1 678582774 (a button was activated).
pub const MSG_COMMAND: u32 = 3;
pub const NOTIFY_ACTIVATED: u64 = 678_582_774;
/// The button IDs in p2: 32 ends the modal with 32, 48 opens the height field browser.
pub const BUTTON_END: u64 = 32;
pub const BUTTON_LOAD_HEIGHT_FIELD: u64 = 48;
/// Posting `MSG_END_MODAL` to the window: the end of a modal.
pub const MSG_END_MODAL: u32 = 15;
/// IniFile section and key (short string "Settings", the 26-char "Terrain Load/Save Location").
pub const INI_SECTION: &str = "Settings";
pub const INI_KEY: &str = "Terrain Load/Save Location";

/// `ReadEntry("Settings", "Terrain Load/Save Location", dir)` on the app ini (IniFile
/// `SetPath` + ReadEntry): the stored directory, else "" (the EngineString starts empty).
pub(crate) fn read_terrain_location(ini_path: &str) -> String {
    let ini = IniFile::from_file(ini_path).unwrap_or_else(|_| {
        let mut i = IniFile::new();
        i.set_path(ini_path);
        i
    });
    ini.read_entry(INI_SECTION, INI_KEY).unwrap_or("").to_string()
}

/// `WriteEntry("Settings", "Terrain Load/Save Location", dir)`; the IniFile's destructor
/// writes the file (the port saves at once; errors ignored like the original's unchecked write).
pub(crate) fn write_terrain_location(ini_path: &str, dir: &str) {
    let mut ini = IniFile::from_file(ini_path).unwrap_or_else(|_| {
        let mut i = IniFile::new();
        i.set_path(ini_path);
        i
    });
    ini.write_entry(INI_SECTION, INI_KEY, dir);
    let _ = ini.save();
}

/// The copy into the new city specification's path buffer: a path of 512 bytes or more is
/// cut to 511 bytes first (only on the long form).
pub(crate) fn terrain_path_for_spec(path: &str) -> String {
    let b = path.as_bytes();
    if b.len() >= 512 { String::from_utf8_lossy(&b[..511]).into_owned() } else { path.to_string() }
}

impl Application {
    /// Handles messages for window 0x27df05be only, and only its command 3 (id 678582774). All other messages return false.
    /// Gets the window manager via `WM()`.
    /// Message type 32 posts message 15 to the window through the window manager, then returns true.
    /// Message type 48 opens a modal height-field loader dialog (flags `0x1_0000` and 0x100). It starts in the directory from the app's ini, is initialised, is centred on the main window, and restores its saved location. On OK, the directory is written back to the ini. If a file was selected, its path is stored in the new-city specification, truncated to 511 bytes. The dialog then saves its location and is destroyed.
    /// Any other message type returns true.
    pub fn do_win_filter_message(&self, win: Option<&WinRef>, msg: &Message) -> bool {
        // The original reads `get_id` through the pointer without a check.
        let win = win.expect("cSC4App::DoMessage(cIGZWin*): null window (the original does not test)");
        if win.get_id() != WIN_ID || msg.msg_type != MSG_COMMAND || msg.p1 != NOTIFY_ACTIVATED {
            return false;
        }
        let wm = av_win::services::wm().expect("RZ::WM() null (the original does not test)");
        if msg.p2 == BUTTON_END {
            wm.win_msg_post(MSG_END_MODAL, win.win().handle(), BUTTON_END);
            return true;
        }
        if msg.p2 != BUTTON_LOAD_HEIGHT_FIELD {
            return true;
        }
        let mut dir = String::new();
        let mut ini_path = String::new();
        let sc4 = ctx().try_sc4();
        if let Some(app) = sc4.as_ref() {
            let mut p = framework::EngineString::new();
            app.get_app_ini_file_path(&mut p);
            ini_path = p.as_str().to_string();
            dir = read_terrain_location(&ini_path);
        }
        let dlg = av_ui::win_load_height_field::WinLoadHeightField::new();
        let dw: WinRef = dlg.clone();
        dw.set_flag(0x1_0000, true);
        dw.set_flag(0x100, true);
        dlg.set_initial_directory(&dir);
        dw.init();
        if let Some(main) = wm.get_main_window() {
            dw.win_move_to((main.get_w() - dw.get_w()) / 2, (main.get_h() - dw.get_h()) / 2);
        }
        let saver = ctx().win_location_saver();
        saver.restore_window_location(Some(&dw), true);
        let mut chosen: Option<String> = None;
        if wm.do_modal_win(&dw) != 0 {
            let d = dlg.get_initial_directory();
            write_terrain_location(&ini_path, &d);
            if let Some(sel) = dlg.get_selection() {
                chosen = Some(sel.path);
            }
        }
        saver.save_window_location(Some(&dw));
        wm.destroy_window(&dw);
        if let Some(path) = chosen {
            let app = sc4.expect("SL::spSC4 (the original does not test)");
            *app.get_new_city_specification().terrain_path.borrow_mut() = terrain_path_for_spec(&path);
        }
        true
    }

    /// This object as a window message filter.
    pub fn as_win_message_filter(&self) -> Rc<dyn WinMessageFilter> {
        self.rc()
    }
}

impl WinMessageFilter for Application {
    /// Non-virtual forwarding wrapper around the window message filter handler.
    fn do_message(&self, win: Option<&WinRef>, msg: &mut Message) -> bool {
        self.do_win_filter_message(win, msg)
    }
}

#[cfg(test)]
mod tests;
