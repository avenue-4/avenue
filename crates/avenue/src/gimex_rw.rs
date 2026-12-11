//! Reader and writer for image files, handing a file to the image C API (`av_image::gopenlib` and `av_image::writer`).
//! A file is an `Rc<dyn framework::ini::IniFileSource>`. A frame's info is a [`GimexInfo`]: `get_frame_info` hands out a `Box` and `free_g_info` drops it. The pixels are a byte slice.
//! The module lock is not kept. The image layer selects the module from a process-wide table, but here the module is passed to each call (`Reader` and `Writer` carry it), so there is no shared state to guard. Nothing here can block, so the two-step begin-write needs no recursive lock.
//! The codecs read the file's bytes (`IniFileSource::contents`), taken at `begin_read`. The writer's bytes go to the file in one write at `end_write`, rather than being written while the codec runs.
//! The handle is a `av_image::gopenlib::Reader`. The NULL modules (0, 7..47) have no handle, so opening them returns 0. The codecs always have one.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use av_iface::PersistDBSerialRecord;
use av_image::gopenlib::{self, Module, Reader};
use av_image::info::GimexInfo;
use av_image::stream::StreamKind;
use av_image::writer::Writer;
use framework::Object;
#[cfg(test)]
use framework::cast::*;
use framework::ini::IniFileSource;

/// Interface ID of the image reader interface.
pub const IID_IGZ_GIMEX_READER: u32 = 0xca31_6beb;
/// Interface ID of the image writer interface.
pub const IID_IGZ_GIMEX_WRITER: u32 = 0x2a31_6c43;
/// Class ID of the image reader.
pub const CLSID_GZ_GIMEX_READER: u32 = 0x2a31_6c02;
/// Class ID of the image writer.
pub const CLSID_GZ_GIMEX_WRITER: u32 = 0xca31_6c55;
/// Class ID of the adapter that presents a DB serial record as a file, created when a record is set as input or output.
const CLSID_GZ_DB_SERIAL_RECORD_AS_IGZ_FILE: u32 = 0x0a32_c0da;

/// The reader interface, with methods in vtable order.
pub trait GimexReaderInterface: Object {
    /// Sets the file to read from.
    fn set_input(&self, file: Option<&Rc<dyn IniFileSource>>) -> bool;
    /// Sets the input to a DB serial record, which is wrapped as a file.
    fn set_input_record(&self, rec: Option<&Rc<dyn PersistDBSerialRecord>>) -> bool;
    /// Starts a read with a module hint and a frame count out-parameter.
    fn begin_read(&self, hint: u32, frames: &mut u32) -> bool;
    /// Starts a read, choosing the module by file extension.
    fn begin_read_ext(&self, ext: &str, frames: &mut u32) -> bool;
    /// Returns the info for one frame, or None.
    fn get_frame_info(&self, frame: u32) -> Option<Box<GimexInfo>>;
    /// Decodes a frame's pixels into the buffer at the given stride.
    fn get_frame_pixels(&self, info: &GimexInfo, pixels: &mut [u8], stride: u32) -> bool;
    /// Releases frame info returned by `get_frame_info`.
    fn free_g_info(&self, info: Option<Box<GimexInfo>>) -> bool;
    /// Ends the current read.
    fn end_read(&self) -> bool;
}
framework::interface_id!(dyn GimexReaderInterface = IID_IGZ_GIMEX_READER);

/// The writer interface, with methods in vtable order.
pub trait GimexWriterInterface: Object {
    /// Sets the file to write to.
    fn set_output(&self, file: Option<&Rc<dyn IniFileSource>>) -> bool;
    /// Sets the output to a DB serial record, which is wrapped as a file.
    fn set_output_record(&self, rec: Option<&Rc<dyn PersistDBSerialRecord>>) -> bool;
    /// Starts a write with a module hint and a frame count.
    fn begin_write(&self, hint: u32, frames: u32) -> bool;
    /// Starts a write, choosing the module by file extension.
    fn begin_write_ext(&self, ext: &str, frames: u32) -> bool;
    /// Encodes one frame's pixels from the buffer at the given stride.
    fn put_frame_pixels(&self, info: &GimexInfo, pixels: &[u8], stride: u32) -> bool;
    /// Finishes the write.
    fn end_write(&self) -> bool;
}
framework::interface_id!(dyn GimexWriterInterface = IID_IGZ_GIMEX_WRITER);

/// Creates an instance of `CLSID_GZ_DB_SERIAL_RECORD_AS_IGZ_FILE`, calls SetDBSerialRecord(rec) on
/// it, and returns its file interface: what SetInput/SetOutput(PersistDBSerialRecord) hand to
/// the file overload. None when there is no framework or no such class to create.
fn record_as_file(rec: Option<&Rc<dyn PersistDBSerialRecord>>) -> Option<Rc<dyn IniFileSource>> {
    let f = av_iface::prelude::ctx()
        .create::<dyn av_lib::utility::DBSerialRecordAsFileInterface>(CLSID_GZ_DB_SERIAL_RECORD_AS_IGZ_FILE)?;
    f.set_db_serial_record(rec.cloned());
    f.as_igz_file()
}

/// Accepts a file only if it is open with the requested access bit (1 for read, 2 for write).
fn file_usable(file: Option<&Rc<dyn IniFileSource>>, bit: i32) -> Option<Rc<dyn IniFileSource>> {
    let f = file?;
    if !f.is_open() || f.open_access() & bit == 0 {
        return None;
    }
    Some(f.clone())
}

/// Finds the module for a file's path extension, or 0. An empty path is never looked up.
fn module_from_path(path: &str) -> u32 {
    if path.is_empty() {
        return 0;
    }
    gopenlib::find(framework::path::Path::from_path(path).extension()).0
}

/// The open image input: the file's bytes and the `GIMEX_open` handle over them.
struct OpenRead {
    /// SAFETY: `reader` borrows `data`'s heap block for `'static`; it is declared first so it is
    /// dropped first, and `data` is never touched while `reader` is alive.
    reader: Option<Reader<'static>>,
    #[allow(dead_code, reason = "owns the bytes that the reader borrows; it must live as long as the reader")]
    data: Box<[u8]>,
}

impl OpenRead {
    fn open(module: u32, owned_bytes: Vec<u8>, kind: StreamKind) -> (OpenRead, u32) {
        let owned_bytes = owned_bytes.into_boxed_slice();
        // SAFETY: the box's heap block does not move when the box does and outlives `reader`
        // (field order above).
        let bytes: &'static [u8] = unsafe { std::slice::from_raw_parts(owned_bytes.as_ptr(), owned_bytes.len()) };
        let has_handle = !matches!(Module::from_index(module), None | Some(Module::Null));
        let reader = has_handle.then(|| Reader::open_stream(module, bytes, kind));
        let frames = reader.as_ref().map_or(0, |r| r.frame_count().max(0).cast_unsigned());
        (OpenRead { reader, data: owned_bytes }, frames)
    }
}

/// The reader for image files. `file` holds the file, `reading` records whether a read is in
/// progress, and it also keeps the module, the image handle, and the reference count.
pub struct GimexReader {
    file: RefCell<Option<Rc<dyn IniFileSource>>>,
    reading: Cell<bool>,
    module: Cell<u32>,
    handle: RefCell<Option<OpenRead>>,
}

impl GimexReader {
    /// Creates a reader with no file, not reading, and no module or handle.
    pub fn new() -> Rc<Self> {
        Rc::new(GimexReader {
            file: RefCell::new(None),
            reading: Cell::new(false),
            module: Cell::new(0),
            handle: RefCell::new(None),
        })
    }

    /// Chooses the codec module for a read, or None if none fits. Hints 49 and 50 consult the file path. Hints 48 and 50 probe modules 1..47 by content and take the first with the highest score. Any other hint is the module itself.
    fn choose_module(hint: u32, file: &dyn IniFileSource, content: &[u8]) -> Option<u32> {
        if hint.wrapping_sub(48) > 2 {
            return Some(hint);
        }
        let mut found = 0;
        if hint.wrapping_sub(49) <= 1 {
            found = module_from_path(&file.get_path());
        }
        if (hint | 2) == 50 && found == 0 {
            let m = gopenlib::probe(content);
            return (m != 0).then_some(m);
        }
        (found != 0).then_some(found)
    }

    /// Releases the file when the reader is dropped: an open file is closed and then dropped.
    fn final_release(&self) {
        let f = self.file.borrow().clone();
        if let Some(f) = f {
            if f.is_open() {
                f.close();
            }
            self.set_input(None);
        }
    }
}

impl Drop for GimexReader {
    fn drop(&mut self) {
        self.final_release();
        // Nothing else needs freeing; the handle is dropped with it.
        let _ = self.handle.get_mut().take();
    }
}

impl Object for GimexReader {
    // Answers queries for the reader interface and the base interface.
    framework::interfaces! { GimexReader {
        dyn GimexReaderInterface,
        dyn Object,
    } }
    // Reference counting uses the `Rc`; releasing the last reference has no extra action.
}

impl GimexReaderInterface for GimexReader {
    /// Sets the input file. This ends any open read. The file is kept only if it is open for reading; otherwise the input becomes none. The previous file is released.
    fn set_input(&self, file: Option<&Rc<dyn IniFileSource>>) -> bool {
        if self.reading.get() {
            self.end_read();
        }
        let keep = file_usable(file, 1);
        let ok = keep.is_some();
        *self.file.borrow_mut() = keep;
        ok
    }

    /// Sets the input from a DB serial record, wrapped as a file and passed to `set_input`. Returns false if no wrapper is available.
    fn set_input_record(&self, rec: Option<&Rc<dyn PersistDBSerialRecord>>) -> bool {
        let Some(file) = record_as_file(rec) else { return false };
        self.set_input(Some(&file))
    }

    /// Begins a read. Fails while already reading, with no file, or when no module fits. Otherwise opens the file with the module, sets `frames` to the frame count, and marks the reader as reading.
    fn begin_read(&self, hint: u32, frames: &mut u32) -> bool {
        if self.reading.get() {
            return false;
        }
        let Some(file) = self.file.borrow().clone() else { return false };
        let data = file.contents();
        let Some(module) = Self::choose_module(hint, &*file, &data) else { return false };
        self.module.set(module);
        let kind = if file.is_db_record() { StreamKind::Record } else { StreamKind::File };
        let (open, n) = OpenRead::open(module, data, kind);
        *self.handle.borrow_mut() = Some(open);
        *frames = n;
        self.reading.set(true);
        true
    }

    /// Begins a read by extension: finds the module for the extension and begins the read with it. Fails if no module has that extension.
    fn begin_read_ext(&self, ext: &str, frames: &mut u32) -> bool {
        let m = gopenlib::find(ext).0;
        if m == 0 {
            return false;
        }
        self.begin_read(m, frames)
    }

    /// Returns the info for the given frame from the open handle.
    fn get_frame_info(&self, frame: u32) -> Option<Box<GimexInfo>> {
        let mut h = self.handle.borrow_mut();
        let r = h.as_mut()?.reader.as_mut()?;
        r.info(frame.cast_signed()).map(Box::new)
    }

    /// Decodes the frame's pixels. Fails unless a read is in progress.
    fn get_frame_pixels(&self, info: &GimexInfo, pixels: &mut [u8], stride: u32) -> bool {
        if !self.reading.get() {
            return false;
        }
        let mut h = self.handle.borrow_mut();
        let Some(r) = h.as_mut().and_then(|o| o.reader.as_mut()) else { return false };
        r.read(info, pixels, stride.cast_signed())
    }

    /// Frees the frame info. Always returns true.
    fn free_g_info(&self, info: Option<Box<GimexInfo>>) -> bool {
        drop(info);
        true
    }

    /// Ends the read. Fails unless a read is in progress. Otherwise closes the handle, returning 1 if there was a codec handle and 0 if not. Then clears the handle, the reading flag and the module.
    fn end_read(&self) -> bool {
        if !self.reading.get() {
            return false;
        }
        let open = self.handle.borrow_mut().take();
        let ok = open.is_some_and(|o| o.reader.is_some());
        self.reading.set(false);
        self.module.set(0);
        ok
    }
}

/// The writer for image files. `file` holds the file, `writing` records whether a write is in
/// progress, and it also keeps the image handle, the module, and the reference count.
pub struct GimexWriter {
    file: RefCell<Option<Rc<dyn IniFileSource>>>,
    writing: Cell<bool>,
    handle: RefCell<Option<Writer>>,
    module: Cell<u32>,
}

impl GimexWriter {
    /// Creates a new writer.
    pub fn new() -> Rc<Self> {
        Rc::new(GimexWriter {
            file: RefCell::new(None),
            writing: Cell::new(false),
            handle: RefCell::new(None),
            module: Cell::new(0),
        })
    }

    /// Opens the output file for writing with the given frame count, and records the result as the writing state.
    fn do_begin_write(&self, frames: u32) -> bool {
        let w = Writer::open_frames(self.module.get(), frames.cast_signed());
        let ok = w.is_some();
        *self.handle.borrow_mut() = w;
        self.writing.set(ok);
        ok
    }

    /// Final release behaves the same as the reader's.
    fn final_release(&self) {
        let f = self.file.borrow().clone();
        if let Some(f) = f {
            if f.is_open() {
                f.close();
            }
            self.set_output(None);
        }
    }
}

impl Drop for GimexWriter {
    fn drop(&mut self) {
        self.final_release();
    }
}

impl Object for GimexWriter {
    // Queries the writer for interface id `0x2a316c43`, version 1.
    framework::interfaces! { GimexWriter {
        dyn GimexWriterInterface,
        dyn Object,
    } }
    // Reference counting is handled by `Rc`; releasing the last reference runs no extra action.
}

impl GimexWriterInterface for GimexWriter {
    /// Like `SetInput`, but checks the write bit (2) of `GetOpenModes`.
    fn set_output(&self, file: Option<&Rc<dyn IniFileSource>>) -> bool {
        if self.writing.get() {
            self.end_write();
        }
        let keep = file_usable(file, 2);
        let ok = keep.is_some();
        *self.file.borrow_mut() = keep;
        ok
    }

    /// Handles the output record the same way as the input-record setter.
    fn set_output_record(&self, rec: Option<&Rc<dyn PersistDBSerialRecord>>) -> bool {
        let Some(file) = record_as_file(rec) else { return false };
        self.set_output(Some(&file))
    }

    /// Returns false while already writing or when there is no file.
    /// Hints 49 and 50 select the module from the path's extension (false if there is none). Hint 48 always returns false, since no writer probing is done. Any other hint is used as the module.
    /// Then starts writing via the frame-based begin-write with `frames`.
    /// The hint is not forwarded to path lookup, which takes no argument.
    fn begin_write(&self, hint: u32, frames: u32) -> bool {
        if self.writing.get() {
            return false;
        }
        let Some(file) = self.file.borrow().clone() else { return false };
        if hint.wrapping_sub(48) < 3 {
            if hint.wrapping_sub(49) > 1 {
                return false;
            }
            let m = module_from_path(&file.get_path());
            if m == 0 {
                return false;
            }
            self.module.set(m);
        } else {
            self.module.set(hint);
        }
        self.do_begin_write(frames)
    }

    /// Looks up the module for the extension with `GIMEX_find` and begins writing with it.
    /// Returns false when no module handles that extension.
    fn begin_write_ext(&self, ext: &str, frames: u32) -> bool {
        let m = gopenlib::find(ext).0;
        if m == 0 {
            return false;
        }
        self.begin_write(m, frames)
    }

    /// Returns false unless a write is in progress; otherwise writes the frame via `GIMEX_write`.
    fn put_frame_pixels(&self, info: &GimexInfo, pixels: &[u8], stride: u32) -> bool {
        if !self.writing.get() {
            return false;
        }
        let mut h = self.handle.borrow_mut();
        let Some(w) = h.as_mut() else { return false };
        w.write(info, pixels, stride.cast_signed())
    }

    /// Returns false unless a write is in progress.
    /// Closes via `GIMEX_wclose`, which flushes the codec's bytes to the file (see the module docs), or uses 0 if there is no handle.
    /// Then clears the module, handle and writing state.
    fn end_write(&self) -> bool {
        if !self.writing.get() {
            return false;
        }
        let w = self.handle.borrow_mut().take();
        let ok = match w {
            Some(w) => {
                let bytes = w.close();
                let file = self.file.borrow().clone();
                if let Some(f) = file
                    && !bytes.is_empty()
                {
                    f.write(&bytes);
                }
                true
            }
            None => false,
        };
        self.module.set(0);
        self.writing.set(false);
        ok
    }
}

#[cfg(test)]
mod tests;
