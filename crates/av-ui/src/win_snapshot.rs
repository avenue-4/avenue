//! The album is a window procedure over a directory of snapshots: `base_path` holds the album directories (`album_dirs`). Each album directory holds `*.png` images, each with a `.txt` description and an obfuscated `.info` file beside it, plus `album.ini`.

use av_iface::prelude::ctx;
use std::ops::Deref;
use std::rc::Rc;

use av_win::Message;
use av_win::controls::file_browser::fs::{get_path_extension, splitpath};
use av_win::controls::list_box::WinListBoxInterface;
use av_win::controls::text::WinTextInterface;
use av_win::controls::text_edit::WinTextEditInterface;
use av_win::controls::value_support::get_char_length;
use av_win::win::WinInterface;
use framework::directory::{DirectoryListing, EntryKind};
use framework::file::{AccessMode, CreateDisposition, DiskFile};
use framework::string::EngineString;

use crate::win_bmp_view::WinBMPView;

/// Interface ID answered for the base Object interface.
pub const IID_IGZUNKNOWN: u32 = 0x0000_0001;
/// Interface ID answered for the `WinProcInterface` interface.
pub const IID_IGZWINPROC: u32 = 0x22e8_5d8e;

/// Name of the settings file in each album directory.
pub const ALBUM_INFO_FILE_NAME: &str = "album.ini";
/// File filter matching the snapshot images (PNG).
pub const GRAPHICS_FILE_FILTER: &str = "*.png";
/// File filter matching the `.info` files.
pub const INFO_FILE_FILTER: &str = "*.info";
/// Extension appended to an image's name to form its `.info` file name.
pub const INFO_FILE_NAME_EXTENSION: &str = ".info";
/// File filter matching the description (`.txt`) files.
pub const DESCRIPTION_FILE_FILTER: &str = "*.txt";
/// Extension appended to an image's name to form its description file name.
pub const DESCRIPTION_FILE_NAME_EXTENSION: &str = ".txt";
/// Resource key of the 'no image' placeholder picture used by `set_to_no_image_file`.
pub const NO_IMAGE_KEY: (u32, u32, u32) = (0x856d_dbac, 0x46a0_06b0, 0x2558_a4cd);
/// Default colour ID whose colour is treated as transparent in the 'no image' picture.
pub const NO_IMAGE_TRANSPARENT_COLOR_ID: i32 = 0x0896_3f6c;
/// String key (group, instance) of the description shown for an image that has no `.txt` file.
pub const NO_DESCRIPTION_STRING: (u32, u32) = (0x6a23_1eaa, 0xca56_ddf9);
/// Code page -2 (UTF-8) of `LimitStringLength`'s `GetCharLength`.
const CODE_PAGE_UTF8: i32 = -2;

fn rz(s: &str) -> EngineString {
    EngineString::from_str(s)
}

fn string_from_bytes(b: &[u8]) -> EngineString {
    EngineString::from_str(&String::from_utf8_lossy(b))
}

/// Returns the byte length of the longest prefix of whole characters that fits in `min(len, max)`
/// bytes, with the characters read from `src`.
/// Quirk kept: `len` is taken from `dst`'s current length, not `src`'s.
/// Unlike the original game, when `len` runs past the end of `src`, the port reads zero bytes
/// there rather than reading past the buffer.
/// The caller then writes the result: into a different `dst` via [`limit_string_length_into`],
/// or truncates the same string via [`limit_string_length_in_place`].
pub fn limit_string_length(src: &[u8], len: u32, max: u32) -> u32 {
    let mut data = src.to_vec();
    if data.len() < len as usize {
        data.resize(len as usize, 0);
    }
    let limit = len.min(max);
    let mut n = 0u32;
    if limit != 0 {
        loop {
            let step = get_char_length(&data[n as usize..], len - n, CODE_PAGE_UTF8);
            let next = step.wrapping_add(n);
            if next <= limit {
                n = next;
            }
            if n >= limit || next > limit {
                break;
            }
        }
    }
    n
}

/// Different-string case: writes the prefix of `src` into `dst`, with the length measured against `dst`'s old length (see [`limit_string_length`]).
pub fn limit_string_length_into(src: &EngineString, dst: &mut EngineString, max: u32) {
    let bytes = src.as_str().as_bytes();
    let n = limit_string_length(bytes, dst.strlen().trunc::<u32>(), max) as usize;
    let mut out = bytes[..n.min(bytes.len())].to_vec();
    out.resize(n, 0);
    *dst = string_from_bytes(&out);
}

/// Same-string case: truncates `s` to the prefix length, only when that length is shorter than its current length.
pub fn limit_string_length_in_place(s: &mut EngineString, max: u32) {
    let bytes = s.as_str().as_bytes();
    let n = limit_string_length(bytes, bytes.len().trunc::<u32>(), max) as usize;
    if n < bytes.len() {
        let cut = string_from_bytes(&bytes[..n]);
        *s = cut;
    }
}

/// Fetches the exemplar resource keyed by type `0x6534_284a`, the given group and instance, as an exemplar of type `0xa521_60f5`, then returns the given property's value, or `None` if any step yields nothing.
/// The resource manager is not null-checked here. This lives in this module because av_lib cannot reach the resource manager (see `av_res::exemplar_cache::sp_rm_slots`).
pub fn get_exemplar_property(group: u32, instance: u32, property: u32) -> Option<Rc<dyn av_iface::VariantInterface>> {
    let rm = ctx().try_rm().expect("SL::spRM (read unchecked)");
    get_exemplar_property_with(&*rm, group, instance, property)
}

/// Same as [`get_exemplar_property`], but uses the resource manager passed in instead of looking it up.
pub fn get_exemplar_property_with(
    rm: &dyn av_iface::PersistResourceManagerInterface,
    group: u32,
    instance: u32,
    property: u32,
) -> Option<Rc<dyn av_iface::VariantInterface>> {
    let key = av_iface::PersistResourceKey { type_id: 0x6534_284a, group_id: group, instance_id: instance };
    let exemplar = av_iface::sl::rm_get::<dyn av_iface::ResExemplarInterface>(rm, &key)?;
    // Converting the exemplar to a property holder is not null-checked; a null result panics here.
    let holder = exemplar.as_isc_property_holder().expect("null cISCPropertyHolder (the original crashes)");
    holder.get_property(property).map(|p| p.get_property_value())
}

/// Splits the path into drive, directory and file name, then appends `ext`. Shared by the info-file and description-file path builders.
fn path_with_extension(path: &EngineString, ext: &str) -> EngineString {
    let (drive, dir, fname, _ext) = splitpath(path.as_str().as_bytes());
    let mut out = drive;
    out.extend_from_slice(&dir);
    out.extend_from_slice(&fname);
    out.extend_from_slice(ext.as_bytes());
    string_from_bytes(&out)
}

/// Lists the plain files in the directory that match the filter, returning their names.
fn read_file_entries(dir: &mut DirectoryListing, filter: &str) -> Vec<EngineString> {
    dir.set_filter(filter, true);
    dir.entries().iter().filter(|e| matches!(e.kind, EntryKind::File)).map(|e| rz(&e.name)).collect()
}

/// Byte-wise ordering: compares the common prefix bytes, then the lengths. A stable sort of equal strings gives the same order either way.
fn less(a: &EngineString, b: &EngineString) -> bool {
    a.as_str().as_bytes() < b.as_str().as_bytes()
}

/// A bitmap view window, the album's image view (`bmp_view`).
/// Its constructor and own members are R4-O1-06c/06d; this ticket only uses the base bitmap view
/// methods it inherits for setting and clearing the bitmap.
/// Plain-data state of the album's image view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GVExtraState {
    /// Flag for fitting the image at size-in. Starts as false.
    pub should_fit_image_at_size_in: bool,
    /// Written when the size-in option is set (true in the constructor).
    pub size_in: bool,
    /// The small area, set to 0, 0, 16, 16 in the constructor.
    pub rect_small: [i32; 4],
    /// The large area, set to 0, 0, 32, 32 in the constructor.
    pub rect_large: [i32; 4],
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<GVExtraState>();
};

impl Default for GVExtraState {
    fn default() -> Self {
        Self {
            should_fit_image_at_size_in: false,
            size_in: true,
            rect_small: [0, 0, 16, 16],
            rect_large: [0, 0, 32, 32],
        }
    }
}

pub struct WinBMPViewGVExtra {
    pub view: Rc<WinBMPView>,
    /// Plain-data state; never borrowed across a call into the base view.
    pub st: std::cell::RefCell<GVExtraState>,
    /// A timer.
    pub timer: av_win::controls::value_support::Timer,
}

impl WinBMPViewGVExtra {
    /// Creates the view with size-in on, a small rect of 16x16 and a large rect of 32x32 at the origin, and a timer with 4 as its argument for double-click detection.
    pub fn new() -> Rc<WinBMPViewGVExtra> {
        Rc::new(WinBMPViewGVExtra {
            view: WinBMPView::new(),
            st: std::cell::RefCell::new(GVExtraState::default()),
            timer: av_win::controls::value_support::Timer::new(4),
        })
    }

    /// Sets size-in/out mode. Returns early if the state is unchanged. Otherwise it stores the state, brings the view to the front, and fits the image: with size-in, according to the should-fit flag; without it, unless scroll lock is toggled.
    /// Then it sets alignment to 1, disables zooming and scrolling, sets the area to the small rect when size-in and the large rect otherwise, and sends `MSG_GV_EXTRA_SIZE_IN_OUT` to the parent with this view's ID and the new state. Always returns true.
    pub fn set_size_in_out(&self, size_in: bool) -> bool {
        self.set_size_in_out_with(&*self.view, size_in)
    }

    /// Same as [`Self::set_size_in_out`], with the inherited base members given by `base`.
    pub fn set_size_in_out_with(&self, base: &dyn GVExtraBase, size_in: bool) -> bool {
        let (should_fit, rect_small, rect_large) = {
            let mut st = self.st.borrow_mut();
            if size_in == st.size_in {
                return true;
            }
            st.size_in = size_in;
            (st.should_fit_image_at_size_in, st.rect_small, st.rect_large)
        };
        base.pull_to_front();
        let rect = if size_in {
            base.set_should_fit_image_in_view(should_fit);
            rect_small
        } else {
            let fit = if is_toggle_key_set_static(VK_SCROLL) { false } else { should_fit };
            base.set_should_fit_image_in_view(fit);
            rect_large
        };
        base.set_alignment(1);
        base.enable_zooming(false);
        base.enable_scrolling(false);
        base.set_area(rect[0], rect[1], rect[2], rect[3]);
        // The parent is read before the ID; the ID is read as an unsigned value, zero-extended.
        let id = base.get_id();
        base.send_msg_to_parent(MSG_GV_EXTRA_SIZE_IN_OUT, u64::from(id), u64::from(size_in), 0);
        true
    }

    /// Initialises the base view (its result is ignored), sets window flag 2 to true, and turns size-in on. Always returns true.
    pub fn init(&self) -> bool {
        self.init_with(&*self.view)
    }

    /// Same as [`Self::init`], with the inherited base members given by `base`.
    pub fn init_with(&self, base: &dyn GVExtraBase) -> bool {
        base.base_init();
        base.set_win_bmp_flag(2, true);
        self.set_size_in_out_with(base, true);
        true
    }

    /// Forwards the message to the base view's handler and returns its result.
    pub fn do_message(&self, m: &mut Message) -> bool {
        self.do_message_with(&*self.view, m)
    }

    /// Same as [`Self::do_message`], with the inherited base members given by `base`.
    pub fn do_message_with(&self, base: &dyn GVExtraBase, m: &mut Message) -> bool {
        base.base_do_message(m)
    }

    /// A second left click within 500 ms of the previous one, while the timer is still running, resets the timer, toggles size-in, and returns true.
    /// Otherwise it restarts the timer and defers to the base view's left-click handler.
    pub fn on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
        self.on_mouse_down_l_with(&*self.view, x, y, flags)
    }

    /// Same as [`Self::on_mouse_down_l`], with the inherited base members given by `base`.
    pub fn on_mouse_down_l_with(&self, base: &dyn GVExtraBase, x: i32, y: i32, flags: u32) -> bool {
        if self.timer.is_timer_running() && self.timer.get_elapsed_time() < 500 {
            self.timer.reset();
            let size_in = self.st.borrow().size_in;
            self.set_size_in_out_with(base, !size_in);
            return true;
        }
        self.timer.restart();
        base.base_gz_on_mouse_down_l(x, y, flags)
    }

    /// Stores the flag. With size-in on, passes it to the view's fit-image setting as is; otherwise passes false while scroll lock is toggled.
    pub fn set_should_fit_image_at_size_in(&self, on: bool) {
        self.set_should_fit_image_at_size_in_with(&*self.view, on);
    }

    /// Same as [`Self::set_should_fit_image_at_size_in`], with the inherited base members given by `base`.
    pub fn set_should_fit_image_at_size_in_with(&self, base: &dyn GVExtraBase, on: bool) {
        let size_in = {
            let mut st = self.st.borrow_mut();
            st.should_fit_image_at_size_in = on;
            st.size_in
        };
        if size_in {
            return base.set_should_fit_image_in_view(on);
        }
        let fit = if is_toggle_key_set_static(VK_SCROLL) { false } else { on };
        base.set_should_fit_image_in_view(fit);
    }
}

/// Message sent to the parent when size-in/out changes.
pub const MSG_GV_EXTRA_SIZE_IN_OUT: u32 = 0x9127_484a;

/// Virtual-key code of Scroll Lock, which `set_size_in_out` and `set_should_fit_image_at_size_in` test.
const VK_SCROLL: u32 = 0x91;

/// Reports whether a toggle key is on, by checking the low bit of its key state. On macOS the key state only reports caps lock and num lock, so Scroll Lock never reads as on.
fn is_toggle_key_set_static(key: u32) -> bool {
    av_win::controls::text_edit::get_key_state(key.cast_signed()) & 1 != 0
}

/// The inherited methods this view calls. None are overridden here, so they belong to the base view. The base view is kept as a member (`view`), and tests pass a recording stand-in here.
pub trait GVExtraBase {
    /// Calls the base view's init directly.
    fn base_init(&self) -> bool;
    /// Calls the base view's message handler directly.
    fn base_do_message(&self, m: &mut Message) -> bool;
    /// Calls the base view's left mouse-down handler directly.
    fn base_gz_on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool;
    fn pull_to_front(&self) -> bool;
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32);
    fn get_id(&self) -> u32;
    /// Sends a message to the parent window.
    fn send_msg_to_parent(&self, msg_type: u32, p1: u64, p2: u64, p3: u64) -> bool;
    fn set_win_bmp_flag(&self, bmp_flag: u32, on: bool);
    fn set_alignment(&self, a: i32);
    fn set_should_fit_image_in_view(&self, on: bool);
    fn enable_zooming(&self, on: bool);
    fn enable_scrolling(&self, on: bool);
}

impl GVExtraBase for WinBMPView {
    fn base_init(&self) -> bool {
        WinInterface::init(self)
    }
    fn base_do_message(&self, m: &mut Message) -> bool {
        WinInterface::do_message(self, m)
    }
    fn base_gz_on_mouse_down_l(&self, x: i32, y: i32, flags: u32) -> bool {
        WinInterface::on_mouse_down_l(self, x, y, flags)
    }
    fn pull_to_front(&self) -> bool {
        WinInterface::pull_to_front(self)
    }
    fn set_area(&self, l: i32, t: i32, r: i32, b: i32) {
        WinInterface::set_area(self, l, t, r, b);
    }
    fn get_id(&self) -> u32 {
        WinInterface::get_id(self)
    }
    /// A null parent fails the window validity check, so nothing is sent.
    fn send_msg_to_parent(&self, msg_type: u32, p1: u64, p2: u64, p3: u64) -> bool {
        match self.win().parent() {
            Some(p) => WinInterface::send_msg5(self, &p, msg_type, p1, p2, p3),
            None => false,
        }
    }
    fn set_win_bmp_flag(&self, bmp_flag: u32, on: bool) {
        av_win::controls::bmp::WinBMPInterface::set_win_bmp_flag(self, bmp_flag, on);
    }
    fn set_alignment(&self, a: i32) {
        WinBMPView::set_alignment(self, a);
    }
    fn set_should_fit_image_in_view(&self, on: bool) {
        WinBMPView::set_should_fit_image_in_view(self, on);
    }
    fn enable_zooming(&self, on: bool) {
        WinBMPView::enable_zooming(self, on);
    }
    fn enable_scrolling(&self, on: bool) {
        WinBMPView::enable_scrolling(self, on);
    }
}

impl Drop for WinBMPViewGVExtra {
    /// Teardown only drops the timer and the base view fields.
    fn drop(&mut self) {}
}

impl Deref for WinBMPViewGVExtra {
    type Target = WinBMPView;
    fn deref(&self) -> &WinBMPView {
        &self.view
    }
}

/// Window pointers are the interfaces obtained when the window initialises.
pub struct WinSnapshotAlbum {
    /// The reference count.
    pub ref_count: u32,
    pub initialized: bool,
    /// The album window (`IsVisible` in `RefreshGraphicList`).
    pub win: Option<Rc<dyn WinInterface>>,
    /// The "no image" picture, loaded once by `set_to_no_image_file`.
    pub no_image_buffer: Option<Rc<dyn graphic::buffer::BufferInterface>>,
    /// The buffer from `on_init` (0x856ddbac, 0x1abe787d, 0x2558a4cb), retained there
    /// and released by `on_shutdown`.
    pub init_buffer: Option<Rc<dyn graphic::buffer::BufferInterface>>,
    /// The picture loaded by `DoWinMsg` on 0x9127484a (0x856ddbac,
    /// 0x46a006b0, 0x2558a4cc), released by `on_shutdown`.
    pub view_picture_buffer: Option<Rc<dyn graphic::buffer::BufferInterface>>,
    pub unused_30: u64,
    /// The image view.
    pub bmp_view: Option<Rc<WinBMPViewGVExtra>>,
    /// The album list (IID 0x4132242b).
    pub album_list: Option<Rc<dyn WinListBoxInterface>>,
    /// A text edit (IID 0x231a1c57), cleared by `set_to_no_image_file`.
    pub title_edit: Option<Rc<dyn WinTextEditInterface>>,
    /// The "(n/m)" image count (IID 0x212cdc1f).
    pub count_text: Option<Rc<dyn WinTextInterface>>,
    /// A text edit (IID 0x231a1c57): the description of the current image.
    pub description_edit: Option<Rc<dyn WinTextEditInterface>>,
    pub unused_60: u64,
    /// A button (IID 0x8810) of the size-in button 0x4a8cd356, queried by `on_init` and
    /// only released (`on_shutdown`). Kept as the window: the port's interface answers
    /// for the window itself.
    pub size_in_button: Option<av_win::win::WinRef>,
    pub prev_next_enabled: bool,
    /// The constructor stores 1 in a 16-bit write that also zeroes the byte after it.
    pub delete_empty_album: bool,
    /// The directory that holds the albums.
    pub base_path: EngineString,
    /// A list of the album directory names.
    pub album_dirs: Vec<EngineString>,
    /// The current album directory name.
    pub album_dir: EngineString,
    /// A list of the image files of the current album (size kept in a separate field).
    pub files: Vec<EngineString>,
    /// The current image file name.
    pub current_file: EngineString,
    /// A string.
    pub rz_string_120: EngineString,
    /// The saved description of the current image.
    pub description: EngineString,
    pub seed: u32,
    /// Set to 30 in the constructor.
    pub value_174: u32,
    /// A list of the image extensions `RefreshGraphicList` keeps.
    pub extensions: Vec<EngineString>,
    pub unused_190: u64,
    /// Plumbing, not in the original: the [`SnapshotAlbumWinProc`] that owns this album, so
    /// `CreateSnapshotAlbumWindow` can hand `this` to `SetWinProc` as a WinProcInterface (empty for an
    /// album not made by [`SnapshotAlbumWinProc::new`]).
    pub me: std::rc::Weak<SnapshotAlbumWinProc>,
}

impl WinSnapshotAlbum {
    /// Starts with everything zeroed except a flag set to 1 and a count of 30, and the supported image extensions: `.png`, `.jpg`, `.jpeg`, `.jp2`, `.gif`, `.bmp`.
    pub fn new() -> Self {
        Self {
            ref_count: 0,
            initialized: false,
            win: None,
            no_image_buffer: None,
            init_buffer: None,
            view_picture_buffer: None,
            unused_30: 0,
            bmp_view: None,
            album_list: None,
            title_edit: None,
            count_text: None,
            description_edit: None,
            unused_60: 0,
            size_in_button: None,
            prev_next_enabled: false,
            delete_empty_album: true,
            base_path: EngineString::new(),
            album_dirs: Vec::new(),
            album_dir: EngineString::new(),
            files: Vec::new(),
            current_file: EngineString::new(),
            rz_string_120: EngineString::new(),
            description: EngineString::new(),
            seed: 0,
            value_174: 30,
            extensions: vec![rz(".png"), rz(".jpg"), rz(".jpeg"), rz(".jp2"), rz(".gif"), rz(".bmp")],
            unused_190: 0,
            me: std::rc::Weak::new(),
        }
    }

    /// Interface IDs 1 (unknown) and the window-procedure interface return this object and add a reference.
    pub fn query_interface(&mut self, iid: u32) -> bool {
        if iid == IID_IGZUNKNOWN || iid == IID_IGZWINPROC {
            self.add_ref();
            true
        } else {
            false
        }
    }

    /// Increments the reference count and returns the new count.
    pub fn add_ref(&mut self) -> u32 {
        self.ref_count = self.ref_count.wrapping_add(1);
        self.ref_count
    }

    /// A count of 2 or more is decremented and returned; below 2 the object is destroyed and 0 is returned.
    /// In Rust the owner drops the object when this returns 0.
    pub fn release(&mut self) -> u32 {
        if self.ref_count >= 2 {
            self.ref_count -= 1;
            self.ref_count
        } else {
            0
        }
    }

    /// Builds the description file path: the drive, directory and file stem of the given path, plus `.txt`.
    pub fn get_path_for_description_file(&self, path: &EngineString, out: &mut EngineString) {
        *out = path_with_extension(path, DESCRIPTION_FILE_NAME_EXTENSION);
    }

    /// Builds the info file path: the drive, directory and file stem of the given path, plus `.info`.
    pub fn get_path_for_info_file(&self, path: &EngineString, out: &mut EngineString) {
        *out = path_with_extension(path, INFO_FILE_NAME_EXTENSION);
    }

    /// An empty description deletes the `.txt` file and returns true.
    /// Otherwise opens the file for writing, truncates it, writes the text and closes it; returns false if it cannot be opened.
    pub fn save_description_of_file_2(&self, path: &EngineString, text: &EngineString) -> bool {
        let mut file_path = EngineString::new();
        self.get_path_for_description_file(path, &mut file_path);
        if text.strlen() == 0 {
            let _ = DiskFile::delete(file_path.as_str());
            return true;
        }
        let mut file = DiskFile::with_path(file_path.as_str());
        if file.open(AccessMode::Write, CreateDisposition::CreateAlways, 1).is_err() {
            return false;
        }
        let _ = file.set_length(0);
        let _ = file.seek(std::io::SeekFrom::Start(0));
        let _ = file.write(text.as_str().as_bytes());
        file.close();
        true
    }

    /// With a description box and a current file, writes the box's text to the file under the base path, album directory and current file name, when it differs (byte comparison) from the saved text.
    /// Returns true unless it returned early.
    pub fn save_description_of_file(&mut self) -> bool {
        let Some(edit) = self.description_edit.clone() else { return false };
        if self.current_file.strlen() == 0 {
            return false;
        }
        let mut full = rz(self.base_path.as_str());
        full.append(self.album_dir.as_str());
        full.append(self.current_file.as_str());
        let text = rz(&edit.get_text_string());
        if text.as_str().as_bytes() != self.description.as_str().as_bytes() {
            self.description = rz(text.as_str());
            self.save_description_of_file_2(&full, &text);
        }
        true
    }

    /// With a count text box, shows `(index/count)` using index + 1 and the count, or an empty string when the count is 0.
    pub fn set_image_count_text(&self, index: u32, count: u32) {
        let Some(text) = &self.count_text else { return };
        let caption = if count != 0 { format!("({}/{})", index.wrapping_add(1), count) } else { String::new() };
        WinInterface::set_caption(&**text, &caption);
    }

    /// Clears the current file.
    /// The view is cleared, or with `show_placeholder` shows the 'no image' picture, loaded once and made transparent with the default background colour.
    /// Both text boxes are emptied and the count text is cleared.
    pub fn set_to_no_image_file(&mut self, show_placeholder: bool) {
        self.current_file = EngineString::new();
        if let Some(view) = self.bmp_view.clone() {
            if show_placeholder {
                if self.no_image_buffer.is_none() {
                    let (t, g, i) = NO_IMAGE_KEY;
                    let sl = ::av_lib::sl_buffer::SLBuffer::from_ids(t, g, i, 1, false);
                    self.no_image_buffer = sl.buffer.clone();
                    if let Some(buffer) = &self.no_image_buffer {
                        // WCM() is dereferenced without a check in the original.
                        let wcm = av_win::services::wcm().expect("RZ::WCM()");
                        buffer.set_transparency(wcm.default_color(NO_IMAGE_TRANSPARENT_COLOR_ID));
                    }
                }
                let image = self
                    .no_image_buffer
                    .clone()
                    .map(|b| Rc::new(av_win::graphic_bind::GBuf(b)) as Rc<dyn av_win::draw::BufferInterface>);
                view.set_bmp(image);
            } else {
                view.clear_bmp();
            }
        }
        if let Some(edit) = &self.title_edit {
            edit.set_text_string("", false);
        }
        if let Some(edit) = &self.description_edit {
            edit.set_text_string("", false);
        }
        self.set_image_count_text(0, 0);
    }

    /// Rereads the album directories under the base path, sorted stably and with '/' appended to each name.
    /// Keeps those whose name converts to an album name and that contain album entries.
    /// `changed` is set to true when a kept directory is new or the count differs.
    /// The list box is refilled and selects the current album or the first one; that one becomes the current album, with the current file set to empty and refreshed.
    /// Returns the number of albums.
    pub fn update_list_of_album_directories(&mut self, changed: &mut bool, require_images: bool) -> u32 {
        let mut dir = DirectoryListing::new("", false, false, false);
        let old_dirs: Vec<Vec<u8>> = self.album_dirs.iter().map(|d| d.as_str().as_bytes().to_vec()).collect();
        let mut selected_name: Vec<u8> = Vec::new();
        *changed = false;
        self.album_dirs.clear();
        if let Some(list) = &self.album_list {
            list.remove_all_strings();
        }
        dir.change_directory(self.base_path.as_str(), false);
        // ReadDirectoryDirectoryEntriesIntoStringList(list, 4): the subdirectories, without
        // "." and ".." (the DirectoryListing was built with both flags off).
        dir.read_directory_entries();
        let mut entries: Vec<EngineString> = dir
            .entries()
            .iter()
            .filter(|e| matches!(e.kind, EntryKind::Directory) && e.name != "." && e.name != "..")
            .map(|e| rz(&e.name))
            .collect();
        framework::libcxx::stable_sort(&mut entries, less);
        for entry in entries {
            let mut e = entry.as_str().as_bytes().to_vec();
            if e.is_empty() {
                continue;
            }
            if e[e.len() - 1] != b'/' {
                e.push(b'/');
            }
            let e_rz = string_from_bytes(&e);
            let Some(name) = self.convert_album_directory_name_to_album_name(&e_rz) else {
                continue;
            };
            if !self.album_directory_has_album_entries(&e_rz, require_images) {
                continue;
            }
            self.album_dirs.push(string_from_bytes(&e));
            if !old_dirs.contains(&e) {
                *changed = true;
            }
            if e == self.album_dir.as_str().as_bytes() {
                selected_name = name.as_str().as_bytes().to_vec();
            }
            if let Some(list) = &self.album_list {
                list.insert_string(name.as_str(), -2, 0);
            }
        }
        if self.album_dirs.len() != old_dirs.len() {
            *changed = true;
        }
        match self.album_list.clone() {
            Some(list) if !selected_name.is_empty() => {
                // GetIndexFromString leaves the int alone when the name is absent; the original's
                // int is then uninitialized (the name came from the list, so it is found).
                let index = list.get_index_from_string(&String::from_utf8_lossy(&selected_name)).unwrap_or(0);
                list.set_selection(index, false);
                list.put_index_in_view(index);
            }
            _ => {
                self.album_dir = EngineString::new();
                if let Some(first) = self.album_dirs.first() {
                    self.album_dir = rz(first.as_str());
                    self.set_image_count_text(0, self.files.len().trunc::<u32>());
                    self.set_current_file(&EngineString::new(), true);
                } else {
                    self.set_to_no_image_file(true);
                }
                if let Some(list) = self.album_list.clone() {
                    list.set_selection(0, false);
                    list.put_index_in_view(0);
                }
            }
        }
        self.album_dirs.len().trunc::<u32>()
    }

    /// Returns the part of the name before the first `--` (searched from index 1), provided that position is at most `len - 3`.
    /// The position is a 32-bit value (-1 when absent) compared against `len - 3` in 64 bits, so names of 1 or 2 bytes without `--` wrap and are taken whole.
    pub fn convert_album_directory_name_to_album_name(&self, dir: &EngineString) -> Option<EngineString> {
        let s = dir.as_str().as_bytes();
        let len = s.len();
        if len == 0 {
            return None;
        }
        let pos: u32 = s[1..].windows(2).position(|w| w == b"--").map_or(u32::MAX, |p| (p + 1).trunc::<u32>());
        if u64::from(pos) > (len as u64).wrapping_sub(3) {
            return None;
        }
        Some(string_from_bytes(&s[..len.min(pos as usize)]))
    }

    /// True when `base_path/dir/album.ini` exists and, if `require_images` is set, some `base_path/dir/*.png` entry exists.
    pub fn album_directory_has_album_entries(&self, dir: &EngineString, require_images: bool) -> bool {
        let mut pattern = rz(self.base_path.as_str());
        pattern.append(dir.as_str());
        let mut ini = rz(pattern.as_str());
        ini.append(ALBUM_INFO_FILE_NAME);
        pattern.append(GRAPHICS_FILE_FILTER);
        if !DiskFile::exists(ini.as_str()) {
            return false;
        }
        !require_images || DirectoryListing::does_any_entry_exist_that_matches_pattern(pattern.as_str())
    }

    /// With a base path and albums, ensures the list box has an album selected, then shows the current file if it still exists, otherwise the first file of the refreshed list.
    /// Returns false when there is no file.
    pub fn set_initial_file(&mut self) -> bool {
        if self.base_path.strlen() == 0 || self.album_dirs.is_empty() {
            return true;
        }
        if self.album_dir.strlen() == 0
            && let Some(list) = self.album_list.clone()
        {
            let selection = list.get_selection();
            if selection < 0 || self.album_dirs.len() as u64 <= selection.wrap::<u64>() {
                list.set_selection(0, true);
            }
        }
        let mut full = rz(self.base_path.as_str());
        full.append(self.album_dir.as_str());
        full.append(self.current_file.as_str());
        let keep = !self.files.is_empty() && self.current_file.strlen() != 0 && DiskFile::exists(full.as_str());
        if !keep {
            self.refresh_graphic_list(None);
            let Some(first) = self.files.first() else { return false };
            self.current_file = rz(first.as_str());
        }
        let name = rz(self.current_file.as_str());
        self.current_file = EngineString::new();
        self.set_image_count_text(0, self.files.len().trunc::<u32>());
        self.set_current_file(&name, false)
    }

    /// Saves the description of the old file, optionally refreshes the list, then shows `name` (or the first file when `name` is empty).
    /// Shows the picture from file, the `.info` information in the title box, and the `.txt` description.
    /// Enables the delete button when any file exists, and the previous/next buttons when there are two or more files.
    /// Returns false when `name` does not exist or there is no file.
    pub fn set_current_file(&mut self, name: &EngineString, refresh: bool) -> bool {
        let mut name_copy = name.as_str().as_bytes().to_vec();
        let mut full = self.base_path.as_str().as_bytes().to_vec();
        full.extend_from_slice(self.album_dir.as_str().as_bytes());
        full.extend_from_slice(&name_copy);
        if !name_copy.is_empty() && !DiskFile::exists(&String::from_utf8_lossy(&full)) {
            return false;
        }
        // AutoCursor(15): the wait cursor while the image loads (no port of AutoCursor yet;
        // only the cursor shape differs).
        self.save_description_of_file();
        if refresh {
            self.refresh_graphic_list(None);
        }
        if name_copy.is_empty() {
            let Some(first) = self.files.first() else { return false };
            name_copy = first.as_str().as_bytes().to_vec();
            full.extend_from_slice(&name_copy);
        }
        self.current_file = string_from_bytes(&name_copy);
        let full = string_from_bytes(&full);
        // The original calls `bmp_view` without a null check.
        let view = self.bmp_view.clone().expect("cSC4WinSnapshotAlbum +0x38");
        view.set_bmp_from_file(&full);
        self.rz_string_120 = rz(full.as_str());
        if let Some(edit) = self.title_edit.clone() {
            let mut info = EngineString::new();
            self.get_information_of_standard_file(&full, &mut info);
            edit.set_text_string(info.as_str(), false);
        }
        if let Some(edit) = self.description_edit.clone() {
            let mut description = EngineString::new();
            self.get_description_of_file(&full, &mut description);
            self.description = description;
            edit.set_text_string(self.description.as_str(), false);
        }
        let count = self.files.len();
        // The original calls `win` without a null check.
        let win = self.win.clone().expect("cSC4WinSnapshotAlbum +0x10");
        if let Some(button) = win.get_child_window_from_id(BUTTON_DELETE_ID) {
            button.set_flag(WIN_FLAG_ENABLED, count != 0);
        }
        let enable = if count >= 2 {
            (!self.prev_next_enabled).then_some(true)
        } else {
            self.prev_next_enabled.then_some(false)
        };
        if let Some(on) = enable {
            self.prev_next_enabled = on;
            for id in [BUTTON_PREVIOUS_ID, BUTTON_NEXT_ID] {
                if let Some(button) = win.get_child_window_from_id(id) {
                    button.set_flag(WIN_FLAG_ENABLED, on);
                }
            }
        }
        true
    }

    /// Writes into `out` the information lines of the image's `.info` file: reads it in 512-byte chunks, de-obfuscates it, and splits it into eleven newline-separated tokens.
    /// This happens only when the first token is `SanityCheck`. Then a newline, the file's path name and a newline are appended.
    /// Returns false only when the `.info` file cannot be opened.
    pub fn get_information_of_standard_file(&self, path: &EngineString, out: &mut EngineString) -> bool {
        let mut info_path = EngineString::new();
        self.get_path_for_info_file(path, &mut info_path);
        let mut text: Vec<u8> = Vec::new();
        let mut file = DiskFile::with_path(info_path.as_str());
        let opened = file.open(AccessMode::Read, CreateDisposition::OpenExisting, 1).is_ok();
        if opened {
            let mut data = Vec::new();
            let mut chunk = [0u8; 512];
            loop {
                match file.read(&mut chunk) {
                    Ok(n) if n != 0 => data.extend_from_slice(&chunk[..n]),
                    _ => break,
                }
            }
            file.close();
            let mut plain = Vec::new();
            Self::un_obfuscate_data(&data, &mut plain);
            let tokens: Vec<Vec<u8>> =
                (0..11).map(|_| av_win::controls::tooltip::split_token(&mut plain, b"\n")).collect();
            if tokens[0] == SANITY_CHECK_STRING.as_bytes() {
                append_standard_file_info(&tokens, &mut text);
            }
        }
        let (_drive, _dir, fname, ext) = splitpath(path.as_str().as_bytes());
        text.push(b'\n');
        text.extend_from_slice(&fname);
        text.extend_from_slice(&ext);
        text.push(b'\n');
        *out = string_from_bytes(&text);
        opened
    }

    /// Deletes the album's `*.png`, `*.info` and `*.txt` files and `album.ini`, and removes the directory itself if no files remain.
    /// Then refreshes the album list. Always returns false.
    pub fn delete_album(&mut self, index: u32) -> bool {
        if index as usize >= self.album_dirs.len() {
            return false;
        }
        let mut path = rz(self.base_path.as_str());
        path.append(self.album_dirs[index as usize].as_str());
        let mut dir = DirectoryListing::new("", false, false, false);
        dir.change_directory(path.as_str(), false);
        for filter in [GRAPHICS_FILE_FILTER, INFO_FILE_FILTER, DESCRIPTION_FILE_FILTER] {
            for entry in read_file_entries(&mut dir, filter) {
                let mut file = rz(path.as_str());
                file.append(entry.as_str());
                let _ = DiskFile::delete(file.as_str());
            }
        }
        let mut ini = rz(path.as_str());
        ini.append(ALBUM_INFO_FILE_NAME);
        let _ = DiskFile::delete(ini.as_str());
        if read_file_entries(&mut dir, "*.*").is_empty() {
            DirectoryListing::remove_directory(path.as_str());
        }
        let mut changed = false;
        self.update_list_of_album_directories(&mut changed, true);
        false
    }

    /// Finds the index of the current file in the list (case-insensitive match; the list size when not found), and the list size.
    pub fn set_image_count_text_2(&self) {
        let mut index = 0u32;
        for file in &self.files {
            if file.is_equal(&self.current_file, false) {
                break;
            }
            index += 1;
        }
        self.set_image_count_text(index, self.files.len().trunc::<u32>());
    }

    /// Rereads the files of the current album (the list box selection when none is set), sorted.
    /// Keeps names whose extension matches one of the accepted extensions, compared case-insensitively over the shorter length, so names without an extension are kept.
    /// `changed` is set to true when the old and new lists differ in size or are equal, and false when an element differs.
    pub fn refresh_graphic_list(&mut self, changed: Option<&mut bool>) -> bool {
        if self.base_path.strlen() == 0 {
            return true;
        }
        if let Some(win) = &self.win
            && !win.is_visible()
        {
            return true;
        }
        let mut dir = DirectoryListing::new("", false, false, false);
        if self.album_dir.strlen() == 0 {
            let Some(list) = self.album_list.clone() else { return false };
            if list.get_line_count() == 0 {
                self.set_to_no_image_file(true);
                return false;
            }
            let selection = list.get_selection();
            self.album_dir = rz(self.album_dirs[selection.wrap::<usize>()].as_str());
        }
        let old_files: Option<Vec<EngineString>> = match &changed {
            Some(_) => Some(self.files.iter().map(|f| rz(f.as_str())).collect()),
            None => None,
        };
        let mut changed = changed;
        if let Some(flag) = changed.as_deref_mut() {
            *flag = false;
        }
        self.files.clear();
        let mut path = rz(self.base_path.as_str());
        path.append(self.album_dir.as_str());
        dir.change_directory(path.as_str(), false);
        self.files = read_file_entries(&mut dir, "");
        framework::libcxx::stable_sort(&mut self.files, less);
        if self.files.is_empty() {
            if let Some(list) = self.album_list.clone() {
                let selection = list.get_selection();
                self.delete_album(selection.cast_unsigned());
            }
            self.set_to_no_image_file(true);
        } else {
            let extensions: Vec<Vec<u8>> = self.extensions.iter().map(|e| e.as_str().as_bytes().to_vec()).collect();
            self.files.retain(|file| {
                let ext = get_path_extension(file.as_str());
                let ext = ext.as_bytes();
                extensions.iter().any(|known| {
                    let n = ext.len().min(known.len());
                    known[..n].eq_ignore_ascii_case(&ext[..n])
                })
            });
            self.set_image_count_text_2();
        }
        if let (Some(flag), Some(old)) = (changed, old_files) {
            *flag = if old.len() == self.files.len() {
                old.iter().zip(&self.files).all(|(a, b)| a.as_str().as_bytes() == b.as_str().as_bytes())
            } else {
                true
            };
        }
        true
    }

    /// Reads the `.txt` description in 512-byte chunks.
    /// If it is missing, uses the 'no description' localised text and returns false.
    pub fn get_description_of_file(&self, path: &EngineString, out: &mut EngineString) -> bool {
        let mut file_path = EngineString::new();
        self.get_path_for_description_file(path, &mut file_path);
        *out = EngineString::new();
        let mut file = DiskFile::with_path(file_path.as_str());
        if file.open(AccessMode::Read, CreateDisposition::OpenExisting, 1).is_err() {
            let (group, instance) = NO_DESCRIPTION_STRING;
            ::av_lib::sl_string::load_string(out, group, instance, None);
            return false;
        }
        let mut bytes = Vec::new();
        let mut chunk = [0u8; 512];
        loop {
            match file.read(&mut chunk) {
                Ok(n) if n != 0 => bytes.extend_from_slice(&chunk[..n]),
                _ => break,
            }
        }
        file.close();
        *out = string_from_bytes(&bytes);
        true
    }

    /// XORs every byte with 0x7b. Works on bytes, since the result need not be UTF-8.
    pub fn un_obfuscate_data(src: &[u8], dst: &mut Vec<u8>) -> bool {
        *dst = src.iter().map(|b| b ^ 0x7b).collect();
        true
    }
}

/// The first line a valid `.info` file must start with.
pub const SANITY_CHECK_STRING: &str = "SanityCheck";

use framework::cast::*;
use framework::x86::cvttss2si;

/// Window flag 2 (enabled), used when enabling buttons in the current file display.
const WIN_FLAG_ENABLED: u32 = 2;
/// The delete button whose enabled flag follows "any file" (`SetCurrentFile`, -1433611975).
pub const BUTTON_DELETE_ID: u32 = 0xaa8c_d139;
/// The previous/next buttons enabled with two or more files (`SetCurrentFile`, 1787613727 and
/// -1433611683).
pub const BUTTON_PREVIOUS_ID: u32 = 0x6a8c_d21f;
pub const BUTTON_NEXT_ID: u32 = 0xaa8c_d25d;
/// `LoadString` group of the `.info` lines (`GetInformationOfStandardFile`, 1780686506) and the
/// instances of the five lines (-359371010 .. -359371014).
pub const INFO_STRING_GROUP: u32 = 0x6a23_1eaa;
pub const INFO_STRING_INSTANCES: [u32; 5] = [0xea94_6efe, 0xea94_6efd, 0xea94_6efc, 0xea94_6efb, 0xea94_6efa];

/// Appends the five lines of a valid `.info` file, each a localised format string filled with one argument, followed by a newline.
/// Arguments come from tokens 2 and 3; token 4 is a day number shown as month, day and year relative to the simulation start year; token 6 is used as is; token 7 is parsed as an integer and formatted as money.
fn append_standard_file_info(tokens: &[Vec<u8>], text: &mut Vec<u8>) {
    let line = |instance: u32, arg: &[u8], text: &mut Vec<u8>| {
        let mut format = EngineString::new();
        ::av_lib::sl_string::load_string(&mut format, INFO_STRING_GROUP, instance, None);
        text.extend_from_slice(&sprintf_str(&format, arg));
        text.push(b'\n');
    };
    line(INFO_STRING_INSTANCES[0], &tokens[2], text);
    line(INFO_STRING_INSTANCES[1], &tokens[3], text);
    let date = framework::date::JulianDate::from_jday(c_atoi(&tokens[4]).cast_unsigned());
    let (month, day, year) = date.mdy();
    let start_year = sim_start_year();
    let year = year.cast_signed();
    // Year arithmetic in 32-bit wrapping: `v30 = start - 1 - year`, `v35 = year + max(v30, -10001) + 10000 - start`, and the argument is `(v35 as u32) % 10000 - v35 + (year - start)`.
    let base_year = start_year.wrapping_sub(1).wrapping_sub(year);
    let wrapped_year = year.wrapping_add(base_year.max(-10001)).wrapping_add(10000).wrapping_sub(start_year);
    let relative = ((wrapped_year.cast_unsigned()) % 10000)
        .wrapping_sub(wrapped_year.cast_unsigned())
        .wrapping_add(year.wrapping_sub(start_year).cast_unsigned());
    let date_text = lm_date_text(month, day, relative);
    line(INFO_STRING_INSTANCES[2], date_text.as_str().as_bytes(), text);
    line(INFO_STRING_INSTANCES[3], &tokens[6], text);
    let money = crate::budget_ui_win_proc::make_money_string(i64::from(c_atoi(&tokens[7])));
    line(INFO_STRING_INSTANCES[4], money.as_str().as_bytes(), text);
}

/// atoi: optional blanks and sign, then decimal digits (32-bit wrapping like the libc's).
fn c_atoi(s: &[u8]) -> i32 {
    let mut i = 0;
    while i < s.len() && matches!(s[i], b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c) {
        i += 1;
    }
    let negative = i < s.len() && s[i] == b'-';
    if i < s.len() && (s[i] == b'-' || s[i] == b'+') {
        i += 1;
    }
    let mut n: i32 = 0;
    while i < s.len() && s[i].is_ascii_digit() {
        n = n.wrapping_mul(10).wrapping_add(i32::from(s[i] - b'0'));
        i += 1;
    }
    if negative { n.wrapping_neg() } else { n }
}

/// Formats a string with a single C-string argument.
/// The five lines reuse one buffer, so a `%n` would record the previous line's length; the formats in use contain no `%n`, so 0 is passed.
fn sprintf_str(format: &EngineString, c_str: &[u8]) -> Vec<u8> {
    framework::string::sprintf(0, format.as_str().as_bytes(), &[framework::string::SprintfArg::Str(c_str)])
}

/// The locale's date text for the month, day and year
/// (`av_win::controls::value_support::language_utility`; the original does not test the null).
fn lm_date_text(month: u32, day: u32, year: u32) -> EngineString {
    let lu = av_win::controls::value_support::language_utility()
        .expect("RZ::LM()->GetLanguageUtility(0) null (the original does not test it)");
    let mut s = String::new();
    lu.make_date_string(month.cast_signed(), day.cast_signed(), year, &mut s, 0);
    EngineString::from_str(&s)
}

/// Reads the simulation start year from the sim start date.
/// The date is initialised without reading the clock, since the lookup overwrites it with 1 January 2000 straight after.
fn sim_start_year() -> i32 {
    let d = framework::date::SharedDate::default();
    crate::simulator::Simulator::get_sim_start_date_static(&d);
    framework::date::DateInterface::year(&d).cast_signed()
}

#[cfg(test)]
mod tests_t_sim_17 {
    /// The simulation start date is fixed at 1 January 2000, so the snapshot info reads year 2000.
    #[test]
    fn t_sim_17_sim_start_year_is_2000() {
        assert_eq!(super::sim_start_year(), 0x7d0);
    }
}

// ---- R4-O1-06c ----

/// Default extension for viewer graphics files.
pub const GRAPHICS_FILE_NAME_EXTENSION: &str = ".png";
/// Format for album directory names: `%s--%u` (name, `--`, number).
pub const ALBUM_NAME_FORMAT: &str = "%s--%u";
/// Format for album directory paths: `%s%s--%u`.
pub const ALBUM_PATH_FORMAT: &str = "%s%s--%u";
/// Mask for the modal flag checked when ending a dialog.
const END_DIALOG_MODAL_FLAG: u32 = 0x1000;
/// Message type posted to a modal window when ending a dialog.
const END_DIALOG_MODAL_MSG: u32 = 0xf;
/// Message type sent to the parent when ending a dialog.
const END_DIALOG_PARENT_MSG: u32 = 1;
/// The dialog result of `end_dialog` (`on_button_activated`, `DoWinMsg`: 1119339347).
pub const DIALOG_RESULT_CLOSE: u32 = 0x42b7_c353;
/// The OK and close buttons of `on_button_activated` (0x42b7c353, -1433611958).
pub const BUTTON_OK_ID: u32 = 0x42b7_c353;
pub const BUTTON_CLOSE_ID: u32 = 0xaa8c_d14a;
/// The "size in" button (1250743126) and the two "size out" buttons (1250743125, 1787613730).
pub const BUTTON_SIZE_IN_ID: u32 = 0x4a8c_d356;
pub const BUTTON_SIZE_OUT_ID: u32 = 0x4a8c_d355;
pub const BUTTON_SIZE_OUT_2_ID: u32 = 0x6a8c_d222;
/// The frames the image view moves between (`GetChildWindowFromIDRecursive` 177001455 and
/// 177001471, `on_button_activated` and `on_shutdown`).
pub const FRAME_SIZE_IN_ID: u32 = 0x0a8c_d3ef;
pub const FRAME_SIZE_OUT_ID: u32 = 0x0a8c_d3ff;
/// `DoWinMsg`'s command messages: a button (0x287259f6) and a list-box selection (0x8710e0f).
pub const MSG_BUTTON_COMMAND: u64 = 0x2872_59f6;
pub const MSG_LIST_SELECTION: u64 = 0x0871_0e0f;
/// `DoWinMsg` 0x9127484a and its picture (cSLBuffer(-2056397908, 1184892592, 626566348, 1, 0)).
pub const MSG_REFRESH_VIEW: u32 = 0x9127_484a;
pub const VIEW_PICTURE_KEY: (u32, u32, u32) = (0x856d_dbac, 0x46a0_06b0, 0x2558_a4cc);
/// `DeleteCurrentGraphic`'s error dialog: cSLString(0x6a231eaa, 0xaa56dd9d) and (.., 0x4a56ddc0).
pub const DELETE_FAILED_TITLE: (u32, u32) = (0x6a23_1eaa, 0xaa56_dd9d);
pub const DELETE_FAILED_TEXT: (u32, u32) = (0x6a23_1eaa, 0x4a56_ddc0);
/// The album number used when no city is set.
pub const NO_CITY_ALBUM_NUMBER: u32 = 0x1000_0000;

/// Formats the album directory name as `%s--%u`; `%s` stops at a NUL byte.
fn album_dir_name(name: &EngineString, number: u32) -> Vec<u8> {
    let mut out = c_str_bytes(name.as_str().as_bytes()).to_vec();
    out.extend_from_slice(format!("--{number}").as_bytes());
    out
}

fn c_str_bytes(s: &[u8]) -> &[u8] {
    match s.iter().position(|&b| b == 0) {
        Some(n) => &s[..n],
        None => s,
    }
}

/// Shows a generic notification dialog with the given title and text string keys, using the window manager and the services for popup dialogs, window creation and auto game pause.
fn generic_notification_dialog(title: (u32, u32), text: (u32, u32)) -> bool {
    let t = ::av_lib::sl_string::SLString::from_ids(title.0, title.1, true);
    let x = ::av_lib::sl_string::SLString::from_ids(text.0, text.1, true);
    let game = ::av_lib::utility::GameServices::get();
    let wm = av_win::services::wm().expect("RZ::WM()");
    let util = game.util();
    let svc = ::av_advisors::n_ui::DialogServices { util, wm: &wm };
    ::av_advisors::n_ui::generic_notification_dialog(&svc, &t.string, &x.string)
}

/// Checks whether the whole byte slice is valid text in the given code page.
fn is_string_valid(bytes: &[u8], code_page: i32) -> bool {
    framework::xglobal::is_string_valid(bytes, bytes.len().trunc::<u32>(), code_page)
}

/// Makes a valid file name from `src` into `dst`, with no extra set of allowed characters.
fn make_file_name_valid(src: &EngineString, dst: &mut EngineString) {
    framework::file::make_file_name_valid(src, dst, None);
}

/// Builds a temporary file name in `dir` from the given name and extension.
fn make_temp_file_name(dir: &EngineString, name: &mut EngineString, ext: &EngineString) -> bool {
    framework::file::make_temp_file_name(dir, name, Some(ext))
}

/// Gets the directory part of a path.
fn get_path_directory(path: &EngineString, out: &mut EngineString) {
    framework::file::get_path_directory(path, out);
}

/// Gets the file name part of a path, with or without its extension as requested.
fn get_path_name(path: &EngineString, out: &mut EngineString, with_extension: bool) {
    framework::file::get_path_name(path, out, with_extension);
}

/// Copies `src` to `dst`; the bool flag controls overwriting.
fn file_copy(src: &EngineString, dst: &EngineString, overwrite: bool) -> bool {
    framework::file::copy(src, dst, overwrite)
}

/// Builds the simulation date as text for file names: month, day and year, with the year counted from the simulation start date using 32-bit wrapping.
/// Returns None when the language utility is unavailable.
fn sim_date_text_for_file_name(sim: &dyn av_iface::SimulatorInterface) -> Option<EngineString> {
    use framework::date::DateInterface as _;
    let lu = av_win::controls::value_support::language_utility()?;
    let d = sim.get_sim_date().expect("GetSimDate null (the original does not test it)");
    let start = framework::date::SharedDate::new(0);
    sim.get_sim_start_date(&start);
    let year = d.year().cast_signed();
    let start_year = start.year().cast_signed();
    let base_year = start_year.wrapping_sub(1).wrapping_sub(year);
    let wrapped_year = year.wrapping_add(base_year.max(-10001)).wrapping_add(10000).wrapping_sub(start_year);
    let relative = ((wrapped_year.cast_unsigned()) % 10000)
        .wrapping_sub(wrapped_year.cast_unsigned())
        .wrapping_add(year.wrapping_sub(start_year).cast_unsigned());
    let mut s = String::new();
    lu.make_date_string(d.month().cast_signed(), d.day_of_month().cast_signed(), relative, &mut s, 4);
    Some(EngineString::from_str(&s))
}

/// Creates the file at `path` if it does not exist, opening it read/write with mode 0600 and without truncating existing content, then closes it.
fn file_create(path: &EngineString) -> bool {
    framework::os::create_file(path.as_str().as_bytes())
}

impl WinSnapshotAlbum {
    /// Runs the album as a modal dialog. Pauses the simulation and the app clock, restores the saved positions of the two image frames and the album window, runs the modal loop, then saves the album window's position.
    /// The album window is assumed to be present.
    pub fn do_modal_win(&mut self) {
        Self::do_modal_win_on(self.win.clone());
    }

    /// Runs the modal loop on the album window, which is taken out first so it is not borrowed while the loop delivers its messages to the album's window procedure.
    pub fn do_modal_win_on(win: Option<Rc<dyn WinInterface>>) {
        let _pause = ::av_lib::utility::GameAutoPause::new(false, false, true, true);
        let win = win.expect("DoModalWin: cSC4WinSnapshotAlbum +0x10");
        let saver = ctx().win_location_saver();
        let frame_in = win.get_child_window_from_id_recursive(FRAME_SIZE_IN_ID);
        saver.restore_window_location(frame_in.as_ref(), true);
        let frame_out = win.get_child_window_from_id_recursive(FRAME_SIZE_OUT_ID);
        saver.restore_window_location(frame_out.as_ref(), true);
        saver.restore_window_location(Some(&win), true);
        let wm = win.get_window_manager().expect("DoModalWin: cIGZWinMgr (+0x30)");
        wm.do_modal_win(&win);
        saver.save_window_location(Some(&win));
    }

    /// Ends the dialog with a result. For a modal window, posts a close message carrying the result to the window manager, then posts a notification to the parent.
    /// Always returns true; the caller handles the null-window case.
    pub fn end_dialog(&mut self, win: &dyn WinInterface, result: u32) -> bool {
        Self::end_dialog_on(win, result)
    }

    /// Body of `end_dialog`; uses no album state.
    fn end_dialog_on(win: &dyn WinInterface, result: u32) -> bool {
        let wm = win.get_window_manager().expect("end_dialog: cIGZWinMgr (+0x30)");
        let handle = win.win().handle();
        if win.get_flag(END_DIALOG_MODAL_FLAG) {
            wm.win_msg_post(END_DIALOG_MODAL_MSG, handle, u64::from(result));
        }
        let parent = win.get_parent_win();
        wm.post_message_to_target5(parent.as_ref(), END_DIALOG_PARENT_MSG, handle, 0, 0);
        true
    }

    /// Shuts the album down once: clears the file list and album directories, saves the locations of both image frames, and releases all window and buffer members.
    /// The window and the location saver are used without checks.
    pub fn on_shutdown(&mut self) -> bool {
        if !self.initialized {
            return true;
        }
        self.initialized = false;
        self.files.clear();
        self.album_dirs.clear();
        let win = self.win.clone().expect("cSC4WinSnapshotAlbum +0x10");
        let saver = ctx().win_location_saver();
        let frame = win.get_child_window_from_id_recursive(FRAME_SIZE_OUT_ID);
        saver.save_window_location(frame.as_ref());
        let frame = win.get_child_window_from_id_recursive(FRAME_SIZE_IN_ID);
        saver.save_window_location(frame.as_ref());
        self.win = None;
        self.no_image_buffer = None;
        self.init_buffer = None;
        self.view_picture_buffer = None;
        self.unused_30 = 0;
        self.bmp_view = None;
        self.album_list = None;
        self.title_edit = None;
        self.count_text = None;
        self.description_edit = None;
        self.unused_60 = 0;
        self.size_in_button = None;
        true
    }

    /// Makes the named graphic current if its file exists in the current album directory. Loads the image into the view (without a check), stores its full path, shows the `.info` lines in the title box and the `.txt` description in the description box, then updates the count text.
    /// Returns false if the file does not exist.
    pub fn go_to_graphic(&mut self, name: &EngineString) -> bool {
        let mut full = self.base_path.as_str().as_bytes().to_vec();
        full.extend_from_slice(self.album_dir.as_str().as_bytes());
        full.extend_from_slice(name.as_str().as_bytes());
        if !DiskFile::exists(&String::from_utf8_lossy(&full)) {
            return false;
        }
        self.current_file = rz(name.as_str());
        let mut full = self.base_path.as_str().as_bytes().to_vec();
        full.extend_from_slice(self.album_dir.as_str().as_bytes());
        full.extend_from_slice(self.current_file.as_str().as_bytes());
        let full = string_from_bytes(&full);
        let view = self.bmp_view.clone().expect("cSC4WinSnapshotAlbum +0x38");
        view.set_bmp_from_file(&full);
        self.rz_string_120 = rz(full.as_str());
        if let Some(edit) = self.title_edit.clone() {
            let mut info = EngineString::new();
            self.get_information_of_standard_file(&full, &mut info);
            edit.set_text_string(info.as_str(), false);
        }
        if let Some(edit) = self.description_edit.clone() {
            let mut description = EngineString::new();
            self.get_description_of_file(&full, &mut description);
            self.description = description;
            edit.set_text_string(self.description.as_str(), false);
        }
        self.set_image_count_text_2();
        true
    }

    /// Moves to the next graphic in the album, wrapping to the first. With no current file, refreshes the list and takes the first file as current, so the second one is shown.
    /// Returns false when there is no view. Temporarily changes the cursor shape during the change.
    pub fn go_to_next_graphic(&mut self) -> bool {
        if self.bmp_view.is_none() {
            return false;
        }
        if self.current_file.strlen() == 0 || self.files.is_empty() {
            self.refresh_graphic_list(None);
            if self.files.is_empty() {
                self.set_to_no_image_file(true);
                return false;
            }
            self.current_file = rz(self.files[0].as_str());
        }
        self.save_description_of_file();
        let current = self.current_file.as_str().as_bytes().to_vec();
        let mut index = self
            .files
            .iter()
            .position(|f| f.as_str().as_bytes() == current.as_slice())
            .map_or(self.files.len(), |i| i + 1);
        if index >= self.files.len() {
            if self.files.is_empty() {
                return false;
            }
            index = 0;
        }
        self.set_image_count_text(index.trunc::<u32>(), self.files.len().trunc::<u32>());
        let next = rz(self.files[index].as_str());
        self.go_to_graphic(&next)
    }

    /// Moves to the previous graphic: the file before the current one (matched from the end of the list), wrapping to the last.
    /// If there is no view, no files or no current file, falls back to `go_to_next_graphic`.
    pub fn go_to_previous_graphic(&mut self) -> bool {
        if self.bmp_view.is_none() {
            return false;
        }
        let count = self.files.len();
        if count == 0 || self.current_file.strlen() == 0 {
            return self.go_to_next_graphic();
        }
        self.save_description_of_file();
        let current = self.current_file.as_str().as_bytes().to_vec();
        let found = self.files.iter().rposition(|f| f.as_str().as_bytes() == current.as_slice());
        let index = match found {
            Some(i) if i > 0 => i - 1,
            _ => count - 1,
        };
        self.set_image_count_text(index.trunc::<u32>(), count.trunc::<u32>());
        let previous = rz(self.files[index].as_str());
        self.go_to_graphic(&previous)
    }

    /// Deletes the current image and its `.info` and `.txt` files. If the image cannot be removed, shows an error and returns false.
    /// With two or more files, moves to the next one, removes the name from the list (all equal entries) and refreshes. When only one file is left, disables the previous and next buttons.
    /// With fewer files, clears the list, shows 'no image' and marks the album selected in the album list for deletion.
    pub fn delete_current_graphic(&mut self) -> bool {
        if self.bmp_view.is_none() || self.current_file.strlen() == 0 {
            return false;
        }
        let name = rz(self.current_file.as_str());
        let mut full = rz(self.base_path.as_str());
        full.append(self.album_dir.as_str());
        full.append(name.as_str());
        if DiskFile::delete(full.as_str()).is_err() {
            generic_notification_dialog(DELETE_FAILED_TITLE, DELETE_FAILED_TEXT);
            return false;
        }
        let mut path = EngineString::new();
        self.get_path_for_info_file(&full, &mut path);
        let _ = DiskFile::delete(path.as_str());
        self.get_path_for_description_file(&full, &mut path);
        let _ = DiskFile::delete(path.as_str());
        if self.files.len() >= 2 {
            self.go_to_next_graphic();
            let bytes = name.as_str().as_bytes().to_vec();
            self.files.retain(|f| f.as_str().as_bytes() != bytes.as_slice());
            self.refresh_graphic_list(None);
            if self.files.len() <= 1 && self.prev_next_enabled {
                self.prev_next_enabled = false;
                let win = self.win.clone().expect("cSC4WinSnapshotAlbum +0x10");
                for id in [BUTTON_PREVIOUS_ID, BUTTON_NEXT_ID] {
                    if let Some(button) = win.get_child_window_from_id(id) {
                        button.set_flag(WIN_FLAG_ENABLED, false);
                    }
                }
            }
        } else {
            self.files.clear();
            self.set_to_no_image_file(true);
            if self.delete_empty_album
                && let Some(list) = self.album_list.clone()
            {
                let selection = list.get_selection();
                self.delete_album(selection.cast_unsigned());
            }
        }
        true
    }

    /// Handles button presses: delete, OK/close (saves the description and ends the dialog), next, previous, and the size buttons.
    /// The size buttons move the view between the two image frames, update the size setting and, when the view's flag is set, reload the current file.
    /// The frames are used without checks.
    pub fn on_button_activated(&mut self, win: &dyn WinInterface, id: u32) -> bool {
        match id {
            BUTTON_DELETE_ID => {
                self.delete_current_graphic();
            }
            BUTTON_OK_ID | BUTTON_CLOSE_ID => {
                self.save_description_of_file();
                self.end_dialog(win, DIALOG_RESULT_CLOSE);
            }
            BUTTON_NEXT_ID => {
                self.go_to_next_graphic();
            }
            BUTTON_PREVIOUS_ID => {
                self.go_to_previous_graphic();
            }
            BUTTON_SIZE_IN_ID => self.move_view(win, FRAME_SIZE_IN_ID, FRAME_SIZE_OUT_ID, true),
            BUTTON_SIZE_OUT_ID | BUTTON_SIZE_OUT_2_ID => {
                self.move_view(win, FRAME_SIZE_OUT_ID, FRAME_SIZE_IN_ID, false);
            }
            _ => return false,
        }
        true
    }

    /// For a size change: hides the `from` frame, moves the view to `to`, then shows `to`.
    /// Removing or adding a null view is skipped.
    fn move_view(&mut self, win: &dyn WinInterface, from: u32, to: u32, size_in: bool) {
        let frame = |id: u32| win.get_child_window_from_id_recursive(id).expect("snapshot frame");
        frame(from).hide_window();
        let view: Option<av_win::win::WinRef> = self.bmp_view.as_ref().map(|v| v.view.clone() as av_win::win::WinRef);
        if let Some(v) = &view {
            frame(from).child_remove(v);
            frame(to).child_add(v);
        }
        frame(to).show_window();
        if let Some(extra) = self.bmp_view.clone() {
            extra.set_size_in_out(size_in);
            if extra.st.borrow().should_fit_image_at_size_in {
                let name = rz(self.current_file.as_str());
                self.set_current_file(&name, false);
            }
        }
    }

    /// Switches to the album at `index`; returns false if it is past the album count.
    /// Otherwise saves the description, selects the album in the list if it is not already selected (without a check), makes it current, refreshes the files and shows the first one, or 'no image'.
    pub fn go_to_album(&mut self, index: u32) -> bool {
        if index as usize >= self.album_dirs.len() {
            return false;
        }
        self.save_description_of_file();
        let list = self.album_list.clone().expect("cSC4WinSnapshotAlbum +0x40");
        if list.get_selection().cast_unsigned() != index {
            list.set_selection(index.cast_signed(), false);
        }
        self.album_dir = rz(self.album_dirs[index as usize].as_str());
        self.refresh_graphic_list(None);
        if self.files.is_empty() {
            self.set_to_no_image_file(true);
            return true;
        }
        self.set_image_count_text(0, self.files.len().trunc::<u32>());
        let first = rz(self.files[0].as_str());
        self.set_current_file(&first, false);
        true
    }

    /// Handles window messages: minimum size 100x100 and maximum 1000x1000; Enter or 's' with modifier 4 and Escape close the dialog.
    /// A refresh message updates the view: reloads the current file when its flag is set, loads the picture once when the parameter is zero, and brings the view to the front.
    /// Also handles shutdown, layout, and the button and album-list commands. The window is always present.
    pub fn do_win_msg(
        &mut self,
        win: &dyn WinInterface,
        msg_type: u32,
        p1: u64,
        p2: u64,
        _p3: u64,
        obj: Option<&av_win::message::WinPayload>,
    ) -> bool {
        use av_win::controls::r#gen::msg_type as mt;
        match msg_type {
            mt::GET_SIZE_LIMITS => return Self::do_win_msg_size_limits(obj),
            5 => return Self::do_win_msg_key(win, p1, p2),
            MSG_REFRESH_VIEW => {
                let Some(extra) = self.bmp_view.clone() else { return true };
                if extra.st.borrow().should_fit_image_at_size_in {
                    let name = rz(self.current_file.as_str());
                    self.set_current_file(&name, false);
                }
                if p2 == 0 && self.view_picture_buffer.is_none() {
                    let (t, g, i) = VIEW_PICTURE_KEY;
                    let sl = ::av_lib::sl_buffer::SLBuffer::from_ids(t, g, i, 1, false);
                    self.view_picture_buffer = sl.buffer.clone();
                }
                WinInterface::pull_to_front(&*extra.view);
                return true;
            }
            mt::SHUTDOWN => {
                self.on_shutdown();
            }
            mt::LAYOUT => {}
            3 => {
                if p1 == MSG_BUTTON_COMMAND {
                    return self.on_button_activated(win, p2.trunc::<u32>());
                }
                let Some(list) = self.album_list.clone() else { return false };
                if p1 != MSG_LIST_SELECTION {
                    return false;
                }
                if u64::from(list.as_igzwin().get_id()) != p2 {
                    return false;
                }
                let selection = list.get_selection();
                self.go_to_album(selection.cast_unsigned());
            }
            _ => return false,
        }
        true
    }

    /// Handles the size-limit message: sets the minimum size to 100x100 and the maximum to 1000x1000, and returns false when there is no payload.
    /// Uses no album state.
    fn do_win_msg_size_limits(obj: Option<&av_win::message::WinPayload>) -> bool {
        let Some(rects) = av_win::controls::r#gen::WinProcRects::of_obj(obj) else {
            return false;
        };
        rects.p1.set(framework::math::Rect { left: 100, top: 100, right: 1000, bottom: 1000 });
        true
    }

    /// Handles key input: Enter or 's' with modifier 4, or Escape, ends the dialog.
    /// Uses no album state.
    fn do_win_msg_key(win: &dyn WinInterface, p1: u64, p2: u64) -> bool {
        match p1 {
            115 | 13 if p2 & 4 == 0 => return false,
            115 | 13 | 27 => {}
            _ => return false,
        }
        Self::end_dialog_on(win, DIALOG_RESULT_CLOSE);
        true
    }

    /// Returns the index of the album directory equal to `dir` (byte comparison), or `None` if there is none.
    pub fn convert_album_directory_name_to_album_index(&self, dir: &EngineString) -> Option<u32> {
        self.album_dirs
            .iter()
            .position(|d| d.as_str().as_bytes() == dir.as_str().as_bytes())
            .map(framework::cast::IntCast::trunc::<u32>)
    }

    /// Checks whether the album directory `"%s%s--%u/"` under the base path exists, built from the name and number.
    pub fn album_exists(&self, name: &EngineString, number: u32) -> bool {
        let mut path = c_str_bytes(self.base_path.as_str().as_bytes()).to_vec();
        path.extend_from_slice(&album_dir_name(name, number));
        path.push(b'/');
        DirectoryListing::does_directory_exist(&String::from_utf8_lossy(&path))
    }

    /// Returns true if the album exists. Otherwise creates its directory and an empty `album.ini`, then refreshes the album directory list with the changed flag cleared.
    /// Returns false if the directory cannot be created.
    pub fn create_album(&mut self, name: &EngineString, number: u32) -> bool {
        if self.album_exists(name, number) {
            return true;
        }
        let mut dir_name = album_dir_name(name, number);
        dir_name.push(b'/');
        let mut dir = self.base_path.as_str().as_bytes().to_vec();
        dir.extend_from_slice(&dir_name);
        let dir = string_from_bytes(&dir);
        let mut ini = rz(dir.as_str());
        ini.append(ALBUM_INFO_FILE_NAME);
        if !DirectoryListing::create_directory(dir.as_str()) {
            return false;
        }
        file_create(&ini);
        let mut changed = false;
        self.update_list_of_album_directories(&mut changed, false);
        true
    }

    /// Selects an album by name. The name is sanitized and limited to 48 bytes. If `create` is set and the album is missing, it is created. Then selects the album's index.
    /// Returns false if the album does not exist or is not in the album list.
    pub fn go_to_album_by_name(&mut self, name: &EngineString, number: u32, create: bool) -> bool {
        let mut clean = EngineString::new();
        ::av_lib::utility::sanitize_file_name(name, &mut clean);
        limit_string_length_in_place(&mut clean, 48);
        if !self.album_exists(&clean, number) {
            if !create {
                return false;
            }
            self.create_album(&clean, number);
        }
        if !self.album_exists(&clean, number) {
            return false;
        }
        let mut dir = album_dir_name(&clean, number);
        dir.push(b'/');
        let Some(index) = self.convert_album_directory_name_to_album_index(&string_from_bytes(&dir)) else {
            return false;
        };
        self.go_to_album(index)
    }

    /// Goes to the album for the current city, identified by the city's name and serial number. With no city loaded, it uses the active region's name and the serial number `0x1000_0000` instead. The active region is not checked for existence.
    pub fn go_to_album_for_current_city(&mut self, create: bool) -> bool {
        let mut name = EngineString::new();
        let number = match ctx().try_city() {
            None => {
                let app = ctx().sc4();
                let region = app.get_nation().expect("GetNation").get_active_region().expect("GetActiveRegion");
                name = rz(region.get_name().as_str());
                NO_CITY_ALBUM_NUMBER
            }
            Some(city) => {
                city.get_city_name(&mut name);
                city.get_city_serial_number().cast_unsigned()
            }
        };
        self.go_to_album_by_name(&name, number, create)
    }

    /// Builds a new temporary image name. Starts from the city name, or the region name if there is no city. Longer names are cut to 32 bytes, then to valid UTF-8, then sanitized and limited to 48 bytes.
    /// Appends '-' and the simulation date text when a simulator exists, makes the result a valid file name, and builds a temp name with `.png` inside `dir`.
    /// Returns the name without the `dir` prefix, or `None` if no name is made.
    pub fn get_new_temp_file_name(dir: &EngineString) -> Option<EngineString> {
        let mut out = EngineString::new();
        let out = &mut out;
        let ext = rz(GRAPHICS_FILE_NAME_EXTENSION);
        let mut city = EngineString::new();
        match ctx().try_city() {
            None => {
                let app = ctx().sc4();
                let region = app.get_nation().expect("GetNation").get_active_region().expect("GetActiveRegion");
                city = rz(region.get_name().as_str());
            }
            Some(c) => c.get_city_name(&mut city),
        }
        let mut bytes = city.as_str().as_bytes().to_vec();
        if bytes.len() >= 33 {
            bytes.truncate(32);
            while !bytes.is_empty() && !is_string_valid(&bytes, CODE_PAGE_UTF8) {
                bytes.pop();
            }
        }
        let mut clean = EngineString::new();
        ::av_lib::utility::sanitize_file_name(&string_from_bytes(&bytes), &mut clean);
        limit_string_length_in_place(&mut clean, 48);
        let mut date = EngineString::new();
        if let Some(sim) = ctx().try_simulator()
            && let Some(text) = sim_date_text_for_file_name(&*sim)
        {
            date = text;
        }
        let mut name = clean.as_str().as_bytes().to_vec();
        name.push(b'-');
        name.extend_from_slice(date.as_str().as_bytes());
        let name = string_from_bytes(&name);
        let mut valid = EngineString::new();
        make_file_name_valid(&name, &mut valid);
        *out = valid;
        if !make_temp_file_name(dir, out, &ext) {
            return None;
        }
        let bytes = out.as_str().as_bytes();
        let cut = dir.as_str().len().min(bytes.len());
        Some(string_from_bytes(&bytes[cut..]))
    }

    /// XORs every byte with 0x7b. The count uses the low 32 bits of the length.
    pub fn obfuscate_data(src: &[u8], dst: &mut Vec<u8>) -> bool {
        let n = (src.len().trunc::<u32>()) as usize;
        *dst = src.to_vec();
        for b in &mut dst[..n] {
            *b ^= 0x7b;
        }
        true
    }

    /// Replaces the image's `.info` file with the obfuscated `info` data: opens it, truncates it, writes, and closes it.
    /// Returns false if it cannot be opened.
    pub fn save_information_of_standard_file(&self, path: &EngineString, info: &[u8]) -> bool {
        let mut info_path = EngineString::new();
        self.get_path_for_info_file(path, &mut info_path);
        let mut data = Vec::new();
        Self::obfuscate_data(info, &mut data);
        let mut file = DiskFile::with_path(info_path.as_str());
        if file.open(AccessMode::Write, CreateDisposition::CreateAlways, 1).is_err() {
            return false;
        }
        let _ = file.set_length(0);
        let _ = file.seek(std::io::SeekFrom::Start(0));
        let _ = file.write(&data);
        file.close();
        true
    }

    /// Adds an image to an album. Ensures the album exists, or returns false (removing `src` when moving) if it cannot be created.
    /// An image already in the album directory keeps its name. Otherwise it is copied to a new temp name, and when moving and the copy succeeds, `src` is removed.
    /// Writes the `.info` file (`info`, or the file name when empty) and the `.txt` file when `description` is not empty. Then selects the album (creating it), refreshes the list and shows the image.
    pub fn add_new_graphic(
        &mut self,
        src: &EngineString,
        info: &EngineString,
        description: &EngineString,
        album: &EngineString,
        number: u32,
        move_file: bool,
    ) -> bool {
        let mut clean = EngineString::new();
        ::av_lib::utility::sanitize_file_name(album, &mut clean);
        limit_string_length_in_place(&mut clean, 48);
        if !self.album_exists(&clean, number) && !self.create_album(&clean, number) {
            if move_file {
                let _ = DiskFile::delete(src.as_str());
            }
            return false;
        }
        let mut src_dir = EngineString::new();
        get_path_directory(src, &mut src_dir);
        // base_path + album_dir is built into a local the original never reads (l368).
        let mut dir_name = album_dir_name(&clean, number);
        dir_name.push(b'/');
        let mut dest_dir = self.base_path.as_str().as_bytes().to_vec();
        dest_dir.extend_from_slice(&dir_name);
        let dest_dir = string_from_bytes(&dest_dir);
        let mut name = EngineString::new();
        let dest_path;
        if src_dir.as_str().as_bytes() == dest_dir.as_str().as_bytes() {
            get_path_name(src, &mut name, true);
            dest_path = rz(src.as_str());
        } else {
            let Some(temp_name) = Self::get_new_temp_file_name(&dest_dir) else {
                return false;
            };
            name = temp_name;
            let mut p = rz(dest_dir.as_str());
            p.append(name.as_str());
            dest_path = p;
            let copied = file_copy(src, &dest_path, true);
            if move_file && copied {
                let _ = DiskFile::delete(src.as_str());
            } else if !copied {
                return false;
            }
        }
        if info.strlen() == 0 {
            self.save_information_of_standard_file(&dest_path, name.as_str().as_bytes());
        } else {
            self.save_information_of_standard_file(&dest_path, info.as_str().as_bytes());
        }
        if description.strlen() != 0 {
            self.save_description_of_file_2(&dest_path, description);
        }
        self.go_to_album_by_name(&clean, number, true);
        self.refresh_graphic_list(None);
        self.go_to_graphic(&name);
        true
    }

    /// Returns the base path plus the album directory plus a new temp name built inside that directory.
    pub fn get_new_temp_file_name_for_current_album(&self) -> Option<EngineString> {
        let mut dir = rz(self.base_path.as_str());
        dir.append(self.album_dir.as_str());
        let name = Self::get_new_temp_file_name(&dir)?;
        let mut full = dir;
        full.append(name.as_str());
        Some(full)
    }
}

impl Default for WinSnapshotAlbum {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for WinSnapshotAlbum {
    /// Nothing to do: members are dropped automatically.
    fn drop(&mut self) {}
}

// ---------------------------------------------------------------------------------------------
// WinSnapshotTaker (ticket R7-O0-31)
// ---------------------------------------------------------------------------------------------

/// The snapshot taker. Its base is a `Window`. `initialized` marks whether setup ran, and `font`
/// is the font. `size_index` is the size index. One value is released in Shutdown. The quality
/// is 80 (keys 0..9 give 10..100). A list of the sizes. `text` is the text drawn,
pub struct WinSnapshotTaker {
    pub base: av_win::win::Window,
    /// Plain-data state; never borrowed across a window, font or capture call.
    pub st: std::cell::RefCell<TakerState>,
    /// A font: the WCM system font (`SystemFont`, 0xcad46524) or `FontAcquire`'s "Arial MT" 14.
    pub font: std::cell::RefCell<Option<Rc<dyn av_win::draw::FontInterface>>>,
    /// Holds a reference-counted handle. Only shutdown touches it: it is released, then cleared.
    pub released_168: std::cell::RefCell<Option<Rc<dyn framework::Object>>>,
}

/// Plain-data state of the snapshot taker.
pub struct TakerState {
    pub initialized: bool,
    /// The current size index, as set by the go-to-size-index routine.
    pub size_index: u32,
    pub quality: u32,
    /// A list of sizes as (width, height) pairs.
    pub sizes: Vec<(i32, i32)>,
    /// The text drawn.
    pub text: EngineString,
    pub value_1b0: i32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<TakerState>();
};

impl Default for TakerState {
    /// Zeroed, with the quality at 80 and empty strings.
    fn default() -> Self {
        Self {
            initialized: false,
            size_index: 0,
            quality: 80,
            sizes: Vec::new(),
            text: EngineString::new(),
            value_1b0: 0,
        }
    }
}

impl WinSnapshotTaker {
    /// Creates the snapshot taker as a base window with default fields: a set of zeroed state fields, a field of 80, empty strings, a zero field, and a white fill.
    pub fn new() -> Rc<Self> {
        let s = av_win::win::finish_new(Self {
            base: av_win::win::Window::new(),
            st: std::cell::RefCell::new(TakerState::default()),
            font: std::cell::RefCell::new(None),
            released_168: std::cell::RefCell::new(None),
        });
        s.set_fill_color_rgb3(255, 255, 255);
        s
    }

    /// Keeps the window inside its parent. If the left edge is negative, pushes it right. Otherwise, with a parent, pulls it back if its right edge passes the parent's width. The same applies to top, bottom and height.
    /// Then moves the window to the adjusted left and top.
    pub fn adjust_position(&self) {
        let parent = self.get_parent_win();
        let dx = if self.get_l() < 0 {
            -self.get_l()
        } else if let Some(p) = &parent {
            if self.get_r() > p.get_w() { p.get_w() - self.get_r() } else { 0 }
        } else {
            0
        };
        let dy = if self.get_t() < 0 {
            -self.get_t()
        } else if let Some(p) = &parent {
            if self.get_b() > p.get_h() { p.get_h() - self.get_b() } else { 0 }
        } else {
            0
        };
        let x = dx + self.get_l();
        let y = dy + self.get_t();
        self.win_move_to(x, y);
    }

    /// Removes the window from its parent. Releases capture if held. With a parent and a manager, removes it from the parent's children and sets focus to the parent; otherwise only releases capture.
    /// Returns true whenever the focus step runs.
    pub fn remove_self(&self) -> bool {
        let parent = self.get_parent_win();
        let wm = self.get_window_manager();
        let mut r = av_win::controls::value_support::am_capturing(self.as_win());
        if r {
            r = av_win::controls::value_support::release_capture(self.as_win());
        }
        let (Some(parent), Some(wm)) = (parent, wm) else { return r };
        if let Some(me) = self.base.this() {
            parent.child_remove(&me);
        }
        wm.set_focus(Some(&parent));
        true
    }
}

impl WinInterface for WinSnapshotTaker {
    av_win::impl_win_plumbing!(base);

    /// Shuts down. If not initialized, returns true. Otherwise releases the two held handles and clears them, clears the initialized flag, and returns the base window's shutdown result.
    fn shutdown(&self) -> bool {
        if !self.st.borrow().initialized {
            return true;
        }
        let a = self.font.borrow_mut().take();
        drop(a);
        let b = self.released_168.borrow_mut().take();
        drop(b);
        self.st.borrow_mut().initialized = false;
        av_win::win::base::shutdown(self.as_win())
    }

    /// See `do_message_impl`.
    fn do_message(&self, m: &mut Message) -> bool {
        self.do_message_impl(m)
    }

    /// See `gz_paint_impl`.
    fn on_paint(&self) -> bool {
        self.paint_impl()
    }

    /// Returns true without using the character.
    fn on_character(&self, _ch: i8) -> bool {
        true
    }

    /// See `init_impl`.
    fn init(&self) -> bool {
        self.init_impl()
    }

    /// Space moves to the next size, wrapping back to 0 after the last.
    /// Esc removes the window.
    /// Enter, if the window is visible, hides it, posts message 0x1a5d056d to this window when no Shift, Ctrl or Alt is held (`flags & 7 == 0`), and, when the sound system is available, plays sound 0xaa8b82a9.
    /// The digit keys '0' to '9' set the quality to `min(max(key * 10 - 470, 10), 100)` as an unsigned value.
    /// Returns true.
    fn on_key_down(&self, key: u32, flags: u32) -> bool {
        match key {
            32 => {
                let n = self.st.borrow().sizes.len() as u64;
                let next = self.st.borrow().size_index.wrapping_add(1);
                self.go_to_size_index(if u64::from(next) < n { next } else { 0 });
            }
            27 => {
                self.remove_self();
            }
            13 => {
                if !self.is_visible() {
                    return true;
                }
                self.hide_window();
                let plain = flags.trunc::<u8>().trailing_zeros() >= 3;
                let me = self.base.this();
                self.post_msg5(me.as_ref(), SNAPSHOT_TAKE_MSG, u64::from(plain), 0, 0);
                if let Some(ss) = ctx().try_ss() {
                    play_snapshot_sound(&*ss, SNAPSHOT_SOUND);
                }
            }
            48..=57 => {
                let quality_raw = key.wrapping_mul(10).wrapping_sub(470);
                let quality = if quality_raw > 10 { quality_raw } else { 10 };
                self.st.borrow_mut().quality = if quality >= 100 { 100 } else { quality };
            }
            _ => {}
        }
        true
    }

    /// Removes the window and returns true.
    fn on_mouse_down_r(&self, _x: i32, _y: i32, _flags: u32) -> bool {
        self.remove_self();
        true
    }

    /// The point is converted to the parent's coordinates and the window is moved there, centred on it (x minus half the width, y minus half the height), then `AdjustPosition` runs. Returns true.
    fn on_mouse_move(&self, x: i32, y: i32, _flags: u32) -> bool {
        let (mut x, mut y) = (x, y);
        let parent = self.get_parent_win();
        self.window_to_window_coordinates(parent.as_ref(), &mut x, &mut y);
        let l = x.wrapping_sub(self.get_w() / 2);
        let t = y.wrapping_sub(self.get_h() / 2);
        self.win_move_to(l, t);
        self.adjust_position();
        true
    }

    /// Forwards to `gz_on_key_down` with key 13 (Enter), so a click takes the photo.
    fn on_mouse_down_l(&self, _x: i32, _y: i32, flags: u32) -> bool {
        self.on_key_down(13, flags)
    }
}
/// ID of the snapshot taker window (Init, `SetID` 0x85202c0e; `CreateWinSnapshotTaker` looks it up).
pub const SNAPSHOT_TAKER_ID: u32 = 0x8520_2c0e;
/// System font that Init requests from the WCM.
// const initialiser: `as` is the only conversion available in a const context.
#[allow(clippy::cast_possible_wrap)]
pub const SNAPSHOT_SYSTEM_FONT: i32 = 0xcad4_6524_u32 as i32;
/// Message that Enter posts to itself.
pub const SNAPSHOT_TAKE_MSG: u32 = 0x1a5d_056d;
/// Sound that Enter plays.
pub const SNAPSHOT_SOUND: u32 = 0xaa8b_82a9;
/// Message that `CreateWinSnapshotTaker` sends to the parent.
pub const SNAPSHOT_CREATED_MSG: u32 = 0x62ba_7b42;
/// Group and instances of the default text (`LoadString` in Init).
pub const SNAPSHOT_TEXT_GROUP: u32 = 0x6a23_1eaa;
pub const SNAPSHOT_TEXT_INSTANCES: [u32; 3] = [0x2a56_de25, 0xca56_de46, 0x0a56_de50];
/// Sizes that Init pushes (Size as an immediate u64): the first three always, the
/// others when the parent's width passes the limit (unsigned comparison, >= limit).
pub const SNAPSHOT_SIZES: [(i32, i32); 3] = [(160, 120), (320, 240), (480, 360)];
pub const SNAPSHOT_SIZES_BY_WIDTH: [(u32, (i32, i32)); 7] = [
    (641, (640, 480)),
    (801, (800, 600)),
    (1025, (1024, 768)),
    (1281, (1280, 1024)),
    (1601, (1600, 1200)),
    (1801, (1800, 1350)),
    (2049, (2048, 1536)),
];

/// Posts sound event type 1 with the given sound and zeros for the other fields, through the sound system. The clone and drop around the call are the caller's `Rc`.
/// `av_iface::sl::ss_post_event_data`.
fn play_snapshot_sound(ss: &dyn av_iface::sl::SndSysInterface, sound: u32) {
    av_iface::sl::ss_post_event_data(ss, 1, sound, 0, 0, 0);
}

impl WinSnapshotTaker {
    /// Without sizes, returns false.
    /// The index (the requested one, or the last when past the end) is stored as the current size index, and the window takes that size, centred on its current centre (left plus right over 2, minus width over 2; top plus bottom over 2, minus height over 2, using signed division), then `AdjustPosition` runs. Returns true.
    pub fn go_to_size_index(&self, index: u32) -> bool {
        let (w, h, idx) = {
            let st = self.st.borrow();
            let sizes = &st.sizes;
            if sizes.is_empty() {
                return false;
            }
            let n = sizes.len() as u64;
            let idx = if n > u64::from(index) { index } else { (n.trunc::<u32>()).wrapping_sub(1) };
            let (w, h) = sizes[idx as usize];
            (w, h, idx)
        };
        self.st.borrow_mut().size_index = idx;
        let a = self.get_area();
        let cx = a.right.wrapping_add(a.left) / 2;
        let cy2 = a.bottom.wrapping_add(a.top);
        let l = cx.wrapping_sub(w / 2);
        let r = l.wrapping_add(w);
        let t = (cy2 / 2).wrapping_sub(h / 2);
        let b = t.wrapping_add(h);
        self.set_area(l, t, r, b);
        self.adjust_position();
        true
    }

    /// Marks the window initialized, sets its id to 0x85202c0e and clears flag `0x1_0000`, then returns the result of the base init.
    /// Without a font, uses the window colour manager's system font 0xcad46524, or else acquires 'Arial MT' at size 14.
    /// With a font: if there are no sizes yet, builds them: 160x120, 320x240, 480x360, the larger sizes up to the parent's width (640x480 without a parent), and the parent's size. If the text is empty, sets three strings (0x6a231eaa/0x2a56de25, 0xca56de46, 0x0a56de50), each followed by a newline.
    /// Then centres the window on the cursor position relative to the parent, using the last size, sets that size and runs `AdjustPosition`. Sets the cursor to 17 (not forced), marks the window as initialized, sets capture, sets focus and calls `go_to_size_index` with the last index.
    /// Without any font the last size would come from an empty list, so this panics.
    pub fn init_impl(&self) -> bool {
        if self.st.borrow().initialized {
            return true;
        }
        let wcm = av_win::services::wcm().expect("RZ::WCM()");
        let fo = av_win::services::font_sys();
        self.set_id(SNAPSHOT_TAKER_ID);
        self.set_flag(0x1_0000, false);
        let mut fill = self.font.borrow().is_some();
        if !fill {
            let mut f = wcm.system_font(SNAPSHOT_SYSTEM_FONT);
            if f.is_none() {
                f = fo.expect("RZ::FO()").font_acquire("Arial MT", 0, 14, 0, true);
            }
            fill = f.is_some();
            *self.font.borrow_mut() = f;
        }
        if fill {
            if self.st.borrow().sizes.is_empty() {
                let (pw, ph) = match self.get_parent_win() {
                    None => (640u32, 480i32),
                    Some(p) => (p.get_w().cast_unsigned(), p.get_h()),
                };
                let mut st = self.st.borrow_mut();
                let v = &mut st.sizes;
                v.extend_from_slice(&SNAPSHOT_SIZES);
                for (min, size) in SNAPSHOT_SIZES_BY_WIDTH {
                    if pw < min {
                        break;
                    }
                    v.push(size);
                }
                v.push((pw.cast_signed(), ph));
            }
            if self.st.borrow().text.as_str().is_empty() {
                let mut t = String::new();
                for inst in SNAPSHOT_TEXT_INSTANCES {
                    let mut s = EngineString::new();
                    ::av_lib::sl_string::load_string(&mut s, SNAPSHOT_TEXT_GROUP, inst, None);
                    t.push_str(s.as_str());
                    t.push('\n');
                }
                self.st.borrow_mut().text = EngineString::from(t.as_str());
            }
        }
        let (w, h) = *self.st.borrow().sizes.last().expect("+0x178 empty (the original reads outside the vector)");
        let (w, h) = (w.cast_unsigned(), h.cast_unsigned());
        let wm = self.get_window_manager().expect("windowManager (+0x8)");
        let parent = self.get_parent_win().expect("GetParentWin (the original does not test)");
        let (x, y) = wm.get_cursor_relative_position(&parent);
        self.win_move_to(x.wrapping_sub((w >> 1).cast_signed()), y.wrapping_sub((h >> 1).cast_signed()));
        self.set_size(w.cast_signed(), h.cast_signed());
        self.adjust_position();
        let cursor = av_win::services::cursor_manager().and_then(|cm| cm.get_cursor(17));
        self.set_cursor(cursor, false);
        self.st.borrow_mut().initialized = true;
        let r = av_win::win::base::init(self.as_win());
        av_win::controls::value_support::set_capture(self.as_win());
        if let Some(me) = self.base.this() {
            wm.set_focus(Some(&me));
        }
        let n = self.st.borrow().sizes.len().trunc::<u32>();
        self.go_to_size_index(n.wrapping_sub(1));
        r
    }

    /// Static. If a child with id 0x85202c0e already exists (searched recursively), shows it and brings it to the front.
    /// Otherwise creates a new one, adds it to the parent and brings it to the front. A non-zero `size` selects size `size - 1`. Then the parent receives a `DoMessage` 0x62ba7b42 with zeros. Returns true.
    pub fn create_win_snapshot_taker(parent: &av_win::win::WinRef, size: u32) -> bool {
        if let Some(w) = parent.get_child_window_from_id_recursive(SNAPSHOT_TAKER_ID) {
            w.show_window();
            w.pull_to_front();
            return true;
        }
        let t = WinSnapshotTaker::new();
        let tw: av_win::win::WinRef = t.clone();
        parent.child_add(&tw);
        tw.pull_to_front();
        if size != 0 {
            t.go_to_size_index(size - 1);
        }
        drop(tw);
        drop(t);
        let mut m = Message { msg_type: SNAPSHOT_CREATED_MSG, p1: 0, p2: 0, p3: 0, obj: None };
        parent.do_message(&mut m);
        true
    }

    /// Without a city, returns `None`.
    /// Otherwise writes ten lines, each ending in a newline: the sanity-check string, the user name, the city name and the mayor name. With a simulator: the day number of the sim date and the formatted date (month, day, and the year relative to the sim start date). With a residential simulator: the population. With a city budget: total funds as a signed 64-bit decimal ('%I64d'). With the CCM service: the count of cheat strings. With view utilities: zoom, rotation and the terrain pick at the view centre as '%u,%u,%u,%u', where the centre is half the view's width and height, and x and z are scaled by 0.0625 and truncated; without a 3D view, the pick is 0 and 0.
    /// A line without its source stays empty. Formatting uses the framework's `rz_sprintf`.
    pub fn get_graphic_info_for_current_city() -> Option<EngineString> {
        use framework::date::DateInterface as _;
        use framework::string::{SprintfArg, sprintf};
        let fmt = |f: &str, args: &[SprintfArg]| String::from_utf8_lossy(&sprintf(0, f.as_bytes(), args)).into_owned();
        let city = ctx().try_city()?;
        let sanity = SANITY_CHECK_STRING.to_string();
        let mut user = EngineString::new();
        framework::version::get_user_name(&mut user, None);
        let mut city_name = EngineString::new();
        city.get_city_name(&mut city_name);
        let mut mayor = EngineString::new();
        city.get_mayor_name(&mut mayor);
        let mut day_number = String::new();
        let mut date = EngineString::new();
        if let Some(sim) = ctx().try_simulator() {
            let d = sim.get_sim_date().expect("GetSimDate null (the original does not test)");
            let lu = av_win::controls::value_support::language_utility()
                .expect("RZ::LM()->GetLanguageUtility(0) is null (the original does not test it)");
            day_number = fmt("%d", &[SprintfArg::Int(u64::from(d.day_number()))]);
            let start = framework::date::SharedDate::new(0);
            sim.get_sim_start_date(&start);
            let sim_year = d.year().cast_signed();
            let start_year = start.year().cast_signed();
            let year_offset = start_year.wrapping_sub(1).wrapping_sub(sim_year);
            let ebx = if year_offset > -10002 { year_offset } else { -10001 };
            let month = d.month();
            let day = d.day_of_month();
            let esi = sim_year.wrapping_add(ebx).wrapping_add(10000).wrapping_sub(start_year).cast_unsigned();
            let year = (esi % 10000).wrapping_sub(esi).wrapping_add(sim_year.wrapping_sub(start_year).cast_unsigned());
            let mut text = String::new();
            lu.make_date_string(month.cast_signed(), day.cast_signed(), year, &mut text, 0);
            date = EngineString::from_str(&text);
        }
        let mut population = String::new();
        if let Some(res) = ctx().try_residential_sim() {
            population = fmt("%d", &[SprintfArg::Int(u64::from(res.get_population().cast_unsigned()))]);
        }
        let mut funds = String::new();
        if let Some(b) = city.get_budget_simulator() {
            funds = fmt("%I64d", &[SprintfArg::Int(b.get_total_funds().cast_unsigned())]);
        }
        let mut ccm = String::new();
        if let Some(c) = ctx().try_ccm() {
            let mut n = 0u32;
            let v = c.get_list_of_all_cheat_strings(None, &mut n).cast_signed();
            ccm = fmt("%d", &[SprintfArg::Int(u64::from(v.cast_unsigned()))]);
        }
        let mut view = String::new();
        if let Some(vu) = ctx().try_view_utilities() {
            // Reads the view's zoom and rotation, and its size members.
            let (zoom, rotation) = (vu.zoom(), vu.rotation());
            let (w, h) = vu.view_size();
            let (x, z) = match ctx().try_view3d() {
                Some(view3d) => {
                    // The terrain pick result is not tested. Unlike the original game, the vector
                    // starts at zeros; the original leaves whatever was on the stack when the pick
                    // fails.
                    let mut p = [0.0f32; 3];
                    view3d.pick_terrain(w / 2, h / 2, &mut p, false);
                    (cvttss2si(p[0] * 0.0625f32), cvttss2si(0.0625f32 * p[2]))
                }
                None => (0, 0),
            };
            view = fmt(
                "%u,%u,%u,%u",
                &[
                    SprintfArg::Int(u64::from(zoom.cast_unsigned())),
                    SprintfArg::Int(u64::from(rotation.cast_unsigned())),
                    SprintfArg::Int(u64::from(x.cast_unsigned())),
                    SprintfArg::Int(u64::from(z.cast_unsigned())),
                ],
            );
        }
        let mut s = String::new();
        for l in [
            sanity.as_str(),
            user.as_str(),
            city_name.as_str(),
            mayor.as_str(),
            &day_number,
            date.as_str(),
            &population,
            &funds,
            &ccm,
            &view,
        ] {
            s.push_str(l);
            s.push('\n');
        }
        Some(EngineString::from_str(&s))
    }

    /// Static helper that adds a new graphic to the album for the current city, with an empty description. The graphic info comes from the current-city graphic info. With a city loaded, the city's name and serial number identify it. Without one, the active region's name and the serial number `0x1000_0000` are used. Returns the result of the album's `AddNewGraphic`.
    pub fn add_new_graphic_for_current_city(
        album: &mut WinSnapshotAlbum,
        path: &EngineString,
        move_file: bool,
    ) -> bool {
        let info = Self::get_graphic_info_for_current_city().unwrap_or_default();
        let description = EngineString::new();
        let mut name = EngineString::new();
        let number: u32 = match ctx().try_city() {
            None => {
                let app = ctx().sc4();
                let nation = app.get_nation().expect("GetNation (the original does not test)");
                let region = nation.get_active_region().expect("GetActiveRegion (the original does not test)");
                name = region.get_name();
                0x1000_0000
            }
            Some(city) => {
                city.get_city_name(&mut name);
                city.get_city_serial_number().cast_unsigned()
            }
        };
        album.add_new_graphic(path, &info, &description, &name, number, move_file)
    }
}

// ---------------------------------------------------------------------------------------------
// Ticket R-O0-02: CreateSnapshotAlbumWindow, and of the Paint taker, DoMessage, ShowSnapshotAlbum and
// TakeSnapshot.

/// Instance id of the album's script resource (key 0, type 0x96a006b0, this instance, window id 0xa8cd3ee).
pub const ALBUM_SCRIPT_INSTANCE: u32 = 0x4a8c_c5ea;
pub const ALBUM_WINDOW_ID: u32 = 0x0a8c_d3ee;
/// The two frames centered in the album (0xa8cd3ef and 0xa8cd3ff).
pub const ALBUM_FRAME_A: u32 = 0x0a8c_d3ef;
pub const ALBUM_FRAME_B: u32 = 0x0a8c_d3ff;
/// Capture-extension IID of the spGDriver that `TakeSnapshot` asks for (0xe69bfe2a).
pub const IID_SNAPSHOT_CAPTURE: u32 = 0xe69b_fe2a;

/// The eight children that `on_init` points at the album window, in order: previous, next, close, delete, size in, size out, size out 2 and the album list.
pub const ALBUM_NOTIFYING_CHILDREN: [u32; 8] =
    [0x6a8c_d21f, 0xaa8c_d25d, 0xaa8c_d14a, 0xaa8c_d139, 0x4a8c_d356, 0x4a8c_d355, 0x6a8c_d222, 0x8a8c_c775];
/// The album list box.
pub const ALBUM_LIST_ID: u32 = 0x8a8c_c775;
/// The title text edit box.
pub const ALBUM_TITLE_EDIT_ID: u32 = 0xaa8c_c64e;
/// The description text edit box.
pub const ALBUM_DESCRIPTION_EDIT_ID: u32 = 0x8a8c_c773;
/// The '(n/m)' count text.
pub const ALBUM_COUNT_TEXT_ID: u32 = 0x4a8c_d34e;
/// The windows whose areas become the view's small and big rects.
pub const ALBUM_VIEW_RECT_SMALL_ID: u32 = 0x0a8c_d400;
pub const ALBUM_VIEW_RECT_BIG_ID: u32 = 0x0a8c_d401;
/// Key of the buffer that `on_init` creates and keeps in the album.
pub const ALBUM_INIT_BUFFER_KEY: (u32, u32, u32) = (0x856d_dbac, 0x1abe_787d, 0x2558_a4cb);
/// The view's first area as set in `on_init`: (12, 39, 304, 257).
pub const ALBUM_VIEW_AREA: (i32, i32, i32, i32) = (12, 39, 304, 257);
/// Zoom range of the view: 0.125 to 4.0.
pub const ALBUM_VIEW_ZOOM_RANGE: (f32, f32) = (0.125, 4.0);
/// The view's fill colour is the default colour looked up under this id in the window colour manager.
// const initialiser: `as` is the only conversion available in a const context.
#[allow(clippy::cast_possible_wrap)]
pub const ALBUM_VIEW_FILL_COLOR_ID: i32 = 0x8896_3fb4_u32 as i32;
/// Window flag turned on for the view.
pub const ALBUM_VIEW_FLAG: u32 = 0x0020_0000;
/// Exemplar property (group, id, property) that, when available, replaces the time-based seed of the album.
pub const ALBUM_SEED_PROPERTY: (u32, u32, u32) = (0x7a4a_8458, 0xaa2f_5dcf, 0x6a2f_5dd3);
/// Interface id that `on_init` requests from the size-in button.
const IID_IGZWINBTN: u32 = 0x8810;

impl WinSnapshotAlbum {
    /// Runs once, guarded by a flag. Sets the eight notifying children (found recursively) to notify the album window, and stores the list, the two text boxes, the count text and the size-in button by interface query. The children are not checked for presence. Stores the init buffer.
    /// Creates a new bitmap view, added to frame 0xa8cd3ff. It gets alignment 1, fit-image-at-size-in set to true, area (12, 39, 304, 257), small and big rects taken from the areas of 0xa8cd400 and 0xa8cd401, zoom range 0.125 to 4, fill colour from the window colour manager's default for 0x88963fb4, flag 0x200000, and size-in-out set to false then true.
    /// The seed is time(0), or the exemplar property when available. An empty base path is filled from the sim's album directory, without checking that service.
    /// Then updates the album directory list, sets the initial file, and sets the cursor manager's cursor to 1. Marks `on_init` as done. Returns true.
    pub fn on_init(&mut self, win: &dyn WinInterface) -> bool {
        if self.initialized {
            return true;
        }
        // The window colour manager is fetched first and used without a check.
        let wcm = av_win::services::wcm();
        let child = |id: u32| {
            win.get_child_window_from_id_recursive(id).unwrap_or_else(|| {
                panic!("cSC4WinSnapshotAlbum::on_init: no child {id:#x} (the original does not check it)")
            })
        };
        for id in ALBUM_NOTIFYING_CHILDREN {
            child(id).set_notification_target(self.win.as_ref());
        }
        self.album_list = child(ALBUM_LIST_ID).as_list_box_win();
        self.title_edit = child(ALBUM_TITLE_EDIT_ID).as_text_edit_win();
        self.description_edit = child(ALBUM_DESCRIPTION_EDIT_ID).as_text_edit_win();
        self.count_text = child(ALBUM_COUNT_TEXT_ID).as_text_win();
        let size_in = child(BUTTON_SIZE_IN_ID);
        self.size_in_button = size_in.query_interface(IID_IGZWINBTN).then_some(size_in);
        let (t, g, i) = ALBUM_INIT_BUFFER_KEY;
        let sl = ::av_lib::sl_buffer::SLBuffer::from_ids(t, g, i, 1, false);
        let frame = child(FRAME_SIZE_OUT_ID);
        self.init_buffer = sl.buffer.clone();
        let extra = WinBMPViewGVExtra::new();
        self.bmp_view = Some(extra.clone());
        let view: av_win::win::WinRef = extra.view.clone();
        frame.child_add(&view);
        extra.view.set_alignment(1);
        extra.set_should_fit_image_at_size_in(true);
        let (l, t, r, b) = ALBUM_VIEW_AREA;
        WinInterface::set_area(&*extra.view, l, t, r, b);
        let small = child(ALBUM_VIEW_RECT_SMALL_ID).get_area();
        let big = child(ALBUM_VIEW_RECT_BIG_ID).get_area();
        extra.st.borrow_mut().rect_small = [small.left, small.top, small.right, small.bottom];
        extra.st.borrow_mut().rect_large = [big.left, big.top, big.right, big.bottom];
        let (lo, hi) = ALBUM_VIEW_ZOOM_RANGE;
        extra.view.set_zoom_range_min_max(lo, hi);
        let color = wcm.expect("RZ::WCM() (the original does not check it)").default_color(ALBUM_VIEW_FILL_COLOR_ID);
        extra.view.set_fill_color_native(color);
        WinInterface::set_flag(&*extra.view, ALBUM_VIEW_FLAG, true);
        extra.set_size_in_out(false);
        extra.set_size_in_out(true);
        self.seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs().trunc::<u32>());
        let (g, i, prop) = ALBUM_SEED_PROPERTY;
        if let Some(v) = get_exemplar_property(g, i, prop) {
            let p = v.as_uint32();
            assert!(!p.is_null(), "cRZVariant::AsUint32 null (the original crashes)");
            // SAFETY: AsUint32 hands out the variant's own storage, alive while `v` is.
            self.seed = unsafe { *p };
        }
        if self.base_path.strlen() == 0 {
            let app = ctx().sc4();
            app.get_album_directory(&mut self.base_path);
        }
        let mut changed = false;
        self.update_list_of_album_directories(&mut changed, false);
        self.set_initial_file();
        // The window manager is required (panics if missing), and its cursor manager is used without a check.
        let wm = av_win::services::wm().expect("RZ::WM()");
        wm.get_cursor_manager().expect("GetCursorManager (the original does not check it)").set_cursor_id(1);
        self.initialized = true;
        true
    }
}

/// Sets the album as the window's winproc, so the window holds the album's [`SnapshotAlbumWinProc`] (through an `Rc`) and immediately sends it the attach and relayout messages.
fn album_set_win_proc(album: &mut WinSnapshotAlbum, gen_win: &Rc<dyn WinInterface>) {
    let p: Rc<dyn av_win::win::WinProcInterface> = album
        .me
        .upgrade()
        .expect("cSC4WinSnapshotAlbum without its SnapshotAlbumWinProc (make it with SnapshotAlbumWinProc::new)");
    av_win::controls::r#gen::as_win_gen(&**gen_win)
        .expect("SC4CreateWindowFromScript asked for cIGZWinGen")
        .set_win_proc(Some(p));
}

/// The album as the winproc its window holds. interface answers for interface ids 1 and 0x22e85d8e. `DoWinProcMessage` returns false, as the base does. `DoWinMsg` is the album's own handler.
/// Here the album and its winproc are one object: the window holds an `Rc` of it, and the album sits in a `RefCell` that each call borrows only while it runs, so modal loops and dialogs run with it unborrowed. A message that reaches the album while it is already running (one its own call sends synchronously, such as `SetWinProc`'s attach and relayout, or a control's notification) is answered without the album when `DoWinMsg` reads none of its members. That covers every case except the view refresh 0x9127484a, shutdown, and the button and list commands.
pub struct SnapshotAlbumWinProc {
    pub album: std::cell::RefCell<WinSnapshotAlbum>,
}

impl SnapshotAlbumWinProc {
    /// Creates the album behind an `Rc`, with its self-pointer set to it.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| {
            let mut album = WinSnapshotAlbum::new();
            album.me = me.clone();
            Self { album: std::cell::RefCell::new(album) }
        })
    }

    pub fn add_ref(&self) -> u32 {
        self.album.borrow_mut().add_ref()
    }

    /// The object itself is freed when its last `Rc` is dropped.
    pub fn release(&self) -> u32 {
        self.album.borrow_mut().release()
    }

    pub fn go_to_album_for_current_city(&self, create: bool) -> bool {
        self.album.borrow_mut().go_to_album_for_current_city(create)
    }

    pub fn set_current_file(&self, name: &EngineString, refresh: bool) -> bool {
        self.album.borrow_mut().set_current_file(name, refresh)
    }

    pub fn get_new_temp_file_name_for_current_album(&self) -> Option<EngineString> {
        self.album.borrow().get_new_temp_file_name_for_current_album()
    }

    /// Runs the modal loop with the album unborrowed.
    pub fn do_modal_win(&self) {
        let win = self.album.borrow().win.clone();
        WinSnapshotAlbum::do_modal_win_on(win);
    }

    /// Handles messages that arrive while the album is running. Cases that read no member are handled as-is; the ones that do read a member stop instead.
    fn do_win_msg_reentrant(
        win: &dyn WinInterface,
        msg_type: u32,
        p1: u64,
        p2: u64,
        obj: Option<&av_win::message::WinPayload>,
    ) -> bool {
        use av_win::controls::r#gen::msg_type as mt;
        match msg_type {
            mt::GET_SIZE_LIMITS => WinSnapshotAlbum::do_win_msg_size_limits(obj),
            5 => WinSnapshotAlbum::do_win_msg_key(win, p1, p2),
            mt::LAYOUT => true,
            3 if p1 != MSG_BUTTON_COMMAND && p1 != MSG_LIST_SELECTION => false,
            MSG_REFRESH_VIEW | mt::SHUTDOWN | 3 => {
                panic!(
                    "cSC4WinSnapshotAlbum::DoWinMsg({msg_type:#x}, {p1:#x}) re-entered while the album runs (it needs the album's members)"
                )
            }
            _ => false,
        }
    }
}

impl av_win::win::WinProcInterface for SnapshotAlbumWinProc {
    /// Answers interface queries for the unknown and window-procedure interfaces.
    fn query_interface(&self, iid: u32) -> bool {
        iid == IID_IGZUNKNOWN || iid == IID_IGZWINPROC
    }
    fn do_win_msg(
        &self,
        win: &dyn WinInterface,
        msg_type: u32,
        p1: u64,
        p2: u64,
        p3: u64,
        obj: Option<&av_win::message::WinPayload>,
    ) -> bool {
        match self.album.try_borrow_mut() {
            Ok(mut album) => album.do_win_msg(win, msg_type, p1, p2, p3, obj),
            Err(_) => Self::do_win_msg_reentrant(win, msg_type, p1, p2, obj),
        }
    }
}

impl WinSnapshotAlbum {
    /// Builds the album window from its UI script: it fills its parent (640 x 480 without one),
    /// both size frames are centred in it, this album becomes its window proc and is
    /// initialised. Returns the new window.
    pub fn create_snapshot_album_window(&mut self) -> Rc<dyn WinInterface> {
        let w = crate::budget_ui_win_proc::create_window_from_script(ALBUM_SCRIPT_INSTANCE, ALBUM_WINDOW_ID)
            .expect("the album UI script always yields its window");
        let frame_a =
            w.get_child_window_from_id_recursive(ALBUM_FRAME_A).expect("0xa8cd3ef (the original does not test)");
        let frame_a_w = frame_a.get_w().cast_unsigned();
        let frame_a_h = frame_a.get_h().cast_unsigned();
        let (parent_w, parent_h) = match w.get_parent_win() {
            None => (640u32, 480u32),
            Some(p) => (p.get_w().cast_unsigned(), p.get_h().cast_unsigned()),
        };
        w.win_move_to(0, 0);
        w.set_w(parent_w.cast_signed());
        w.set_h(parent_h.cast_signed());
        frame_a.win_move_to(
            (parent_w.wrapping_sub(frame_a_w) >> 1).cast_signed(),
            (parent_h.wrapping_sub(frame_a_h) >> 1).cast_signed(),
        );
        let frame_b =
            w.get_child_window_from_id_recursive(ALBUM_FRAME_B).expect("0xa8cd3ff (the original does not test)");
        let frame_b_w = frame_b.get_w().cast_unsigned();
        let frame_b_h = frame_b.get_h().cast_unsigned();
        frame_b.win_move_to(
            (parent_w.wrapping_sub(frame_b_w) >> 1).cast_signed(),
            (parent_h.wrapping_sub(frame_b_h) >> 1).cast_signed(),
        );
        album_set_win_proc(self, &w);
        self.win = Some(w.clone());
        self.on_init(&*w);
        w
    }
}

/// The buffer that the capture extension returns, with what `TakeSnapshot` uses: Lock and
/// unlock, the data, the line step, the area and the color type.
pub trait SnapshotBuffer {
    fn lock(&self, flags: u32) -> bool;
    fn unlock(&self, flags: u32) -> bool;
    fn with_data(&self, f: &mut dyn FnMut(&mut [u8]));
    fn get_stride(&self) -> i32;
    fn get_buffer_area(&self) -> av_win::types::Rect;
    fn get_color_type(&self) -> u32;
    /// The same object as the `BufferInterface` the file writers take (`WriteBMPToFile`'s first argument).
    fn graphic_buffer(&self) -> Option<Rc<dyn av_win::draw::BufferInterface>>;
}

/// The graphics driver's capture extension (the interface lookup 0xe69bfe2a). Its capture call
/// takes (x, y, w, h, 0) and copies the screen area into a new buffer. The game's is
/// [`DriverSnapshotCapture`] (the driver's snapshot extension); tests give their own.
pub trait SnapshotCaptureExtension {
    fn capture(&self, x: i32, y: i32, w: i32, h: i32, flags: u32) -> Option<Rc<dyn SnapshotBuffer>>;
}

framework::interface_id!(dyn SnapshotCaptureExtension = IID_SNAPSHOT_CAPTURE);

/// The driver's snapshot extension is used for the capture. Its `CopyColorBuffer(x, y, w, h, nullptr)` returns a new buffer covering the color buffer's area.
/// The extension is borrowed from the driver, so the adapter keeps the driver and requests the extension on each capture.
struct DriverSnapshotCapture(Rc<dyn graphic::simgl::driver::GDriverInterface>);

impl SnapshotCaptureExtension for DriverSnapshotCapture {
    fn capture(&self, x: i32, y: i32, w: i32, h: i32, _flags: u32) -> Option<Rc<dyn SnapshotBuffer>> {
        let ext = self.0.query_snapshot_extension()?;
        let b = ext.copy_color_buffer(x, y, w, h, None)?;
        Some(Rc::new(GraphicSnapshotBuffer(b)))
    }
}

/// The BufferInterface `CopyColorBuffer` returns, through the slots `TakeSnapshot` calls.
struct GraphicSnapshotBuffer(Rc<dyn graphic::buffer::BufferInterface>);

impl SnapshotBuffer for GraphicSnapshotBuffer {
    fn lock(&self, flags: u32) -> bool {
        self.0.lock(flags)
    }
    fn unlock(&self, flags: u32) -> bool {
        self.0.unlock(flags)
    }
    /// The color surface, `stride * height` bytes (only called inside Lock).
    fn with_data(&self, f: &mut dyn FnMut(&mut [u8])) {
        let bits = self.0.get_color_surface_bits();
        let stride = self.0.get_color_surface_stride();
        let a = self.0.get_buffer_area();
        let rows = a.bottom.wrapping_sub(a.top);
        if bits.is_null() || stride <= 0 || rows <= 0 {
            return;
        }
        let len = stride.cast_unsigned() as usize * rows.cast_unsigned() as usize;
        // SAFETY: the buffer is locked by the caller (Lock(0x8040)) and its color surface is
        // `stride * height` bytes, owned by the buffer that `self` keeps alive for the call.
        let d = unsafe { std::slice::from_raw_parts_mut(bits, len) };
        f(d);
    }
    fn get_stride(&self) -> i32 {
        self.0.get_color_surface_stride()
    }
    fn get_buffer_area(&self) -> av_win::types::Rect {
        self.0.get_buffer_area()
    }
    fn get_color_type(&self) -> u32 {
        self.0.get_color_type().color_type
    }
    fn graphic_buffer(&self) -> Option<Rc<dyn av_win::draw::BufferInterface>> {
        Some(Rc::new(av_win::graphic_bind::GBuf(self.0.clone())))
    }
}

/// Makes the photo opaque. Type 9 (32-bit) ORs 0xff000000 into each pixel. Types 7 and 6 (16-bit) OR 0xf000f000 or 0x80008000 into each pair of pixels and, with an odd width, into the u16 at int index `w / 2` (the low half-word of the mask). Other types are left unchanged.
/// `width` is the area's width and `rows` the height.
pub fn snapshot_force_opaque(pixels: &mut [u8], stride: i32, width: i32, rows: i32, color_type: u32) {
    let (row_bytes, mask): (i32, u32) = match color_type {
        9 => (width << 1, 0xff00_0000),
        7 => (width, 0xf000_f000),
        6 => (width, 0x8000_8000),
        _ => return,
    };
    let width_low = row_bytes.trunc::<u8>();
    let mut row: isize = 0;
    for _ in 0..rows {
        let pair_count = row_bytes >> 1;
        let mut last_pair = 0i32;
        let mut pair_idx = 0i32;
        while pair_idx < pair_count {
            let o = (row + pair_idx as isize * 4).cast_unsigned();
            let x = u32::from_le_bytes(pixels[o..o + 4].try_into().unwrap()) | mask;
            pixels[o..o + 4].copy_from_slice(&x.to_le_bytes());
            pair_idx += 1;
            last_pair = pair_count;
        }
        if width_low & 1 != 0 {
            let o = (row + last_pair as isize * 4).cast_unsigned();
            let x = u16::from_le_bytes([pixels[o], pixels[o + 1]]) | mask.trunc::<u16>();
            pixels[o..o + 2].copy_from_slice(&x.to_le_bytes());
        }
        row += stride as isize;
    }
}

/// Writes the BMP through [`WinBMPView::write_bmp_to_file`], passing the buffer behind the capture ([`SnapshotBuffer::graphic_buffer`]) and returning its save result as a bool.
/// `path` is updated with the extension the writer appends.
/// The buffer is `Option` because the caller passes none when the graphics driver is missing or lacks the snapshot extension. Where the original would crash on a null buffer, this reports failure, so the caller removes the temporary file.
fn write_bmp_to_file(
    buf: Option<&Rc<dyn SnapshotBuffer>>,
    kind: u32,
    path: &mut EngineString,
    quality: u32,
    extra: &EngineString,
) -> bool {
    let Some(gz) = buf.and_then(|b| b.graphic_buffer()) else {
        return false;
    };
    WinBMPView::write_bmp_to_file(&gz, kind, path, quality, extra) != 0
}

impl WinSnapshotTaker {
    /// Messages whose type is not 0x1a5d056d are passed to the base window's handler.
    /// When `p2` is not 3, the message is reposted to itself with `p2 + 1`. When `p2` is 3, `p1 == 0` takes the photo without hiding and shows the window; otherwise it takes the photo hiding the window and removes it.
    /// Returns true.
    pub fn do_message_impl(&self, m: &mut Message) -> bool {
        if m.msg_type != SNAPSHOT_TAKE_MSG {
            return av_win::win::base::do_message(self.as_win(), m);
        }
        if m.p2 != 3 {
            let next_p2 = m.p2.wrapping_add(1);
            m.p2 = next_p2;
            let me = self.base.this();
            self.post_msg5(me.as_ref(), SNAPSHOT_TAKE_MSG, m.p1, next_p2, 0);
            return true;
        }
        if m.p1 == 0 {
            self.take_snapshot(false);
            self.show_window();
            return true;
        }
        self.take_snapshot(true);
        self.remove_self();
        true
    }

    /// Without a buffer, falls back to the base window's paint.
    /// Otherwise locks the surface and draws the area's frame as four 1-pixel lines in the background color, reaching the right and bottom edges minus one. Then unlocks.
    /// The text is drawn with the font in the area shrunk by 4 pixels on each side, alignment 0, background color, flags 0x8000000. Returns true.
    pub fn paint_impl(&self) -> bool {
        let Some(buf) = self.base.buffer_to_draw_to_ref() else {
            // The base window's paint does nothing and returns true.
            return true;
        };
        let a = self.base.area_to_draw_to();
        if buf.lock(0x8004) {
            let (left, top) = (a.left, a.top);
            let right = a.right.wrapping_sub(1);
            let bottom = a.bottom.wrapping_sub(1);
            let color = self.get_fill_color_native();
            buf.draw_line(left, top, right, top, color, 1);
            buf.draw_line(left, top, left, bottom, color, 1);
            buf.draw_line(right, top, right, bottom, color, 1);
            buf.draw_line(left, bottom, right, bottom, color, 1);
            buf.unlock(0x8004);
        }
        let r = av_win::types::Rect {
            left: a.left.wrapping_add(4),
            top: a.top.wrapping_add(4),
            right: a.right.wrapping_sub(4),
            bottom: a.bottom.wrapping_sub(4),
        };
        let font = self.font.borrow().clone().expect("+0x158 null (the original does not test)");
        // The original passes the string's own storage to the font.
        let mut text = self.st.borrow().text.as_str().as_bytes().to_vec();
        let c = self.get_fill_color_native();
        font.draw_text_paragraph_in_place(Some(&buf), &r, &mut text, 0, c, 0x0800_0000, None, None);
        // The text is stored as an owned `String`, so the font works on a copy of the bytes and the result is written back.
        // The only change the text drawing makes is the ASCII swap "2003" -> "2014". This keeps the UTF-8 valid: `from_utf8_lossy` never replaces a byte, so the string ends up exactly as the font wrote it.
        self.st.borrow_mut().text = EngineString::from(String::from_utf8_lossy(&text).as_ref());
        true
    }

    /// Associated function. Returns none when there is no parent or `show` is false.
    /// Also returns none if the parent already has a child with the album's window ID (0xa8cd3ee).
    /// Otherwise creates a new album, adds its window to the parent, and shows it (modal if requested) or hides it, recreating the window if missing. Then brings it to the front.
    /// Without a file, goes to the current city's album. With one, sets the current file to it. Returns the album.
    pub fn show_snapshot_album(
        show: bool,
        modal: bool,
        parent: Option<&av_win::win::WinRef>,
        file: Option<&EngineString>,
    ) -> Option<Rc<SnapshotAlbumWinProc>> {
        let parent = parent?;
        if !show {
            return None;
        }
        if parent.get_child_window_from_id(ALBUM_WINDOW_ID).is_some() {
            return None;
        }
        // The album lives in a SnapshotAlbumWinProc: the window's SetWinProc holds an `Rc` of it,
        // as the original's AddRef keeps it alive; add_ref/release only move the counter.
        let album = SnapshotAlbumWinProc::new();
        album.add_ref();
        let w = album.album.borrow_mut().create_snapshot_album_window();
        parent.child_add(&w);
        let current = album.album.borrow().win.clone();
        let album_win = if let Some(v) = current {
            Some(v)
        } else {
            let w2 = album.album.borrow_mut().create_snapshot_album_window();
            parent.child_add(&w2);
            Some(w2)
        };
        if let Some(album_win) = album_win {
            if modal {
                album_win.show_window();
            } else {
                album_win.hide_window();
            }
            album_win.pull_to_front();
        }
        match file {
            None => {
                album.go_to_album_for_current_city(false);
            }
            Some(f) => {
                album.set_current_file(f, true);
            }
        }
        Some(album)
    }

    /// Captures the window's area with the extension already obtained. When the window has a size and its left edge is within 5 pixels and its top edge is less than 6 pixels from the origin, the area becomes the whole parent's.
    /// The extension captures that area. While the buffer is locked, reads its data, step, width, height and color type, then forces it opaque before unlocking.
    /// Reference counting of the capture is handled by `Rc`.
    /// A missing capture is not checked for before the lock step.
    pub fn capture_opaque_snapshot(&self, ext: &dyn SnapshotCaptureExtension) -> Rc<dyn SnapshotBuffer> {
        let parent = self.get_parent_win().expect("GetParentWin null (the original does not test)");
        let parent_w = parent.get_w();
        let parent_h = parent.get_h();
        let a = self.get_area();
        let (mut left, mut top, mut right, mut bottom) = (a.left, a.top, a.right, a.bottom);
        if parent_w == right.wrapping_sub(left) && bottom.wrapping_sub(top) == parent_h && left.wrapping_abs() <= 5 {
            let top_abs = top.wrapping_abs();
            if top_abs < 6 {
                bottom = parent_h;
                right = parent_w;
                top = 0;
                left = 0;
            }
        }
        let b = ext.capture(left, top, right.wrapping_sub(left), bottom.wrapping_sub(top), 0);
        let b = b.expect("capture null (the original does not test)");
        if b.lock(0x8040) {
            b.with_data(&mut |d| {
                let stride = b.get_stride();
                let a1 = b.get_buffer_area();
                let w = a1.right.wrapping_sub(a1.left);
                let a2 = b.get_buffer_area();
                let h = a2.bottom.wrapping_sub(a2.top);
                let ct = b.get_color_type();
                snapshot_force_opaque(d, stride, w, h, ct);
            });
            b.unlock(0x8040);
        }
        b
    }

    /// Takes a snapshot when the graphics driver and capture extension are available.
    /// If the window has a size and its left and top are within 5 pixels of the origin, the window's area becomes the whole parent's. The capture is then made opaque.
    /// The album is shown modally from the main window, hiding this window first if `hide` is set, and goes to the current city's album, which is created if needed.
    /// With a temporary name, the photo is written using the quality setting. On failure the file is removed; otherwise it is added as a graphic for the current city.
    /// The album runs its modal loop and is then dropped. Returns true.
    pub fn take_snapshot(&self, hide: bool) -> bool {
        let mut snapshot: Option<Rc<dyn SnapshotBuffer>> = None;
        if let Some(drv) = ctx().try_g_driver()
            && drv.query_snapshot_extension().is_some()
        {
            let ext: Rc<dyn SnapshotCaptureExtension> = Rc::new(DriverSnapshotCapture(drv));
            snapshot = Some(self.capture_opaque_snapshot(&*ext));
        }
        let wm = av_win::services::wm().expect("RZ::WM()");
        let main = wm.get_main_window();
        if hide {
            self.hide_window();
        }
        let album = Self::show_snapshot_album(true, hide, main.as_ref(), None);
        if let Some(album) = album {
            album.go_to_album_for_current_city(true);
            if let Some(mut path) = album.get_new_temp_file_name_for_current_album() {
                let quality = self.st.borrow().quality;
                let extra = EngineString::new();
                // Without the spGDriver or the extension 0xe69bfe2a, v5 stays null and the original passes the
                // null on to WriteBMPToFile (does not test): the port passes the `None` through.
                let ok = write_bmp_to_file(snapshot.as_ref(), 1, &mut path, quality, &extra);
                if ok {
                    Self::add_new_graphic_for_current_city(&mut album.album.borrow_mut(), &path, false);
                } else {
                    // Deletes the file; any error is ignored.
                    let _ = std::fs::remove_file(path.as_str());
                }
            }
            album.do_modal_win();
            album.release();
        }
        true
    }
}

impl Drop for WinSnapshotTaker {
    /// Shuts down the taker. The string and size vector are dropped with the fields, and the base window is torn down afterwards.
    fn drop(&mut self) {
        WinInterface::shutdown(self);
    }
}

#[cfg(test)]
mod tests_size_index_and_keys;

#[cfg(test)]
mod tests_write_bmp;

#[cfg(test)]
mod tests_album_window;

#[cfg(test)]
mod tests_driver_snapshot_capture {
    //! The capture asks the graphics driver for its snapshot extension and calls `CopyColorBuffer(x, y, w, h, nullptr)`.
    //! This runs against the null-sink driver (no GPU), so the capture reaches the driver's `CopyColorBuffer` for real.
    use super::*;
    use graphic::wgpu_driver::NullDriver;

    /// The IID the original passes to the interface lookup (`movl $0xe69bfe2a` before the call).
    #[test]
    fn snapshot_capture_iid_is_the_drivers_snapshot_extension() {
        assert_eq!(IID_SNAPSHOT_CAPTURE, 0xe69b_fe2a);
    }

    /// With the graphics system registered, copying the color buffer with no target makes a new
    /// 32-bit A8R8G8B8 buffer of the requested size, and the adapter hands it to `TakeSnapshot`
    /// with the area, stride and color type its reads use; the opaque pass then sets every alpha
    /// byte (type 9 ORs 0xff000000).
    #[test]
    fn driver_capture_copies_the_color_buffer_into_a_new_buffer() {
        let drv = NullDriver::new_null_ready(64, 48);
        let gs = graphic::simgl::graphic_system::GraphicSystemImpl::new();
        graphic::services::register_graphic_system(&gs);
        let d: Rc<dyn graphic::simgl::driver::GDriverInterface> = drv;
        assert!(d.query_snapshot_extension().is_some(), "the driver answers QI 0xe69bfe2a");
        let ext: Rc<dyn SnapshotCaptureExtension> = Rc::new(DriverSnapshotCapture(d));
        let b = ext.capture(0, 0, 16, 8, 0).expect("CopyColorBuffer made a buffer");
        let a = b.get_buffer_area();
        assert_eq!((a.right - a.left, a.bottom - a.top), (16, 8));
        assert_eq!(b.get_color_type(), 9, "A8R8G8B8");
        let stride = b.get_stride();
        assert!(stride >= 16 * 4);
        assert!(b.lock(0x8040));
        let mut seen = 0usize;
        b.with_data(&mut |data| {
            seen = data.len();
            snapshot_force_opaque(data, stride, 16, 8, 9);
        });
        let mut alphas = Vec::new();
        b.with_data(&mut |data| {
            for row in 0..8usize {
                for col in 0..16usize {
                    alphas.push(data[row * stride.cast_unsigned() as usize + col * 4 + 3]);
                }
            }
        });
        assert!(b.unlock(0x8040));
        let id = graphic::ids::SERVICE_GZGRAPHICSYSTEM;
        graphic::services::unregister::<Rc<dyn graphic::simgl::graphic_system::GraphicSystem2Interface>>(id);
        graphic::services::unregister::<Rc<graphic::simgl::graphic_system::GraphicSystemImpl>>(id);
        assert_eq!(seen, stride.cast_unsigned() as usize * 8, "the surface is stride * height bytes");
        assert!(alphas.iter().all(|&x| x == 0xff), "the photo is opaque");
        assert!(b.graphic_buffer().is_some_and(|g| g.graphic_buffer().is_some()));
    }

    /// Without `GS()` the driver has nothing to create the buffer with and answers null
    /// (`cGDriver::CopyColorBuffer`'s `CreateBuffer` path): the adapter passes the null on instead of
    /// making one up.
    #[test]
    fn driver_capture_without_graphic_system_is_null() {
        let d: Rc<dyn graphic::simgl::driver::GDriverInterface> = NullDriver::new_null_ready(32, 32);
        let ext = DriverSnapshotCapture(d);
        assert!(ext.capture(0, 0, 8, 8, 0).is_none());
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn states_are_send_sync() {
        fn ok<T: Send + Sync>() {}
        ok::<GVExtraState>();
        ok::<TakerState>();
    }

    #[test]
    fn gv_extra_defaults_match_the_constructor() {
        let s = GVExtraState::default();
        assert!(s.size_in && !s.should_fit_image_at_size_in);
        assert_eq!((s.rect_small, s.rect_large), ([0, 0, 16, 16], [0, 0, 32, 32]));
    }

    #[test]
    fn taker_defaults_to_quality_80_and_no_sizes() {
        let s = TakerState::default();
        assert_eq!((s.quality, s.size_index, s.value_1b0), (80, 0, 0));
        assert!(!s.initialized && s.sizes.is_empty() && s.text.as_str().is_empty());
    }

    #[test]
    fn album_starts_with_delete_empty_album_set() {
        let a = WinSnapshotAlbum::new();
        assert!(a.delete_empty_album && !a.initialized && !a.prev_next_enabled);
        assert_eq!(a.value_174, 30);
    }
}
