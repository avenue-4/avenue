//! Window that embeds a file browser to choose the heightmap image (bmp, png, gif, jpg, jpeg, tga).
//! The browser is held as a window reference. Its methods are reached by downcasting to `WinFileBrowser`, the only concrete browser type the COM layer creates.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_win::Message;
use av_win::controls::file_browser::{Selection, WinFileBrowser, WinFileBrowserInterface};
use av_win::draw::lock_flags::WRITE_DISCARD;
use av_win::win::{WinInterface, WinRef, Window};

/// Window ID assigned at construction.
pub const ID_LOAD_HEIGHT_FIELD: u32 = 0xea9660f3;
/// ID of the child file browser.
pub const ID_FILE_BROWSER: u32 = 0x9aedef7c;
/// Class ID requested from COM during Init to create the file browser.
pub const CLSID_FILE_BROWSER: u32 = 0x1aa52ea4;
pub const IID_FILE_BROWSER: u32 = 0x3aa52e64;
/// Message the browser sends when a selection is made.
pub const MSG_BROWSER_SELECTION: u32 = 0x7abe7204;
/// Command message. data1 is 0x287259f6; data2 carries the pressed button, OK (0xbaa55d58) or Cancel (0xbaa55d59).
pub const MSG_COMMAND: u32 = 3;
pub const COMMAND_BUTTON: u64 = 0x287259f6;
pub const BUTTON_OK: u64 = 0xbaa55d58;
pub const BUTTON_CANCEL: u64 = 0xbaa55d59;
/// Selection type value for a file.
pub const SELECTION_FILE: u32 = 2;
/// Message posted to the window manager to end the modal session.
pub const MSG_END_MODAL: u32 = 15;
/// Escape key code.
pub const KEY_ESCAPE: u32 = 27;
/// File-name patterns for the accepted image types: bmp, png, gif, jpg, jpeg, tga. Each is assembled from short string fragments.
pub const FILTERS: [&str; 6] = ["*.bmp", "*.png", "*.gif", "*.jpg", "*.jpeg", "*.tga"];
/// String group ID used as the description of the filter set.
pub const FILTER_DESCRIPTION_GROUP: u32 = 0x6a231eaa;
pub const FILTER_DESCRIPTION_INSTANCE: u32 = 0x4a9f1428;
/// Window area: origin (20, 20), width 424, height 288, filled with colour (25, 3, 220).
pub const AREA: (i32, i32, i32, i32) = (20, 20, 0x1a8, 0x120);
pub const FILL_RGB: (u8, u8, u8) = (25, 3, 220);
/// Inset of the browser within the window: 8 on each side, with gutters of 4.
pub const BROWSER_MARGIN: i32 = 8;
pub const GUTTER: u32 = 4;

/// The base window is `base`. The struct also holds the browser, the initial directory (a string),
/// and an int that the constructor zeroes and this code never reads.
pub struct WinLoadHeightField {
    pub base: Window,
    pub me: Weak<Self>,
    pub browser: RefCell<Option<WinRef>>,
    pub initial_directory: RefCell<String>,
    pub int_178: Cell<i32>,
}

impl WinLoadHeightField {
    /// Creates the window with no browser attached and an empty initial directory.
    pub fn new() -> Rc<Self> {
        let rc = Rc::new_cyclic(|me| Self {
            base: Window::new(),
            me: me.clone(),
            browser: RefCell::new(None),
            initial_directory: RefCell::new(String::new()),
            int_178: Cell::new(0),
        });
        let w: WinRef = rc.clone();
        Window::attach(&w);
        rc.set_id(ID_LOAD_HEIGHT_FIELD);
        rc
    }

    fn browser_win(&self) -> Option<WinRef> {
        self.browser.borrow().clone()
    }

    fn with_browser<R>(&self, f: impl FnOnce(&WinFileBrowser) -> R) -> Option<R> {
        let w = self.browser_win()?;
        let fb = av_win::controls::file_browser::as_file_browser(&*w)?;
        Some(f(fb))
    }

    fn selection_kind(&self) -> Option<u32> {
        self.with_browser(|fb| fb.get_selection().kind)
    }

    /// Gets the window manager and posts `MSG_END_MODAL` for this window with `code` via
    /// `gz_win_msg_post`.
    fn post_end_modal(&self, code: u64) -> bool {
        let Some(wm) = self.get_window_manager() else { return false };
        wm.win_msg_post(MSG_END_MODAL, self.win().handle(), code)
    }

    /// Returns the current selection, or None when there is no browser. Otherwise asks the browser for its selection.
    pub fn get_selection(&self) -> Option<Selection> {
        self.with_browser(av_win::controls::file_browser::WinFileBrowserInterface::get_selection)
    }

    /// With a browser attached, copies its current directory into the stored initial directory, then returns the stored value.
    pub fn get_initial_directory(&self) -> String {
        if let Some(d) =
            self.with_browser(av_win::controls::file_browser::WinFileBrowserInterface::get_current_directory_location)
        {
            *self.initial_directory.borrow_mut() = d;
        }
        self.initial_directory.borrow().clone()
    }

    /// Stores the initial directory. If a browser is attached, also sets the browser's current directory to it.
    pub fn set_initial_directory(&self, dir: &str) {
        *self.initial_directory.borrow_mut() = dir.to_string();
        let d = self.initial_directory.borrow().clone();
        self.with_browser(|fb| fb.set_current_directory_location(&d));
    }
}

impl WinInterface for WinLoadHeightField {
    av_win::impl_win_plumbing!(base);

    /// Selection-changed message: without a browser, or when the selection is not a file, returns true. Otherwise ends the modal session with result 1.
    /// Command message 3 with data1 0x287259f6: OK with a browser and a file selection ends the modal session with 1. Cancel with a browser ends it with 0. OK without a file falls through to the base window handler.
    /// Any other message goes to the base window handler.
    fn do_message(&self, m: &mut Message) -> bool {
        if m.msg_type == MSG_BROWSER_SELECTION {
            if self.selection_kind() != Some(SELECTION_FILE) {
                return true;
            }
            return self.post_end_modal(1);
        }
        if m.msg_type == MSG_COMMAND && m.p1 == COMMAND_BUTTON {
            let has = self.browser_win().is_some();
            if m.p2 == BUTTON_OK && has && self.selection_kind() == Some(SELECTION_FILE) {
                return self.post_end_modal(1);
            }
            if m.p2 == BUTTON_CANCEL && has {
                return self.post_end_modal(0);
            }
        }
        av_win::win::base::do_message(self, m)
    }

    /// If already initialised, returns true.
    /// Otherwise initialises the base window, sets the area to (20, 20, 424, 288), enables a private draw buffer and sets the fill colour. Then it obtains the browser from COM; if that fails, Init returns false.
    /// The browser gets its ID, an area inset by 8 on each side, and gutters of 4. It receives the six filters in filter set 0, the text description, and selects filter set 0. Its default directory is set from the stored initial directory, and it is added as a child. The reference count is handled by the Rc. Returns true.
    fn init(&self) -> bool {
        if self.get_flag(av_win::flags::INITIALIZED) {
            return true;
        }
        av_win::win::base::init(self);
        self.set_area(AREA.0, AREA.1, AREA.2, AREA.3);
        self.private_buffer(true);
        self.set_fill_color_rgb3(FILL_RGB.0, FILL_RGB.1, FILL_RGB.2);
        let Some(av_win::com::WinObject::Win(w)) = av_win::com::get_class_object(CLSID_FILE_BROWSER, IID_FILE_BROWSER)
        else {
            return false;
        };
        *self.browser.borrow_mut() = Some(w.clone());
        w.set_id(ID_FILE_BROWSER);
        w.set_area(BROWSER_MARGIN, BROWSER_MARGIN, self.get_w() - BROWSER_MARGIN, self.get_h() - BROWSER_MARGIN);
        let dir = self.initial_directory.borrow().clone();
        self.with_browser(|fb| {
            fb.set_gutters(GUTTER, GUTTER, GUTTER);
            for f in FILTERS {
                fb.add_filter(f, None, 0, 0);
            }
            let desc =
                ::av_lib::sl_string::SLString::from_ids(FILTER_DESCRIPTION_GROUP, FILTER_DESCRIPTION_INSTANCE, true);
            fb.add_filter_set_description(desc.string.as_str(), 0);
            fb.set_current_filter_set(0);
            fb.set_default_directory_location(&dir);
        });
        self.child_add(&w);
        true
    }

    /// Saves the browser's current directory as the initial directory and releases the browser. Returns true without calling the base window's shutdown.
    fn shutdown(&self) -> bool {
        if let Some(d) =
            self.with_browser(av_win::controls::file_browser::WinFileBrowserInterface::get_current_directory_location)
        {
            *self.initial_directory.borrow_mut() = d;
        }
        *self.browser.borrow_mut() = None;
        true
    }

    /// Locks the draw buffer (flag 0x8001). If the lock succeeds, fills the draw area with the native fill colour, without clipping, then unlocks. Returns true.
    fn on_paint(&self) -> bool {
        let Some(buf) = self.base.buffer_to_draw_to_ref() else { return true };
        if !buf.lock(WRITE_DISCARD) {
            return true;
        }
        let c = self.get_fill_color_native();
        buf.fill(c, &self.base.area_to_draw_to(), None);
        buf.unlock(WRITE_DISCARD);
        true
    }

    /// Escape posts an end-modal message with result 0. Other keys go to the base window handler, which returns false.
    fn on_key_down(&self, key: u32, _flags: u32) -> bool {
        if key == KEY_ESCAPE {
            return self.post_end_modal(0);
        }
        false
    }
}
// Releases the stored directory string. The other fields are dropped with the struct.
