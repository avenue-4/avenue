//! An image buffer loaded from a resource key or a path.

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use av_iface::{BufferInterface, EngineString, PersistResourceKey};
use graphic::color_type::BufferColorType;

/// The resource type `load` uses when the key's type is 0 (PNG).
pub const TYPE_PNG: u32 = 0x856d_dbac;
/// The interface ID requested from the resource manager for the buffer resource (116479630).
pub const IID_BUFFER_RESOURCE: u32 = 0x06f1_568e;
/// CLSID of the buffer class, instantiated through the component factory when loading.
pub const CLSID_GZ_BUFFER: u32 = 0xc470_d325;
/// IID of the buffer interface.
pub const IID_IGZ_BUFFER: u32 = 0x2073_2180;
/// Boolean render property 33 (prefer-opaque). `load` reads it at offset 0x878 (= 33 * 0x40 + 0x38).
pub const BOOL_PREFER_OPAQUE: u32 = 33;
/// Lock flags used when converting the buffer (0x8010).
pub const CONVERT_LOCK_FLAGS: u32 = 0x8010;

pub use av_iface::{BufferResource, SLBufferResourceManager};

/// Creates a buffer object through the COM class factory, as `Load` uses it.
pub type GzcomCreateBuffer = Rc<dyn Fn(u32, u32) -> Option<Rc<dyn BufferInterface>>>;

thread_local! {
    static GZCOM_CREATE_BUFFER: RefCell<Option<GzcomCreateBuffer>> = const { RefCell::new(None) };
}

/// Replaces COM()->CreateInstance(CLSID_GZ_BUFFER, `IID_IGZ_BUFFER`) (tests; `None` restores the
/// default).
pub fn set_gzcom_create_buffer(f: Option<GzcomCreateBuffer>) {
    GZCOM_CREATE_BUFFER.with(|s| *s.borrow_mut() = f);
}

/// Creates a buffer object through the COM class factory. Unlike the original game, without an
/// installed factory this falls back to `PixelBuffer::new()`, the class COM registers for that CLSID
/// (as `graphic::buffer_extra::convert_buffer_from_format_to_format` does).
pub(crate) fn gzcom_create_buffer() -> Option<Rc<dyn BufferInterface>> {
    match GZCOM_CREATE_BUFFER.with(|s| s.borrow().clone()) {
        Some(f) => f(CLSID_GZ_BUFFER, IID_IGZ_BUFFER),
        None => Some(graphic::buffer::PixelBuffer::new() as Rc<dyn BufferInterface>),
    }
}

/// Bits per pixel paired with the color type when initialising a converted buffer. Covers types 2..9; 0 outside that range.
fn bits_for_color_type(color_type: u32) -> u32 {
    match color_type {
        2 => 8,
        3..=7 => 16,
        8 | 9 => 32,
        _ => 0,
    }
}

/// The color type enum, stored as a 4-byte integer.
pub type BufferColorTypeE = u32;

const ZERO_KEY: PersistResourceKey = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };

/// `cSLBuffer`.
pub struct SLBuffer {
    /// The loaded buffer.
    pub buffer: Option<Rc<dyn BufferInterface>>,
    /// Resource key.
    pub key: PersistResourceKey,
    /// The path.
    pub path: EngineString,
    /// The color type (1 in the `bool` constructor).
    pub color_type: BufferColorTypeE,
    /// The bool passed to the constructors, read by `Load`.
    pub flag: bool,
}

impl SLBuffer {
    /// Creates an empty buffer: nothing loaded, zero key, empty path, color type 1.
    pub fn new(is_shared: bool) -> Self {
        Self { buffer: None, key: ZERO_KEY, path: EngineString::new(), color_type: 1, flag: is_shared }
    }

    /// Creates a buffer from a key and color type, then loads it. The load result is ignored.
    pub fn from_key(key: &PersistResourceKey, color_type: BufferColorTypeE, is_shared: bool) -> Self {
        let mut b = Self { buffer: None, key: *key, path: EngineString::new(), color_type, flag: is_shared };
        b.load();
        b
    }

    /// Builds the key from type, group and instance IDs, then loads the buffer.
    pub fn from_ids(
        type_id: u32,
        group_id: u32,
        instance_id: u32,
        color_type: BufferColorTypeE,
        is_shared: bool,
    ) -> Self {
        let key = PersistResourceKey { type_id, group_id, instance_id };
        let mut b = Self { buffer: None, key, path: EngineString::new(), color_type, flag: is_shared };
        b.load();
        b
    }

    /// Creates a buffer from a path: zero key, a copy of the path, then loads it.
    pub fn from_path(path: &EngineString, color_type: BufferColorTypeE, is_shared: bool) -> Self {
        let mut p = EngineString::new();
        p.copy_from(path);
        let mut b = Self { buffer: None, key: ZERO_KEY, path: p, color_type, flag: is_shared };
        b.load();
        b
    }

    /// Loads the buffer. Returns true at once if it is already loaded and the flag is clear.
    /// With a path, loads the file in the requested color type. Otherwise resolves the key (type PNG when 0; with prefer-opaque, group 1 when that key exists) through the resource manager, using `GetPrivateResource` when the flag is set, and takes the resource's buffer.
    /// If the requested color type is not 1 and the buffer lacks it (e.g. type 3, 16 bits), converts it into a new buffer: Init(w, h, {type, bits}), with transparency removed around Lock(0x8010)/Blt/Unlock. Any failure leaves the buffer null.
    pub fn load(&mut self) -> bool {
        if self.buffer.is_some() && !self.flag {
            return true;
        }
        if self.path.strlen() != 0 {
            let gf = ctx().gf();
            let mut out: Option<Rc<dyn BufferInterface>> = None;
            gf.load_from_file_2(&self.path, &mut out, self.color_type.cast_signed());
            self.buffer = out;
            return self.buffer.is_some();
        }
        let mut key = self.key;
        // SL::spRM, unchecked in the original (a null crashes at its first call).
        let rm = ctx().try_sp_rm_buffer().expect("cSLBuffer::Load: SL::spRM is null");
        if key.type_id == 0 {
            key.type_id = TYPE_PNG;
        }
        let rp = ctx().render_properties();
        if rp.bool_value(BOOL_PREFER_OPAQUE) {
            key.group_id = 1;
            if !rm.test_for_key(&mut key) {
                key.group_id = self.key.group_id;
            }
        }
        let mut res: Option<Rc<dyn BufferResource>> = None;
        let ok = if self.flag {
            rm.get_private_resource(&key, IID_BUFFER_RESOURCE, &mut res, self.color_type)
        } else {
            rm.get_resource(&key, IID_BUFFER_RESOURCE, &mut res, self.color_type)
        };
        if ok && let Some(r) = &res {
            self.buffer = r.get_buffer();
        }
        if let Some(cur) = self.buffer.clone()
            && self.color_type != 1
        {
            // Reads the current color type, then checks it against a preset of {3,
            //             16}.
            let ct = cur.get_color_type();
            let convert = if self.color_type == 3 { ct.bits_per_pixel != 16 } else { self.color_type != ct.color_type };
            if convert {
                self.buffer = self.convert(&cur);
            }
        }
        drop(res);
        self.buffer.is_some()
    }

    /// Converts the loaded buffer to the requested color type. Yields the new buffer, or none on failure.
    fn convert(&self, cur: &Rc<dyn BufferInterface>) -> Option<Rc<dyn BufferInterface>> {
        let nb = gzcom_create_buffer()?;
        let w = cur.width();
        let h = cur.height();
        let ct = BufferColorType::new(self.color_type, bits_for_color_type(self.color_type));
        if !nb.init(w, h, ct) {
            return None;
        }
        let transparent = cur.get_transparent_color();
        if transparent.is_some() {
            cur.remove_transparency();
        }
        let out = if nb.lock(CONVERT_LOCK_FLAGS) {
            let src = cur.get_buffer_area();
            let dst = nb.get_buffer_area();
            nb.blt(&**cur, &src, &dst, None);
            nb.unlock(CONVERT_LOCK_FLAGS);
            Some(nb)
        } else {
            None
        };
        if let Some(c) = transparent {
            cur.set_transparency(c);
        }
        out
    }

    /// Drops the buffer, clearing the reference before releasing it.
    pub fn unload(&mut self) {
        drop(self.buffer.take());
    }

    /// Copies the resource key into the given key.
    pub fn get_res_key(&self, key: &mut PersistResourceKey) {
        *key = self.key;
    }

    /// Replaces the resource key with the given key.
    pub fn set_res_key(&mut self, key: &PersistResourceKey) {
        self.key = *key;
    }

    /// Sets the resource key from type, group and instance IDs.
    pub fn set_res_key_ids(&mut self, type_id: u32, group_id: u32, instance_id: u32) {
        self.key = PersistResourceKey { type_id, group_id, instance_id };
    }

    /// Replaces the stored path.
    pub fn set_path(&mut self, path: &EngineString) {
        self.path.copy_from(path);
    }

    /// Sets the color type.
    pub fn set_color_type(&mut self, color_type: BufferColorTypeE) {
        self.color_type = color_type;
    }
}

impl Drop for SLBuffer {
    /// Unloads the buffer, then releases the path. The path's second release finds it already null.
    fn drop(&mut self) {
        self.unload();
    }
}
