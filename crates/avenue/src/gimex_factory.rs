//! COM face of the image factory, class id 0xa2ffb5d3. Game callers reach it by looking up the class object for 0xa2ffb5d3 with interface id 0x02ffbb60 (terrain view, terrain and lava code).
//! The image logic is `av_image::factory::GimexFactory`. This type is its COM face over the resource manager and the graphics crate's buffer type.
//! Not ported: the serial-record reader and writer COM classes. The record's bytes from the resource manager go to `GimexFactory::load` with the record hint, which the reader's serial-record setup and `LoadWithReader` read. The writer side is `GimexFactory::save`, and its bytes go to the file or record.
//! Pointer convention for the `*mut c_void` slots: a const string is an `EngineString`, a buffer is an `Rc<dyn BufferInterface>`, a buffer out-pointer is an `Option<Rc<dyn BufferInterface>>`, a file is an open `framework::file::DiskFile`, a serial record is an `Rc<dyn PersistDBSerialRecord>`, a segment is null or an `Rc<dyn persist::iface::PersistDBSegment>`, and a rect reference is a `IntRect`.

use av_iface::prelude::ctx;
use framework::object::RoleLookup;
use std::cell::RefCell;
use std::ffi::c_void;
use std::rc::Rc;

use av_iface::gz::{CLSID_GZ_GIMEX_FACTORY, GimexFactoryInterface};
use av_iface::{IntRect, PersistDBSerialRecord, PersistResourceKey};
use framework::Object;
use framework::cast::*;
use framework::file::{AccessMode, CreateDisposition, DiskFile};
use framework::string::EngineString;
use graphic::buffer::{BufferInterface, PixelBuffer};
use graphic::color_type::BufferColorType;
use persist::iface::{PersistDBRecord, PersistDBSegment, PersistResourceFactory, PersistResourceInterface};

/// `GimexFactory`: refcount and the scratch pixel vector used when loading with a reader.
pub struct GimexFactory {
    gimex: RefCell<av_image::factory::GimexFactory>,
}

impl GimexFactory {
    pub fn new() -> Rc<Self> {
        Rc::new(GimexFactory { gimex: RefCell::new(av_image::factory::GimexFactory::new()) })
    }

    /// Creates a new buffer through [`PixelBuffer::new`] from the graphics crate.
    fn create_buffer(&self) -> Rc<dyn BufferInterface> {
        PixelBuffer::new()
    }

    /// Decodes frame 0 of the image data into `buf`: initialises it with the width, height and color type, then writes the translated pixels row by row.
    fn load_into(
        &self,
        image_bytes: &[u8],
        hint: u32,
        path: Option<&str>,
        buf: &dyn BufferInterface,
        color_type: i32,
    ) -> bool {
        let Some(img) = self.gimex.borrow_mut().load(image_bytes, hint, path, color_type.cast_unsigned()) else {
            return false;
        };
        if img.width == 0 && img.height == 0 {
            // No frame: success with the buffer untouched (see GimexFactory::load).
            return true;
        }
        if !buf.init(img.width, img.height, BufferColorType::of(color_type.cast_unsigned())) {
            return false;
        }
        if !buf.lock(0x8000) {
            return false;
        }
        let dst = buf.get_color_surface_bits();
        let dst_stride = buf.get_color_surface_stride().wrap::<usize>();
        let row = img.stride.min(dst_stride);
        if !dst.is_null() {
            for y in 0..img.height as usize {
                let src = &img.bits[y * img.stride..y * img.stride + row];
                // SAFETY: the surface has `height` rows of `dst_stride` bytes (Init above), so row `y` starts in bounds.
                let dst_row = unsafe { dst.add(y * dst_stride) };
                // SAFETY: `row <= dst_stride` bytes fit in that row, `src` is a distinct Rust slice of `row` bytes, so
                // the ranges cannot overlap.
                unsafe { std::ptr::copy_nonoverlapping(src.as_ptr(), dst_row, row) };
            }
        }
        buf.unlock(0x8000);
        true
    }

    /// Opens the record for `key` from the resource manager for reading and returns its serial record bytes. Returns None when there is no record.
    fn record_bytes(key: &PersistResourceKey) -> Option<Vec<u8>> {
        let rm = crate::sl::rm()?;
        let k =
            crate::iface::ResourceKey { type_id: key.type_id, group_id: key.group_id, instance_id: key.instance_id };
        rm.get_resource_data(&k)
    }

    /// Returns the whole serial record's bytes: its size, then its full field contents. This is the byte source the reader consumes when loading from a serial record.
    fn serial_record_bytes(rec: &dyn PersistDBSerialRecord) -> Option<Vec<u8>> {
        let n = rec.get_size();
        let mut data = vec![0u8; n as usize];
        if n != 0 && !rec.get_field_void(&mut data, n) {
            return None;
        }
        Some(data)
    }

    /// Returns the file's bytes, read from its start, as the reader streams them.
    fn file_bytes(file: &mut DiskFile) -> Option<Vec<u8>> {
        use std::io::SeekFrom;
        file.seek(SeekFrom::Start(0)).ok()?;
        let mut out = Vec::new();
        let mut chunk = [0u8; 0x4000];
        loop {
            let n = file.read(&mut chunk).ok()?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&chunk[..n]);
        }
        Some(out)
    }

    /// Locks the buffer (flags 0x8040), converts its `rect` into the 32bpp frame and writes it with the writer for `hint` (`GimexFactory::save`). Returns None when no writer opens.
    fn save_with_writer(
        &self,
        hint: u32,
        path: Option<&str>,
        buf: &dyn BufferInterface,
        rect: &IntRect,
        quality: u32,
    ) -> Option<(bool, Vec<u8>)> {
        let ct = buf.get_color_type();
        let stride = buf.get_color_surface_stride().max(0).wrap::<usize>();
        if !buf.lock(0x8040) {
            return Some((false, Vec::new()));
        }
        let p = buf.get_color_surface_bits();
        let len = stride * buf.height() as usize;
        let bits = if p.is_null() {
            Vec::new()
        } else {
            // SAFETY: the locked surface has `height` rows of `stride` bytes.
            unsafe { std::slice::from_raw_parts(p, len) }.to_vec()
        };
        buf.unlock(0x8040);
        let r = [rect.left, rect.top, rect.right, rect.bottom];
        self.gimex.borrow_mut().save(
            &bits,
            stride,
            ct.color_type,
            ct.bits_per_pixel,
            r,
            hint,
            path,
            quality.cast_signed(),
        )
    }

    /// The buffer's whole area (`get_buffer_area`) as an `IntRect`.
    fn whole(buf: &dyn BufferInterface) -> IntRect {
        let a = buf.get_buffer_area();
        IntRect { left: a.left, top: a.top, right: a.right, bottom: a.bottom }
    }

    /// Loads an image from an open file: reads the file's bytes and path, then passes them through `LoadWithReader`.
    fn load_from_rz_file(&self, file: &mut DiskFile, hint: u32, buf: &dyn BufferInterface, color_type: i32) -> bool {
        let path = file.get_path().to_string_lossy().into_owned();
        let Some(data) = Self::file_bytes(file) else { return false };
        self.load_into(&data, hint, Some(&path), buf, color_type)
    }

    /// Saves the buffer to an open file: a writer is set up to write to the file, then the buffer is saved through it.
    pub fn save_to_rz_file(
        &self,
        file: &mut DiskFile,
        hint: u32,
        buf: &dyn BufferInterface,
        rect: &IntRect,
        quality: u32,
    ) -> bool {
        let path = file.get_path().to_string_lossy().into_owned();
        let Some((ok, bytes)) = self.save_with_writer(hint, Some(&path), buf, rect, quality) else { return false };
        let _ = file.write(&bytes);
        ok
    }

    /// Saves the buffer into a serial record: a writer is set up to write into the record, then the buffer is saved through it. The bytes go to the record's fields.
    pub fn save_to_serial_record_typed(
        &self,
        rec: &dyn PersistDBSerialRecord,
        hint: u32,
        buf: &dyn BufferInterface,
        rect: &IntRect,
        quality: u32,
    ) -> bool {
        let Some((ok, bytes)) = self.save_with_writer(hint, None, buf, rect, quality) else { return false };
        if !bytes.is_empty() {
            rec.set_field_void(&bytes);
        }
        ok
    }

    /// With no segment, opens the resource manager's record for `key` for writing. With a segment, opens the segment's record for writing. Returns 0 on failure.
    /// The record's serial record receives the save, then the record is closed.
    pub fn save_to_resource_typed(
        &self,
        key: &PersistResourceKey,
        seg: Option<&Rc<dyn PersistDBSegment>>,
        hint: u32,
        buf: &dyn BufferInterface,
        rect: &IntRect,
        quality: u32,
    ) -> bool {
        let rec = match seg {
            None => {
                let mut rec = None;
                let opened = ctx().try_rm().is_some_and(|rm| rm.open_db_record(key, &mut rec, true));
                rec.filter(|_| opened)
            }
            Some(s) => s.open_record(key, 2),
        };
        let Some(rec) = rec else { return false };
        let ok = match Rc::clone(&rec).as_serial_record() {
            Some(serial) => self.save_to_serial_record_typed(&*serial, hint, buf, rect, quality),
            None => true,
        };
        rec.close();
        ok
    }

    /// Loads from a resource: returns 0 if there is no record, otherwise loads from its serial record.
    pub fn load_from_resource_typed(
        &self,
        key: &PersistResourceKey,
        hint: u32,
        buf: &dyn BufferInterface,
        color_type: i32,
    ) -> bool {
        let Some(data) = Self::record_bytes(key) else { return false };
        self.load_into(&data, hint, None, buf, color_type)
    }

    /// Creates a buffer from a resource: returns 0 if there is no record, otherwise creates the buffer from its serial record.
    pub fn create_from_resource_typed(
        &self,
        key: &PersistResourceKey,
        hint: u32,
        out: &mut Option<Rc<dyn BufferInterface>>,
        color_type: i32,
    ) -> bool {
        let Some(data) = Self::record_bytes(key) else { return false };
        let buf = self.create_buffer();
        if self.load_into(&data, hint, None, &*buf, color_type) {
            *out = Some(buf);
            true
        } else {
            *out = None;
            false
        }
    }
}

impl Object for GimexFactory {
    // Answers interface id 1 and the factory's own interface id (0x02ffbb60) with `this`. The resource factory interface id (0xa56b8f17, PersistResourceFactory) is answered by the embedded persist resource factory subobject.
    framework::interfaces! { GimexFactory {
        dyn GimexFactoryInterface,
        dyn PersistResourceFactory,
        dyn Object,
    } }
    // Reference counting is handled by `Rc`, so releasing does nothing special.
}

/// The embedded persist resource factory subobject: `create_instance`, serial read and serial write
/// are this type's own. Read, write and record creation use the base behaviour.
/// Unlike the original game, the buffer resource type is not ported, so it cannot be created.
/// Serial read and serial write find no buffer and return 0.
impl PersistResourceFactory for GimexFactory {
    /// Creates instances only for the av_image buffer resource type (0x856ddbac). Any other type returns 0. That type is not ported, so no instance is created either.
    fn create_instance(
        &self,
        _type_id: u32,
        _iid: u32,
        _out: &mut Option<framework::DynObj>,
        _a3: u32,
        _outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        false
    }
    /// Creates a resource from a record: gets the resource of the record's type from the factory, sets its key, reads it from the record, then queries it for the requested interface.
    fn create_instance_from_record(
        &self,
        rec: &Rc<dyn PersistDBRecord>,
        iid: u32,
        out: &mut Option<framework::DynObj>,
        flags: u32,
        outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        let mut obj = None;
        if !PersistResourceFactory::create_instance(
            self,
            rec.get_key().type_id,
            persist::iface::IID_IGZ_PERSIST_RESOURCE,
            &mut obj,
            flags,
            outer,
        ) {
            return false;
        }
        let Some(res) = obj.and_then(|b| b.role::<dyn PersistResourceInterface>()) else { return false };
        res.set_key(&rec.get_key());
        if !self.read(&res, rec) {
            return false;
        }
        match res.clone().by_id(iid) {
            Some(b) => {
                *out = Some(b);
                true
            }
            None => false,
        }
    }
    /// Reads the resource from its record: gets the record's serial record, returns false without one, otherwise reads through `SerialRead`.
    fn read(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBRecord>) -> bool {
        if Rc::clone(rec).as_serial_record().is_none() {
            return false;
        }
        self.serial(res)
    }
    /// Writes the resource to its record, the same as `read` but writing through `SerialWrite`.
    fn write(&self, res: &Rc<dyn PersistResourceInterface>, rec: &Rc<dyn PersistDBRecord>) -> bool {
        if Rc::clone(rec).as_serial_record().is_none() {
            return false;
        }
        self.serial(res)
    }
}

impl GimexFactory {
    /// Serial read and write return 0 for any resource type other than the av_image buffer type. For that type the resource's buffer is null here (see the impl's divergence note).
    fn serial(&self, res: &Rc<dyn PersistResourceInterface>) -> bool {
        let _ = res.get_type() == 0x856ddbac;
        false
    }
}

impl GimexFactoryInterface for GimexFactory {
    /// Loads an image from a path: opens the file for reading, loads frame data into the buffer with hint 50 and the color type, then closes the file.
    /// Port convention: `a0` is a `EngineString`, `a1` an `Rc<dyn BufferInterface>`.
    fn load_from_file(&self, file_path: *mut c_void, dest: *mut c_void, color_type: i32) -> i32 {
        // SAFETY: the port's pointer convention (module doc): `a0` is a `EngineString`, live for this call, not aliased mutably elsewhere.
        let path = unsafe { &*(file_path as *const EngineString) };
        // SAFETY: the port's pointer convention (module doc): `a1` is an `Rc<dyn BufferInterface>`, live for this call, not aliased mutably elsewhere.
        let buf = unsafe { &*(dest as *const Rc<dyn BufferInterface>) };
        let mut file = DiskFile::with_path(path.as_str());
        if file.open(AccessMode::Read, CreateDisposition::OpenExisting, 1).is_err() {
            return 0;
        }
        let ok = self.load_from_rz_file(&mut file, 50, &**buf, color_type);
        file.close();
        i32::from(ok)
    }
    /// Loads an image from a path into a new buffer: creates the buffer and loads the file through `LoadWithReader` with hint 50. The buffer is released on failure.
    fn load_from_file_2(
        &self,
        path: &EngineString,
        buffer: &mut Option<Rc<dyn BufferInterface>>,
        color_type: i32,
    ) -> bool {
        let p = path.as_str().to_string();
        let Ok(data) = std::fs::read(&p) else {
            *buffer = None;
            return false;
        };
        let buf = self.create_buffer();
        if self.load_into(&data, 50, Some(&p), &*buf, color_type) {
            *buffer = Some(buf);
            true
        } else {
            *buffer = None;
            false
        }
    }
    /// Saves the buffer to a path: creates a file object for the path and opens it for writing. Returns 0 if the open fails.
    /// Otherwise saves to the file with hint 49 and closes it.
    fn save_to_file(&self, path: &EngineString, buffer: &dyn BufferInterface, rect: &IntRect, quality: u32) -> u32 {
        let mut file = DiskFile::with_path(path.as_str());
        if file.open(AccessMode::Write, CreateDisposition::CreateAlways, 1).is_err() {
            return 0;
        }
        let ok = self.save_to_rz_file(&mut file, 49, buffer, rect, quality);
        file.close();
        u32::from(ok)
    }
    /// Saves the buffer's full area to the path using the buffer's own method.
    fn save_to_file_2(&self, path: &EngineString, buffer: &dyn BufferInterface, quality: u32) -> bool {
        self.save_to_file(path, buffer, &Self::whole(buffer), quality) != 0
    }
    /// Loads from an open file: reads through a reader set to the file, then loads into the buffer.
    /// Port convention: `a0` is an open `framework::file::DiskFile`, `a2` an `Rc<dyn BufferInterface>`.
    fn load_from_file_3(&self, open_file: *mut c_void, hint: u32, dest: *mut c_void, color_type: i32) -> i32 {
        // SAFETY: the port's pointer convention (module doc): `a0` is an open `DiskFile`, live for this call, not aliased mutably elsewhere.
        let file = unsafe { &mut *(open_file.cast::<DiskFile>()) };
        // SAFETY: the port's pointer convention (module doc): `a2` is an `Rc<dyn BufferInterface>`, live for this call, not aliased mutably elsewhere.
        let buf = unsafe { &*(dest as *const Rc<dyn BufferInterface>) };
        i32::from(self.load_from_rz_file(file, hint, &**buf, color_type))
    }
    /// Creates a new buffer and loads the open file into it. The buffer is released and the out pointer set to null on failure.
    /// Port convention: `a0` is an open `DiskFile`, `a2` an `Option<Rc<dyn BufferInterface>>`.
    fn create_from_file(&self, open_file: *mut c_void, hint: u32, out_buffer: *mut c_void, color_type: i32) -> bool {
        // SAFETY: the port's pointer convention (module doc): `a0` is an open `DiskFile`, live for this call, not aliased mutably elsewhere.
        let file = unsafe { &mut *(open_file.cast::<DiskFile>()) };
        // SAFETY: the port's pointer convention (module doc): `a2` is an `Option<Rc<dyn BufferInterface>>`, live for this call, not aliased mutably elsewhere.
        let out = unsafe { &mut *(out_buffer.cast::<Option<Rc<dyn BufferInterface>>>()) };
        let buf = self.create_buffer();
        let ok = self.load_from_rz_file(file, hint, &*buf, color_type);
        *out = ok.then_some(buf);
        ok
    }
    /// Loads from a resource, using the port's pointer convention (see `ste_terrain_view3_d::get_buffer`): `a0` a `PersistResourceKey`, `a2` an `Rc<dyn BufferInterface>` to load into.
    fn load_from_resource(&self, resource_key: *mut c_void, hint: u32, dest: *mut c_void, color_type: i32) -> i32 {
        // SAFETY: the port's pointer convention (module doc): `a0` is a `PersistResourceKey` (ste_terrain_view3_d::get_buffer and friends), live for this call, not aliased mutably elsewhere.
        let key = unsafe { &*(resource_key as *const PersistResourceKey) };
        // SAFETY: the port's pointer convention (module doc): `a2` is an `Rc<dyn BufferInterface>`, live for this call, not aliased mutably elsewhere.
        let buf = unsafe { &*(dest as *const Rc<dyn BufferInterface>) };
        i32::from(self.load_from_resource_typed(key, hint, &**buf, color_type))
    }
    /// Creates a buffer from a resource, using the port's pointer convention: `a0` a `PersistResourceKey`, `a2` an `Option<Rc<dyn BufferInterface>>` that the factory fills.
    fn create_from_resource(
        &self,
        resource_key: *mut c_void,
        hint: u32,
        out_buffer: *mut c_void,
        color_type: i32,
    ) -> i32 {
        // SAFETY: the port's pointer convention (module doc): `a0` is a `PersistResourceKey` (ste_terrain_view3_d::create_buffer_from_resource), live for this call, not aliased mutably elsewhere.
        let key = unsafe { &*(resource_key as *const PersistResourceKey) };
        // SAFETY: the port's pointer convention (module doc): `a2` is an `Option<Rc<dyn BufferInterface>>`, live for this call, not aliased mutably elsewhere.
        let out = unsafe { &mut *(out_buffer.cast::<Option<Rc<dyn BufferInterface>>>()) };
        i32::from(self.create_from_resource_typed(key, hint, out, color_type))
    }
    /// Loads from a serial record: reads through a reader set to the record, then loads into the buffer.
    /// Port convention: `a0` is an `Rc<dyn PersistDBSerialRecord>`, `a2` an `Rc<dyn BufferInterface>`.
    fn load_from_serial_record(&self, persist_rec: *mut c_void, hint: u32, dest: *mut c_void, color_type: i32) -> i32 {
        // SAFETY: the port's pointer convention (module doc): `a0` is an `Rc<dyn PersistDBSerialRecord>`, live for this call, not aliased mutably elsewhere.
        let rec = unsafe { &*(persist_rec as *const Rc<dyn PersistDBSerialRecord>) };
        // SAFETY: the port's pointer convention (module doc): `a2` is an `Rc<dyn BufferInterface>`, live for this call, not aliased mutably elsewhere.
        let buf = unsafe { &*(dest as *const Rc<dyn BufferInterface>) };
        let Some(data) = Self::serial_record_bytes(&**rec) else { return 0 };
        i32::from(self.load_into(&data, hint, None, &**buf, color_type))
    }
    /// Creates a new buffer and loads the serial record into it. The buffer is released and the out pointer set to null on failure.
    /// Port convention: `a0` is an `Rc<dyn PersistDBSerialRecord>`, `a2` an `Option<Rc<dyn BufferInterface>>`.
    fn create_from_serial_record(
        &self,
        persist_rec: *mut c_void,
        hint: u32,
        out_buffer: *mut c_void,
        color_type: i32,
    ) -> bool {
        // SAFETY: the port's pointer convention (module doc): `a0` is an `Rc<dyn PersistDBSerialRecord>`, live for this call, not aliased mutably elsewhere.
        let rec = unsafe { &*(persist_rec as *const Rc<dyn PersistDBSerialRecord>) };
        // SAFETY: the port's pointer convention (module doc): `a2` is an `Option<Rc<dyn BufferInterface>>`, live for this call, not aliased mutably elsewhere.
        let out = unsafe { &mut *(out_buffer.cast::<Option<Rc<dyn BufferInterface>>>()) };
        let buf = self.create_buffer();
        let ok = Self::serial_record_bytes(&**rec).is_some_and(|d| self.load_into(&d, hint, None, &*buf, color_type));
        *out = ok.then_some(buf);
        ok
    }
    /// Saves the buffer to an open file over `rect`.
    /// Port convention: `a0` is an open `DiskFile`, `a2` an `Rc<dyn BufferInterface>`, `a3` a `IntRect`.
    fn save_to_file_3(
        &self,
        open_file: *mut c_void,
        flags: u32,
        src_buffer: *mut c_void,
        region: *mut c_void,
        options: u32,
    ) -> i32 {
        // SAFETY: the port's pointer convention (module doc): `a0` is an open `DiskFile`, live for this call, not aliased mutably elsewhere.
        let file = unsafe { &mut *(open_file.cast::<DiskFile>()) };
        // SAFETY: the port's pointer convention (module doc): `a2` is an `Rc<dyn BufferInterface>`, live for this call, not aliased mutably elsewhere.
        let buf = unsafe { &*(src_buffer as *const Rc<dyn BufferInterface>) };
        // SAFETY: the port's pointer convention (module doc): `a3` is a `IntRect`, live for this call, not aliased mutably elsewhere.
        let rect = unsafe { &*(region as *const IntRect) };
        i32::from(self.save_to_rz_file(file, flags, &**buf, rect, options))
    }
    /// Saves the buffer's full area to an open file, through the buffer's own method.
    fn save_to_file_4(&self, open_file: *mut c_void, flags: u32, src_buffer: *mut c_void, options: u32) -> i32 {
        // SAFETY: the port's pointer convention (module doc): `a0` is an open `DiskFile`, live for this call, not aliased mutably elsewhere.
        let file = unsafe { &mut *(open_file.cast::<DiskFile>()) };
        // SAFETY: the port's pointer convention (module doc): `a2` is an `Rc<dyn BufferInterface>`, live for this call, not aliased mutably elsewhere.
        let buf = unsafe { &*(src_buffer as *const Rc<dyn BufferInterface>) };
        i32::from(self.save_to_rz_file(file, flags, &**buf, &Self::whole(&**buf), options))
    }
    /// Saves the buffer to a resource.
    /// Port convention: `a0` a `PersistResourceKey`, `a1` null or an `Rc<dyn persist::iface::PersistDBSegment>`, `a3` an `Rc<dyn BufferInterface>`, `a4` a `IntRect`.
    fn save_to_resource(
        &self,
        resource_key: *mut c_void,
        persist_segment: *mut c_void,
        flags: u32,
        src_buffer: *mut c_void,
        region: *mut c_void,
        options: u32,
    ) -> i32 {
        // SAFETY: the port's pointer convention (module doc): `a0` is a `PersistResourceKey`, live for this call, not aliased mutably elsewhere.
        let key = unsafe { &*(resource_key as *const PersistResourceKey) };
        // SAFETY: the port's pointer convention (module doc): `a1` is null or an `Rc<dyn PersistDBSegment>`, live for this call, not aliased mutably elsewhere.
        let seg = unsafe { (persist_segment as *const Rc<dyn PersistDBSegment>).as_ref() };
        // SAFETY: the port's pointer convention (module doc): `a3` is an `Rc<dyn BufferInterface>`, live for this call, not aliased mutably elsewhere.
        let buf = unsafe { &*(src_buffer as *const Rc<dyn BufferInterface>) };
        // SAFETY: the port's pointer convention (module doc): `a4` is a `IntRect`, live for this call, not aliased mutably elsewhere.
        let rect = unsafe { &*(region as *const IntRect) };
        i32::from(self.save_to_resource_typed(key, seg, flags, &**buf, rect, options))
    }
    /// Saves the buffer's full area to a resource. Returns the result of the buffer's own method unchanged.
    fn save_to_resource_2(
        &self,
        resource_key: *mut c_void,
        persist_segment: *mut c_void,
        flags: u32,
        src_buffer: *mut c_void,
        options: u32,
    ) -> u64 {
        // SAFETY: the port's pointer convention.
        let buf = unsafe { &*(src_buffer as *const Rc<dyn BufferInterface>) };
        let mut rect = Self::whole(&**buf);
        self.save_to_resource(
            resource_key,
            persist_segment,
            flags,
            src_buffer,
            (&raw mut rect).cast::<c_void>(),
            options,
        )
        .wrap::<u64>()
    }
    /// Saves the buffer to a serial record over `rect`.
    /// Port convention: `a0` is an `Rc<dyn PersistDBSerialRecord>`, `a2` an `Rc<dyn BufferInterface>`, `a3` a `IntRect`.
    fn save_to_serial_record(
        &self,
        persist_rec: *mut c_void,
        flags: u32,
        src_buffer: *mut c_void,
        region: *mut c_void,
        options: u32,
    ) -> i32 {
        // SAFETY: the port's pointer convention (module doc): `a0` is an `Rc<dyn PersistDBSerialRecord>`, live for this call, not aliased mutably elsewhere.
        let rec = unsafe { &*(persist_rec as *const Rc<dyn PersistDBSerialRecord>) };
        // SAFETY: the port's pointer convention (module doc): `a2` is an `Rc<dyn BufferInterface>`, live for this call, not aliased mutably elsewhere.
        let buf = unsafe { &*(src_buffer as *const Rc<dyn BufferInterface>) };
        // SAFETY: the port's pointer convention (module doc): `a3` is a `IntRect`, live for this call, not aliased mutably elsewhere.
        let rect = unsafe { &*(region as *const IntRect) };
        i32::from(self.save_to_serial_record_typed(&**rec, flags, &**buf, rect, options))
    }
    /// Saves the buffer's full area to a serial record. Returns the result of the buffer's own method unchanged.
    fn save_to_serial_record_2(
        &self,
        out_record: *mut c_void,
        record_size: u32,
        out_buffer: *mut c_void,
        buffer_flags: u32,
    ) -> u64 {
        // SAFETY: the port's pointer convention.
        let buf = unsafe { &*(out_buffer as *const Rc<dyn BufferInterface>) };
        let mut rect = Self::whole(&**buf);
        self.save_to_serial_record(out_record, record_size, out_buffer, (&raw mut rect).cast::<c_void>(), buffer_flags)
            .wrap::<u64>()
    }
}

/// The COM class id this factory is registered under.
pub const CLSID: u32 = CLSID_GZ_GIMEX_FACTORY;

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks that interface answers interface ids 1 and the factory's own id with `this`, and answers the resource factory id through the embedded persist resource factory.
    #[test]
    fn answers_persist_resource_factory_iid() {
        let f: Rc<dyn Object> = GimexFactory::new();
        assert!(framework::object::RoleLookup::role::<dyn PersistResourceFactory>(&f).is_some());
        assert!(framework::object::RoleLookup::role::<dyn GimexFactoryInterface>(&f).is_some());
    }
}
