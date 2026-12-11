//! A mouse cursor loaded from a path or from a resource key.
//! `Cursor` is defined here too; its Mac platform calls are in [`crate::mac_cursor`].

use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::rc::Rc;

use av_iface::{BufferInterface, CursorInterface, EngineString, Object, PersistDBSegment, PersistResourceKey};

use crate::load_save_help_extra::read_binary_record_by_key;
use framework::cast::*;

/// Type of cursor resources (`0xaa5c3144`), which `Load` writes into the key when the key's type is 0.
pub const K_CURSOR_TYPE: u32 = 0xaa5c_3144;

/// `cSLCursor`.
pub struct SLCursor {
    /// The loaded cursor, held as an owned reference.
    pub cursor: Option<Rc<dyn CursorInterface>>,
    /// The resource key.
    pub key: PersistResourceKey,
    /// The path, an owned string that is empty after both constructors.
    pub path: EngineString,
}

impl SLCursor {
    /// Builds a cursor from a resource key: no cursor yet, the key stored, an empty path, then `Load()` with its result ignored.
    pub fn from_key(key: &PersistResourceKey) -> Self {
        let mut c = Self { cursor: None, key: *key, path: EngineString::new() };
        c.load();
        c
    }

    /// Builds a cursor from a group and instance id: key {`0xaa5c3144`, group, instance}, an empty path, then `Load()`.
    pub fn from_ids(group_id: u32, instance_id: u32) -> Self {
        let key = PersistResourceKey { type_id: K_CURSOR_TYPE, group_id, instance_id };
        let mut c = Self { cursor: None, key, path: EngineString::new() };
        c.load();
        c
    }

    /// Loads the cursor and returns whether one is now held.
    /// If already loaded, returns true. A non-empty path is opened as a `Cursor` and kept with an added reference, without checking whether it loaded.
    /// Otherwise a type of 0 becomes `0xaa5c3144` in the key, and the resource manager is asked for the key's segment. If found, a temp file named with a ".cur" extension is made, the record for the key is read into it (using the by-key overload, not the segment just found), and unless the read returned -1 a `Cursor` is built from the file. It is kept with an added reference if it reports loaded; otherwise it is dropped and the cursor stays `None`.
    /// The temp file is removed even if the read failed. The segment is released at the end.
    pub fn load(&mut self) -> bool {
        if self.cursor.is_some() {
            return true;
        }
        if !self.path.as_str().is_empty() {
            // The `Rc` holds the reference, so no separate reference count is incremented here.
            self.cursor = Some(cursor_new(&self.path));
            return true;
        }
        if self.key.type_id == 0 {
            self.key.type_id = K_CURSOR_TYPE;
        }
        let segment = rm_find_db_segment(&self.key);
        if segment.is_some() {
            let ext = EngineString::from_str(".cur");
            let mut temp = EngineString::new();
            if file_make_temp_path_name(&mut temp, Some(&ext)) {
                if read_binary_record_by_key(&self.key, &temp) != u32::MAX {
                    let cursor = cursor_new(&temp);
                    if cursor.is_loaded() {
                        self.cursor = Some(cursor);
                    } else {
                        // Drop the fresh cursor, which releases it immediately.
                        drop(cursor);
                        self.cursor = None;
                    }
                }
                file_remove(&temp);
            }
        }
        // Release the segment.
        drop(segment);
        self.cursor.is_some()
    }
}

impl Drop for SLCursor {
    /// Releases the cursor, then frees the path string.
    fn drop(&mut self) {
        drop(self.cursor.take());
    }
}

/// Creates the `Cursor` that a path-loaded `SLCursor` holds.
fn cursor_new(path: &EngineString) -> Rc<dyn CursorInterface> {
    Cursor::new(path)
}

/// `Cursor`: a cursor implementing `CursorInterface`.
/// Placement: the cursor trait lives in `av_iface`, which sits above `framework` and `av_win`. This crate is the lowest one able to implement it, and `SLCursor` is the only place that constructs it.
pub struct Cursor {
    /// The reference count, updated when the cursor is cloned or dropped.
    ref_count: Cell<u32>,
    /// Whether this is a named system cursor. `LoadCursorA` sets it, and `SetCursor` and
    /// `SystemHasCursorSupport` read it.
    named: Cell<bool>,
    /// The graphic system, taken from `GS()` when the framework is available at construction.
    graphic_system: Option<Rc<dyn av_iface::sl::GraphicSystemInterface>>,
    /// The cursor name. It is empty after construction, and `LoadCursorA` fills it in.
    pub name: RefCell<EngineString>,
    /// The cursor image, held as an owned buffer reference.
    cursor_buffer: RefCell<Option<Rc<dyn BufferInterface>>>,
    /// The hot spot, stored as two shorts.
    hot_spot: Cell<(u16, u16)>,
    /// The system cursor handle.
    handle: Cell<*mut c_void>,
}

impl Cursor {
    /// Creates a cursor from a path. All fields start zeroed and the name string starts empty; the path is not copied into it. The graphic system is taken from the framework if one exists, then the path is loaded as a cursor file, ignoring the result.
    pub fn new(path: &EngineString) -> Rc<Cursor> {
        Self::new_with(path, |c, p| {
            c.load_cursor_a(p);
        })
    }

    /// Creates an empty cursor with the same field setup as the path constructor, but loads nothing. Used when the COM director creates a cursor.
    pub fn new_default() -> Rc<Cursor> {
        Self::new_with(&EngineString::new(), |_, _| {})
    }

    /// Like [`Cursor::new`], but the file-loading step is supplied by the caller, so tests can replace it.
    pub fn new_with(path: &EngineString, load: impl FnOnce(&Cursor, &EngineString)) -> Rc<Cursor> {
        let c = Rc::new(Cursor {
            ref_count: Cell::new(0),
            named: Cell::new(false),
            // The graphic system service from the framework. It is `None` before the framework has created it, which is the same as skipping the lookup.
            graphic_system: ctx().try_gs(),
            name: RefCell::new(EngineString::new()),
            cursor_buffer: RefCell::new(None),
            hot_spot: Cell::new((0, 0)),
            handle: Cell::new(std::ptr::null_mut()),
        });
        load(&c, path);
        c
    }

    /// Reads the raw reference count field, as the tests check it.
    pub fn raw_ref_count(&self) -> u32 {
        self.ref_count.get()
    }

    /// Whether a graphic system is present.
    pub fn has_graphic_system(&self) -> bool {
        self.graphic_system.is_some()
    }

    pub fn handle(&self) -> *mut c_void {
        self.handle.get()
    }

    /// The hot spot, stored as two shorts.
    pub fn hot_spot(&self) -> (u16, u16) {
        self.hot_spot.get()
    }

    /// Loads a Windows .cur or .ico file holding one 32x32 image into a cursor buffer, and registers it as a named Mac cursor.
    /// The name becomes "%d-SC4" using a counter that is then incremented, and the handle is cleared.
    /// If the file cannot be opened, returns whether a buffer already exists.
    /// Header: the reserved u16 must be 0 and the type must be 1 or 2, else false. The image count must not be 0. The entry's width and height must be 32 and 32, and its colour count must be 0, 2, 8 or 16, else false. Type 2 reads a hot spot (two u16); type 1 skips 4 bytes and uses hot spot (0, 0). Hot spot components are zeroed when above the width or height. Then 4 bytes are skipped, and the image offset (u32) is read and seeked to.
    /// A buffer is created from the graphic system; if there is none, false. Init to 32x32 at 32 bits; if that fails, the buffer is released and false is returned.
    /// The transparent colour is RGB(255, 0, 255) converted to native and set as the buffer's transparency. Read the 40-byte BITMAPINFOHEADER. The colour count is the entry's count, or `1 << biBitCount` (low byte) when that is 0. Between 1 and 256 colours are read as B, G, R, x quads, each converted to native RGB.
    /// The XOR image is written bottom-up with `SetPixel`. With 2 colours, one big-endian u32 per row, bit 0 being the rightmost pixel. With 16 colours, one byte per two pixels, high nibble first. With 256 colours, one byte per pixel. With any other count, a raw u32 per pixel. With 8 colours nothing is drawn.
    /// Then, unless it is 256 colours with height 0 (which ends at once), the AND mask is read: per row, while 4 bytes remain, a big-endian u32 whose set bits (bit 0 rightmost) become the transparent colour.
    /// Every pixel is read back (transparent ones with the top byte cleared) into a 32x32x4 array. A `CGImage` of it is made (8 bits, 32 bpp, stride as bytes per row, `GenericRGB`, flags 0x2004) and registered as a named Mac cursor with the file's hot spot. The cursor-made flag is set to 1 when that succeeds.
    /// Returns whether a buffer is held.
    pub fn load_cursor_file(&self, path: &EngineString) -> bool {
        use framework::file::{AccessMode, CreateDisposition, DiskFile};
        let id = LOAD_CURSOR_SID.with(|c| {
            let v = c.get();
            c.set(v.wrapping_add(1));
            v
        });
        *self.name.borrow_mut() = EngineString::from_str(&format!("{id}-SC4"));
        CursorInterface::set_cursor_handle(self, std::ptr::null_mut());
        let mut f = DiskFile::with_path(path.as_str());
        if f.open(AccessMode::Read, CreateDisposition::OpenExisting, 1).is_err() {
            return self.cursor_buffer.borrow().is_some();
        }
        // Reads as many bytes as the file provides.
        fn read<const N: usize>(f: &mut DiskFile) -> [u8; N] {
            let mut b = [0u8; N];
            let mut got = 0;
            while got < N {
                match f.read(&mut b[got..]) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => got += n,
                }
            }
            b
        }
        fn skip(f: &mut DiskFile, n: i64) {
            let _ = f.seek(std::io::SeekFrom::Current(n));
        }
        let u16le = |b: [u8; 2]| u16::from_le_bytes(b);
        if u16le(read::<2>(&mut f)) != 0 {
            return false;
        }
        let kind = u16le(read::<2>(&mut f));
        if kind.wrapping_sub(1) >= 2 {
            return false;
        }
        if u16le(read::<2>(&mut f)) == 0 {
            return false;
        }
        let [w] = read::<1>(&mut f);
        let [h] = read::<1>(&mut f);
        let [colors] = read::<1>(&mut f);
        skip(&mut f, 1);
        let r = colors.rotate_right(1);
        if !(w == 32 && h == 32 && r <= 8 && (275u32 >> r) & 1 != 0) {
            return false;
        }
        let (hx, hy) = if kind == 2 {
            (u16le(read::<2>(&mut f)), u16le(read::<2>(&mut f)))
        } else {
            skip(&mut f, 4);
            (0, 0)
        };
        let mut hot = (hx, hy);
        if i32::from(hx.cast_signed()) > i32::from(w) {
            hot.0 = 0;
        }
        if i32::from(hy.cast_signed()) > i32::from(h) {
            hot.1 = 0;
        }
        self.hot_spot.set(hot);
        skip(&mut f, 4);
        let offset = u32::from_le_bytes(read::<4>(&mut f));
        let _ = f.seek(std::io::SeekFrom::Start(u64::from(offset)));
        let gs = ctx().gs();
        *self.cursor_buffer.borrow_mut() = gs.create_buffer();
        let Some(buf) = self.cursor_buffer.borrow().clone() else {
            return false;
        };
        if !buf.init(u32::from(w), u32::from(h), graphic::color_type::BufferColorType::new(9, 32)) {
            drop(buf);
            *self.cursor_buffer.borrow_mut() = None;
            return false;
        }
        let transparent = buf.convert_rgb_value_to_native(255, 0, 255);
        buf.set_transparency(transparent);
        let info = read::<40>(&mut f);
        let ncolors = if colors != 0 { u32::from(colors) } else { 1u32.wrapping_shl(u32::from(info[14])) };
        let mut palette = [0u32; 256];
        if ncolors.wrapping_sub(1) < 256 {
            for p in palette.iter_mut().take(ncolors as usize) {
                let q = read::<4>(&mut f);
                *p = buf.convert_rgb_value_to_native(q[2], q[1], q[0]);
            }
        }
        let (wu, hu) = (u32::from(w), u32::from(h));
        let mut mask = true;
        match ncolors {
            2 => {
                for y in (0..hu).rev() {
                    let mut bits = u32::from_be_bytes(read::<4>(&mut f));
                    for x in (0..wu).rev() {
                        buf.set_pixel(x, y, palette[(bits & 1) as usize]);
                        bits >>= 1;
                    }
                }
            }
            16 => {
                for y in (0..hu).rev() {
                    let mut byte = 0u8;
                    for x in 0..wu {
                        if x & 1 == 0 {
                            [byte] = read::<1>(&mut f);
                            buf.set_pixel(x, y, palette[(byte >> 4) as usize]);
                        } else {
                            buf.set_pixel(x, y, palette[(byte & 0xf) as usize]);
                        }
                    }
                }
            }
            8 => {}
            256 => {
                if hu == 0 {
                    mask = false;
                }
                for y in (0..hu).rev() {
                    for x in 0..wu {
                        let [b] = read::<1>(&mut f);
                        buf.set_pixel(x, y, palette[b as usize]);
                    }
                }
            }
            _ => {
                for y in (0..hu).rev() {
                    for x in 0..wu {
                        buf.set_pixel(x, y, u32::from_le_bytes(read::<4>(&mut f)));
                    }
                }
            }
        }
        if mask {
            let mut y = hu;
            while y != 0 {
                let len = f.length().unwrap_or(0);
                if f.position() + 4 > len {
                    break;
                }
                let mut bits = u32::from_be_bytes(read::<4>(&mut f));
                y -= 1;
                for x in (0..wu).rev() {
                    if bits & 1 != 0 {
                        buf.set_pixel(x, y, transparent);
                    }
                    bits >>= 1;
                }
            }
        }
        let _ = buf.get_color_surface_bits();
        let stride = buf.get_color_surface_stride();
        let mut pixels = Vec::with_capacity((wu * hu * 4) as usize);
        for y in 0..hu {
            for x in 0..wu {
                let p = buf.get_pixel(x, y);
                let p = if p == transparent { p & 0x00ff_ffff } else { p };
                pixels.extend_from_slice(&p.to_le_bytes());
            }
        }
        if let Some(image) = crate::mac_cursor::CursorImage::create(wu, hu, stride.cast_unsigned(), &pixels) {
            crate::mac_cursor::mac_add_named_cursor(
                self.name.borrow().as_str().as_bytes(),
                &image,
                (f64::from(hx), f64::from(hy)),
            );
            self.named.set(true);
        }
        self.cursor_buffer.borrow().is_some()
    }
}

thread_local! {
    /// Counter behind the "%d-SC4" cursor names, shared by all file loads.
    static LOAD_CURSOR_SID: Cell<i32> = const { Cell::new(0) };
}

// Clears the handle, releases the buffer and frees the name. The fields' own drops do the same.

impl Object for Cursor {
    // Answers the cursor interface ID (`0x834c471e`) and the base unknown ID (1) with `this` plus an added reference. Any other ID gives false.
    framework::interfaces! { Cursor {
        dyn CursorInterface,
        dyn Object,
    } }
}

impl CursorInterface for Cursor {
    /// Always returns true.
    fn init(&self) -> bool {
        true
    }
    /// Always returns true.
    fn shutdown(&self) -> bool {
        true
    }
    /// Does nothing when given false. Otherwise clears the global hardware-cursor flag. A named cursor is set by its name; otherwise a handle is set as the system cursor `handle - 1`. Either way the flag is set.
    /// With neither, and when a graphic system and a buffer exist, the buffer is installed with the hot spot and the function stops there unless the flag was set. Without a graphic system or buffer, the flag is set.
    /// Once the flag is set, the graphic system's cursor buffer is cleared, if there is one.
    fn set_cursor(&self, visible: bool) {
        if !visible {
            return;
        }
        crate::mac_cursor::set_mac_hardware_cursor_set(false);
        let gs = self.graphic_system.clone();
        if self.named.get() {
            crate::mac_cursor::mac_set_named_cursor(self.name.borrow().as_str().as_bytes());
            crate::mac_cursor::set_mac_hardware_cursor_set(true);
        } else if !self.handle.get().is_null() {
            crate::mac_cursor::asl_cocoa_set_system_cursor(
                ((self.handle.get() as usize).trunc::<u32>()).wrapping_sub(1),
            );
            crate::mac_cursor::set_mac_hardware_cursor_set(true);
        } else {
            let buffer = self.cursor_buffer.borrow().clone();
            match (gs.as_ref(), buffer.as_ref()) {
                (Some(g), Some(b)) => {
                    let (x, y) = self.hot_spot.get();
                    g.set_cursor_buffer(Some(b), i32::from(x.cast_signed()), i32::from(y.cast_signed()));
                    if !crate::mac_cursor::mac_hardware_cursor_set() {
                        return;
                    }
                }
                _ => crate::mac_cursor::set_mac_hardware_cursor_set(true),
            }
        }
        if let Some(g) = gs {
            g.set_cursor_buffer(None, 0, 0);
        }
    }
    /// Shows the cursor when given true, otherwise hides it. Always returns 0.
    fn show_cursor(&self, show: bool) -> u64 {
        if show {
            crate::mac_cursor::show_cursor();
        } else {
            crate::mac_cursor::hide_cursor();
        }
        0
    }
    /// Reads the hot spot into the two outputs, sign-extending the stored 16-bit values.
    fn get_cursor_hot_spot(&self, out_x: &mut i32, out_y: &mut i32) -> u32 {
        let (x, y) = self.hot_spot.get();
        *out_x = i32::from(x.cast_signed());
        *out_y = i32::from(y.cast_signed());
        // The original returns whatever is left in eax (the y it just stored).
        (*out_y).cast_unsigned()
    }
    /// Stores the low 16 bits of each coordinate as the hot spot.
    fn set_cursor_hot_spot(&self, x: i32, y: i32) {
        self.hot_spot.set((x.trunc::<u16>(), y.trunc::<u16>()));
    }
    /// Loads the cursor from a file; see [`Cursor::load_cursor_file`].
    fn load_cursor_a(&self, file_name: &EngineString) -> u32 {
        u32::from(self.load_cursor_file(file_name))
    }
    /// Stores the handle.
    fn set_cursor_handle(&self, handle: *mut c_void) {
        if self.handle.get() != handle {
            self.handle.set(handle);
        }
    }
    /// Setting the same buffer does nothing. Otherwise a reference is taken on the new buffer, the old one is released, and the new one is stored.
    fn set_cursor_buffer(&self, new_buffer: Option<&Rc<dyn BufferInterface>>) {
        let same = match (&*self.cursor_buffer.borrow(), new_buffer) {
            (Some(old), Some(new)) => Rc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let new = new_buffer.cloned();
        let old = self.cursor_buffer.replace(new);
        drop(old);
    }
    /// Returns the stored cursor-support flag.
    fn system_has_cursor_support(&self) -> bool {
        self.named.get()
    }
    /// Returns the buffer without taking a new reference.
    fn get_cursor_buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        self.cursor_buffer.borrow().clone()
    }
    /// True when a buffer or a handle is held.
    fn is_loaded(&self) -> bool {
        self.cursor_buffer.borrow().is_some() || !self.handle.get().is_null()
    }
}

/// Looks up the segment for a key in the resource manager. The resource manager is not checked for null by `SLCursor::load`.
fn rm_find_db_segment(key: &PersistResourceKey) -> Option<Rc<dyn PersistDBSegment>> {
    ctx().rm().find_db_segment(key)
}

/// Builds a temporary file path into `out`, with the given extension if any.
pub(crate) fn file_make_temp_path_name(out: &mut EngineString, ext: Option<&EngineString>) -> bool {
    framework::file::make_temp_path_name(out, ext)
}

/// Deletes the file at the path. The result is ignored.
pub(crate) fn file_remove(path: &EngineString) {
    let _ = framework::file::DiskFile::delete(path.as_str());
}

#[cfg(test)]
mod cursor_platform_tests;
