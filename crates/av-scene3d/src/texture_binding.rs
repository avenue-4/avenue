//! A binding is a ref-counted handle on the driver textures of one FSH resource (one texture per frame).
//! The factory keeps one reference itself. When a `Release` brings the count back to 1, the binding returns to the factory (`FreeBinding`), which puts it on the free list and trims the list to `freePoolMax` bytes.
//! `SetFreePoolMax` does nothing, so `freePoolMax` stays 0 and a released binding is destroyed at once: its driver textures are deleted and its key is forgotten. The reuse path of `GetFreeBinding` therefore never finds anything.
//! Lookups (`GetBinding(key)`) go through a map keyed by (group, instance) of the resource key. On a miss, the FSH is loaded through the resource manager, its [`TextureBufferInfo`] is read, and the driver textures are created with `CreateTexture(internalFormat, w, h, levels, hints 2)`. Then every level of every frame is uploaded with `LoadTextureLevel`.
//! Registered as a system service at priority 1249000.

use av_iface::msg::{self, MessageId};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use graphic::simgl::driver::GDriverInterface;
use graphic::simgl_help::texture_format::find_bit_counts;
use persist::dbpf::TGI;

use crate::texture_utilities::ceil_pow2;
use framework::cast::*;

/// System service ID of the factory.
pub const SERVICE_ID_TEXTURE_BINDING_FACTORY: u32 = 0x1AC0_E11A;
/// `SystemService(448848154, 1249000)`.
pub const SERVICE_PRIORITY: i32 = 1_249_000;
/// `TextureBindingFactoryInterface`.
pub const IID_IS3D_TEXTURE_BINDING_FACTORY: u32 = 0xFAC0_E219;
/// Debug display interface of the texture factory.
pub const IID_IS3D_TEXTURE_FACTORY_DEBUG_DISPLAY: u32 = 0x088C_EB67;
/// `ResTexture`, the IID the factory asks the resource manager for.
pub const IID_IS3D_RES_TEXTURE: u32 = 0x1AB5_0C3F;
/// FSH resource `TypeID`.
pub const TYPE_FSH: u32 = 0x7AB5_0E44;
/// Default resource group of the factory, and the group used by `GetBinding(unsigned)`.
pub const DEFAULT_RES_GROUP: u32 = 0x1ABE_787D;
/// Message the factory listens to (registered for notifications under 0x8ACAA95F): re-upload every
/// keyed binding.
pub const MSG_RELOAD_TEXTURES: u32 = <msg::FlushBufferCaches as MessageId>::ID;
/// This exists only in Avenue (B0444): the free pool the game's factory keeps (bytes of driver
/// textures no model uses any more). The original's free pool maximum stays 0 (its setter is
/// empty), so every texture released when the models of one zoom level go away is deleted at once,
/// and zooming back decodes and uploads each of them again, a visible wave of textures over several
/// seconds. With this pool a released texture stays keyed on the free list (oldest trimmed first),
/// and `GetBinding(key)` takes it back without loading the FSH. Render-side only (driver objects),
/// no game state. Set by [`crate::com::TextureBindingFactoryCom::init`] outside the
/// deterministic mode.
pub const PORT_FREE_POOL_MAX_BYTES: u32 = 1024 << 20;

/// Texture instance bound when a layer's texture cannot be found (decimal 133775872, `0x07F94200`).
pub const FALLBACK_TEXTURE_ID: u32 = 0x07F9_4200;

/// The factor used to convert bytes to megabytes in the stats text: 2^-20 as an f32.
pub const PER_BYTE: f32 = f32::from_bits(0x3580_0000);

/// Formats the stats counters: counts as `%d`, and megabytes as `%1.1f` of the byte count times 2^-20, widened to f64.
/// The free and used totals are added in u32 before being converted to megabytes.
pub fn stats_text(free_bytes: u32, used_bytes: u32, used_count: u32, free_count: u32) -> String {
    let mb = |b: u32| f64::from(b.to_f32_lossy() * PER_BYTE);
    sprintf_stats(
        used_count,
        mb(used_bytes),
        free_count,
        mb(free_bytes),
        used_count.wrapping_add(free_count),
        mb(free_bytes.wrapping_add(used_bytes)),
    )
}

/// Formats the stats text: counts as signed decimals, megabytes through [`megabytes_text`].
fn sprintf_stats(used: u32, used_mb: f64, free: u32, free_mb: f64, total: u32, total_mb: f64) -> String {
    format!(
        "Textures: {} ({} MB) in use, {} ({} MB) awaiting reuse, {} ({} MB) total\n",
        used.cast_signed(),
        megabytes_text(used_mb),
        free.cast_signed(),
        megabytes_text(free_mb),
        total.cast_signed(),
        megabytes_text(total_mb),
    )
}

/// `%1.1f` through the C library in the "C" locale, so it rounds the way C's printf does and the
/// decimal point is '.' on every host.
fn megabytes_text(mb: f64) -> String {
    let mut buf = [0u8; 64];
    // SAFETY: the buffer is 64 bytes and the formatter writes at most that many; "%1.1f" takes one double.
    let n =
        unsafe { framework::string::c_locale::snprintf_f64(buf.as_mut_ptr().cast(), buf.len(), c"%1.1f".as_ptr(), mb) };
    String::from_utf8_lossy(&buf[..(n.max(0).wrap::<usize>()).min(buf.len() - 1)]).into_owned()
}

/// Bits per texel for each internal texture format the factory picks, indexed by format.
pub const INTERNAL_TEXTURE_FORMAT_BITS: [u32; 8] = [16, 24, 16, 16, 32, 4, 8, 8];

// `TextureBufferInfo`, `TextureBindingRef` and its object live in av_iface (the
// interfaces take them by type); re-exported here.
pub use av_iface::s3dlib::texture_binding::{BindingObj, TextureBindingOwner, TextureBindingRef, TextureBufferInfo};

/// The `SimGL` driver calls the factory makes (slots of `GDriverInterface`: 0x120
/// `DeleteTextures`, 0x190 `GetError`, 0x1E0 `CreateTexture`, 0x1E8 `LoadTextureLevel`).
pub trait TextureDriver {
    fn get_error(&self) -> u32;
    fn create_texture(&self, internal_format: u32, width: u32, height: u32, levels: u32, hints: u32) -> u32;
    #[allow(clippy::too_many_arguments)]
    fn load_texture_level(
        &self,
        texture: u32,
        level: u32,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        format: u32,
        data_type: u32,
        stride: u32,
        pixels: &[u8],
    ) -> bool;
    fn delete_textures(&self, textures: &[u32]);
}

/// Any `SimGL` driver of the `graphic` crate.
pub struct GDriverTextures(pub Rc<dyn GDriverInterface>);

impl TextureDriver for GDriverTextures {
    framework::delegate! { to self.0;
        fn get_error(&self) -> u32;
        fn create_texture(&self, internal_format: u32, width: u32, height: u32, levels: u32, hints: u32) -> u32;
        fn load_texture_level(&self, texture: u32, level: u32, x: u32, y: u32, width: u32, height: u32, format: u32, data_type: u32, stride: u32, pixels: &[u8]) -> bool;
        fn delete_textures(&self, textures: &[u32]);
    }
}

/// What the factory needs of `PersistResourceManagerInterface`: an FSH resource by key.
pub trait TextureSource {
    /// `GetResource(key, 0x1AB50C3F, out, 0, 0)` followed by `GetBufInfo()`; the
    /// closure receives the buffer info while the resource is held.
    fn with_texture(&self, key: &TGI, f: &mut dyn FnMut(&TextureBufferInfo<'_>));
}

/// The texture-binding service as the model-frame code uses it.
pub trait TextureBindingFactoryInterface {
    /// Slot 0x20: `GetBinding(const PersistResourceKey&, TextureBindingRef**)`.
    fn get_binding_key(&self, key: &TGI) -> Option<TextureBindingRef>;
    /// Looks up the binding for texture instance `id` in the constant default group, not the current resource group.
    fn get_binding_id(&self, id: u32) -> Option<TextureBindingRef> {
        self.get_binding_key(&TGI { type_id: TYPE_FSH, group_id: DEFAULT_RES_GROUP, instance_id: id })
    }
}

/// The factory as a binding sees it (the pool's `owner`).
struct PoolOwner(Weak<RefCell<Pool>>);

/// Called when a binding's last external reference is released, to return it to the factory.
/// Skipped if the pool is already borrowed, which happens when the release occurs inside one of the factory's own calls.
impl TextureBindingOwner for PoolOwner {
    fn free_binding_key(&self, key: usize) {
        if let Some(pool) = self.0.upgrade()
            && let Ok(mut p) = pool.try_borrow_mut()
        {
            p.free_binding(key);
        }
    }
}

/// Bookkeeping record for one binding (64 bytes).
#[derive(Debug)]
struct BindingRec {
    /// The factory's own reference to the binding.
    binding: Rc<BindingObj>,
    in_use: bool,
    /// The key's instance and group; instance 0 = not in the key map.
    key_instance: u32,
    key_group: u32,
    frames: u32,
    /// Parameters used to find the binding.
    levels: u32,
    width: u32,
    height: u32,
    /// Size in bytes.
    size: u32,
    /// Bit counts found for the format, `None` when finding them fails (stack garbage in the
    /// original).
    bits: Option<[u8; 4]>,
    texel_bits: u32,
    internal_format: u32,
    /// Port plumbing: this record's place in [`Pool::free_list`] while it is free (the release
    /// sequence number), so taking it back off the list is not a walk of the list.
    free_seq: u64,
}

/// Binding info: group, instance, levels, width, height, the four bit counts, and the texel bits as one byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureBindingInfo {
    pub group: u32,
    pub instance: u32,
    pub levels: u32,
    pub width: u32,
    pub height: u32,
    pub bits: Option<[u8; 4]>,
    pub texel_bits: u8,
}

/// The factory's state behind its `Rc` (the bindings point back at it).
struct Pool {
    driver: Option<Rc<dyn TextureDriver>>,
    source: Option<Rc<dyn TextureSource>>,
    /// A map from binding to record. Unlike the original game, which iterates it in hash order in
    /// `FlushAll`, this port iterates it in creation order (only the order of the `DeleteTextures`
    /// calls differs). B0330: a `BTreeMap`, not a std `HashMap`. The std map's per-process random
    /// hasher made its rehash-or-grow points (and so the game thread's allocation sequence) differ
    /// from run to run, which moved later objects to other arena addresses in the test kernel and
    /// changed the order of the address-hashed sets (the animation tick manager's tick buckets).
    recs: BTreeMap<usize, BindingRec>,
    order: Vec<usize>,
    /// A map from texture key to binding record, keyed (instance, group): the order of the key
    /// ordering (instance first) that `DoMessage` walks (measured on the original).
    by_key: BTreeMap<(u32, u32), usize>,
    /// A list of free binding records, oldest release first. Unlike the original game, this port
    /// uses an ordered
    /// map keyed by a release sequence number instead of a linked list (plumbing, B0444), so a
    /// `GetBinding(key)` hit
    /// takes its record off in O(log n) instead of walking a free pool of thousands of parked
    /// textures on every hit.
    /// Same order, same front, same back.
    free_list: BTreeMap<u64, usize>,
    /// The next release sequence number of [`Self::free_list`].
    free_seq_next: u64,
    /// +0x?? `freePoolMax`.
    free_pool_max: u32,
    /// Bytes free, bytes in use, bindings in use, and free bindings.
    free_bytes: u32,
    used_bytes: u32,
    used_count: u32,
    free_count: u32,
    internal_texture_bit_depth: u32,
    lod_offset: u32,
    res_group: u32,
    /// What the bindings point back at (each binding's owner): a weak handle on this pool behind
    /// the av_iface trait. Owned here, so it dies with the pool.
    owner: Rc<PoolOwner>,
}

/// `TextureBindingFactory`.
pub struct TextureBindingFactory {
    pool: Rc<RefCell<Pool>>,
}

impl Default for TextureBindingFactory {
    fn default() -> Self {
        Self::new()
    }
}

/// Picks the internal texture format used when creating or reusing a binding. `alpha` is the fourth bit count from the bit-count lookup.
/// When that lookup fails (data types 8, 9 and 11, the 4444/1555/565 codes 0x6D/0x7E/0x78, and the paletted/0x64/0x65 formats), the alpha count is uninitialised. This code treats it as a nonzero value other than 1 (leftover stack data), which yields 4 (32-bit) at the default 32-bit depth.
fn pick_internal_format(format: u32, alpha: Option<u32>, depth: u32) -> u32 {
    if format.wrapping_sub(7) < 2 {
        return 5;
    }
    if format == 10 {
        return 7;
    }
    if format == 9 {
        return 6;
    }
    let a = alpha.unwrap_or(0xFFFF_FFFF);
    if depth >= 24 {
        if a != 0 { 4 } else { 1 }
    } else if a == 0 {
        0
    } else {
        u32::from(a == 1) | 2
    }
}

impl Pool {
    /// Returns the (levels, width, height) to use for a binding of the given levels and size.
    fn find_binding_params(&self, levels: u32, width: u32, height: u32) -> (u32, u32, u32) {
        let w = ceil_pow2(width);
        let h = ceil_pow2(height);
        let off = if self.lod_offset < levels { self.lod_offset } else { levels.wrapping_sub(1) };
        let l = levels.wrapping_sub(off);
        let sw = (w >> (off & 31)).cast_signed();
        let sh = (h >> (off & 31)).cast_signed();
        (l, if sw <= 0 { 1 } else { sw.cast_unsigned() }, if sh <= 0 { 1 } else { sh.cast_unsigned() })
    }

    /// Looks for a free binding that fits the given texture buffer info and returns its index, if one exists.
    fn get_free_binding(&mut self, info: &TextureBufferInfo<'_>) -> Option<usize> {
        let bits = find_bit_counts(info.format, info.data_type);
        let fmt = pick_internal_format(info.format, bits.map(|b| b.alpha), self.internal_texture_bit_depth);
        let (levels, w, h) = self.find_binding_params(info.levels, info.width, info.height);
        if self.free_list.is_empty() {
            return None;
        }
        // With the free pool on (`freePoolMax` > 0), a keyed free binding is a warm texture kept for a zoom the player may return to. Reusing its driver texture for another key would only save a `CreateTexture`, but it discards the parked texels.
        // Occupant models release their old-zoom textures right before requesting the new zoom's textures of the same size. So every miss took the texture just parked, and each return to a zoom decoded and uploaded it again (measured in play).
        // So only unkeyed free bindings are reused here; `AdjustFreePoolSize` still trims the oldest. With `freePoolMax` 0 (the deterministic mode) the free list is always empty at this point and nothing changes.
        let keep_keyed = self.free_pool_max != 0;
        let (&seq, &k) = self.free_list.iter().find(|&(_, k)| {
            let r = &self.recs[k];
            !(keep_keyed && r.key_instance != 0)
                && r.frames == info.frames
                && r.levels == levels
                && r.width == w
                && r.height == h
                && r.internal_format == fmt
        })?;
        self.free_list.remove(&seq);
        let r = self.recs.get_mut(&k).unwrap();
        self.free_bytes = self.free_bytes.wrapping_sub(r.size);
        self.used_bytes = self.used_bytes.wrapping_add(r.size);
        self.free_count = self.free_count.wrapping_sub(1);
        self.used_count = self.used_count.wrapping_add(1);
        r.bits = bits.map(|b| [b.c0.trunc::<u8>(), b.c1.trunc::<u8>(), b.c2.trunc::<u8>(), b.alpha.trunc::<u8>()]);
        if r.key_instance != 0 {
            let key = (r.key_instance, r.key_group);
            r.key_instance = 0;
            r.key_group = 0;
            self.by_key.remove(&key);
        }
        Some(k)
    }

    /// Creates a new binding for the given texture buffer info and returns its index.
    fn create_new_binding(&mut self, info: &TextureBufferInfo<'_>) -> Option<usize> {
        let driver = self.driver.clone()?;
        let frames = info.frames;
        let (levels, width, height) = self.find_binding_params(info.levels, info.width, info.height);
        let bits = find_bit_counts(info.format, info.data_type);
        let fmt = pick_internal_format(info.format, bits.map(|b| b.alpha), self.internal_texture_bit_depth);
        let texel_bits = INTERNAL_TEXTURE_FORMAT_BITS[fmt as usize];
        driver.get_error();
        let mut textures = Vec::with_capacity(frames as usize);
        for i in 0..frames {
            textures.push(driver.create_texture(fmt, width, height, levels, 2));
            if driver.get_error() != 0 {
                driver.delete_textures(&textures[..i as usize]);
                return None;
            }
        }
        let (mut sum, mut w, mut h) = (0u32, width, height);
        for _ in 0..levels {
            sum = sum.wrapping_add(h.wrapping_mul(w));
            w >>= 1;
            h >>= 1;
        }
        let size = texel_bits.wrapping_mul(frames).wrapping_mul(sum) >> 3;
        let owner: Weak<dyn TextureBindingOwner> = Rc::downgrade(&self.owner) as Weak<dyn TextureBindingOwner>;
        let binding = Rc::new(BindingObj::new(textures, Some(owner)));
        let k = Rc::as_ptr(&binding) as usize;
        self.recs.insert(
            k,
            BindingRec {
                binding,
                in_use: false,
                key_instance: 0,
                key_group: 0,
                frames,
                levels,
                width,
                height,
                size,
                bits: bits.map(|b| [b.c0.trunc::<u8>(), b.c1.trunc::<u8>(), b.c2.trunc::<u8>(), b.alpha.trunc::<u8>()]),
                texel_bits,
                internal_format: fmt,
                free_seq: 0,
            },
        );
        self.order.push(k);
        self.used_bytes = self.used_bytes.wrapping_add(size);
        self.used_count = self.used_count.wrapping_add(1);
        Some(k)
    }

    /// Uploads every frame and every level the binding has, skipping the first `info.levels - rec.levels` levels of the data (LOD offset).
    /// No global convert flag is set around the uploads for internal format 4, since nothing reads such a flag here.
    fn set_binding_image_data(&self, k: usize, info: &TextureBufferInfo<'_>) {
        let (Some(r), Some(driver)) = (self.recs.get(&k), self.driver.as_ref()) else { return };
        let mut skip = info.levels.wrapping_sub(r.levels);
        for f in 0..info.frames {
            for level in 0..r.levels {
                let w = r.width >> (level & 31);
                let h = r.height >> (level & 31);
                let data = info.level_data.get(skip.wrapping_add(level) as usize).copied().unwrap_or(&[]);
                driver.load_texture_level(
                    r.binding.textures[f as usize],
                    level,
                    0,
                    0,
                    w,
                    h,
                    info.format,
                    info.data_type,
                    w,
                    data,
                );
            }
            skip = skip.wrapping_add(info.levels);
        }
    }

    /// Destroys a binding record, deleting its driver textures.
    fn destroy_binding(&mut self, k: usize) {
        let Some(r) = self.recs.remove(&k) else { return };
        self.order.retain(|&o| o != k);
        if r.key_instance != 0 {
            self.by_key.remove(&(r.key_instance, r.key_group));
        }
        if let Some(d) = &self.driver {
            d.delete_textures(&r.binding.textures[..r.frames as usize]);
        }
    }

    /// Trims the free list to the maximum size, removing the oldest entries first.
    fn adjust_free_pool_size(&mut self) -> u32 {
        while self.free_bytes > self.free_pool_max && !self.free_list.is_empty() {
            let (_, k) = self.free_list.pop_first().unwrap();
            self.free_count = self.free_count.wrapping_sub(1);
            let size = self.recs.get(&k).map_or(0, |r| r.size);
            self.free_bytes = self.free_bytes.saturating_sub(size);
            self.destroy_binding(k);
        }
        self.free_bytes
    }

    /// Returns a binding to the free list. Bindings this factory does not know are ignored.
    fn free_binding(&mut self, k: usize) -> u32 {
        let Some(r) = self.recs.get_mut(&k) else { return 0 };
        self.used_bytes = self.used_bytes.wrapping_sub(r.size);
        self.free_bytes = self.free_bytes.wrapping_add(r.size);
        self.used_count = self.used_count.wrapping_sub(1);
        self.free_count = self.free_count.wrapping_add(1);
        r.in_use = false;
        let seq = self.free_seq_next;
        self.free_seq_next = seq.wrapping_add(1);
        r.free_seq = seq;
        self.free_list.insert(seq, k);
        self.adjust_free_pool_size()
    }

    /// Empties the free list without changing the counters, destroys every binding (in use or not), and clears the key map.
    fn flush_all(&mut self) {
        self.free_list.clear();
        while let Some(&k) = self.order.first() {
            self.destroy_binding(k);
        }
        self.by_key.clear();
    }

    fn handle(&self, k: usize) -> TextureBindingRef {
        TextureBindingRef::from_obj(self.recs[&k].binding.clone())
    }
}

impl TextureBindingFactory {
    /// Creates a factory with free pool max 0, depth 32, LOD offset 0, and resource group `0x1ABE787D`.
    pub fn new() -> Self {
        let pool = Rc::new_cyclic(|me| {
            RefCell::new(Pool {
                driver: None,
                source: None,
                recs: BTreeMap::new(),
                order: Vec::new(),
                by_key: BTreeMap::new(),
                free_list: BTreeMap::new(),
                free_seq_next: 0,
                free_pool_max: 0,
                free_bytes: 0,
                used_bytes: 0,
                used_count: 0,
                free_count: 0,
                internal_texture_bit_depth: 32,
                lod_offset: 0,
                res_group: DEFAULT_RES_GROUP,
                owner: Rc::new(PoolOwner(me.clone())),
            })
        });
        TextureBindingFactory { pool }
    }

    /// Initialises the factory with the resource source and the graphics driver it needs.
    /// Registering the `MSG_RELOAD_TEXTURES` message is left to the caller, which forwards it to `do_message`.
    pub fn init(&self, driver: Rc<dyn TextureDriver>, source: Rc<dyn TextureSource>) -> bool {
        self.shutdown();
        let mut p = self.pool.borrow_mut();
        p.source = Some(source);
        p.driver = Some(driver);
        true
    }

    /// Flushes all bindings and drops the services.
    pub fn shutdown(&self) -> bool {
        let mut p = self.pool.borrow_mut();
        p.flush_all();
        p.driver = None;
        p.source = None;
        true
    }

    /// Sets the graphics driver. Returns false if it is the same driver (both none included).
    /// Otherwise, flushes all bindings, then replaces the old driver with the new one; the `Rc` moves in.
    pub fn set_gdriver(&self, driver: Option<Rc<dyn TextureDriver>>) -> bool {
        let mut p = self.pool.borrow_mut();
        let same = match (&p.driver, &driver) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        if same {
            return false;
        }
        p.flush_all();
        p.driver = driver;
        true
    }

    /// Returns an unkeyed binding for texels the caller owns: takes one from the free list if possible, else creates a new one.
    /// Uploads the image data and takes a reference to the binding.
    pub fn get_binding_info(&self, info: &TextureBufferInfo<'_>) -> Option<TextureBindingRef> {
        let mut p = self.pool.borrow_mut();
        let k = match p.get_free_binding(info) {
            Some(k) => k,
            None => p.create_new_binding(info)?,
        };
        p.recs.get_mut(&k).unwrap().in_use = true;
        p.set_binding_image_data(k, info);
        Some(p.handle(k))
    }

    /// Uploads image data into a binding. Does nothing for a binding this factory does not know.
    pub fn set_binding_image_data(&self, binding: &TextureBindingRef, info: &TextureBufferInfo<'_>) {
        self.pool.borrow().set_binding_image_data(binding.key(), info);
    }

    /// Slot 0x40: `GetBindingInfo(const TextureBindingRef*, TextureBindingInfo*)`.
    pub fn binding_info(&self, binding: &TextureBindingRef) -> Option<TextureBindingInfo> {
        let p = self.pool.borrow();
        let r = p.recs.get(&binding.key())?;
        Some(TextureBindingInfo {
            group: r.key_group,
            instance: r.key_instance,
            levels: r.levels,
            width: r.width,
            height: r.height,
            bits: r.bits,
            texel_bits: r.texel_bits.trunc::<u8>(),
        })
    }

    /// Sets the LOD offset.
    pub fn set_lod_offset(&self, v: u32) {
        self.pool.borrow_mut().lod_offset = v;
    }
    /// Sets the internal texture bit depth.
    pub fn set_internal_texture_bit_depth(&self, v: u32) {
        self.pool.borrow_mut().internal_texture_bit_depth = v;
    }
    /// Returns the current resource group.
    pub fn res_group(&self) -> u32 {
        self.pool.borrow().res_group
    }
    /// Sets the resource group. A new group zeroes the instance of every keyed record and forgets the keys; the bindings themselves stay.
    pub fn set_res_group(&self, group: u32) {
        let mut p = self.pool.borrow_mut();
        if p.res_group != group {
            let keys: Vec<usize> = p.by_key.values().copied().collect();
            for k in keys {
                if let Some(r) = p.recs.get_mut(&k) {
                    r.key_instance = 0;
                }
            }
            p.by_key.clear();
            p.res_group = group;
        }
    }
    /// Returns the free pool maximum in bytes.
    pub fn free_pool_max(&self) -> u32 {
        self.pool.borrow().free_pool_max
    }
    /// Intentionally empty, so the free pool maximum stays 0.
    pub fn set_free_pool_max(&self, _max: u32) {}
    /// This exists only in Avenue (B0444): sets `free_pool_max`, which the original's empty setter
    /// never does, and trims the free list to it; returns the free bytes left. See
    /// [`PORT_FREE_POOL_MAX_BYTES`] for why the game turns the free pool on.
    pub fn set_port_free_pool_max(&self, max: u32) -> u32 {
        let mut p = self.pool.borrow_mut();
        p.free_pool_max = max;
        p.adjust_free_pool_size()
    }
    /// Warms the FSH texture for `key` before the `GetBinding(key)` a model's first frame makes. The texture is read, decoded and uploaded now, and the temporary handle is released at once, so the binding waits keyed on the free list.
    /// The later lookup takes it back from the key map with no disk read, decode or upload. The zoom staging calls this outside the frame that swaps the models, which then only pays the key-map hit.
    /// Returns `None` with the free pool off (`freePoolMax` 0, where a released binding is destroyed at once, so warming would only waste the load) or before `Init`.
    /// Returns `Some(true)` when the key is resident (already, or loaded now), and `Some(false)` when the source has no such texture.
    /// A resident key is left where it is, whether in use or at its place on the free list.
    pub fn port_prewarm_key(&self, key: &TGI) -> Option<bool> {
        {
            let p = self.pool.borrow();
            if p.free_pool_max == 0 || p.source.is_none() || p.driver.is_none() {
                return None;
            }
            if let Some(k) = p.by_key.get(&(key.instance_id, key.group_id))
                && p.recs.contains_key(k)
            {
                return Some(true);
            }
        }
        // The handle drops here, outside any borrow of the pool: `FreeBinding` parks it keyed.
        Some(self.get_binding_key(key).is_some())
    }
    /// This exists only in Avenue (B0444): whether `key` has a binding in the key map (in use or
    /// parked free).
    pub fn port_is_resident(&self, key: &TGI) -> bool {
        let p = self.pool.borrow();
        p.by_key.get(&(key.instance_id, key.group_id)).is_some_and(|k| p.recs.contains_key(k))
    }
    /// Flushes the free list by trimming it with a temporary maximum of 0, and returns the trim result.
    pub fn flush_free_pool(&self) -> u32 {
        let mut p = self.pool.borrow_mut();
        let keep = p.free_pool_max;
        p.free_pool_max = 0;
        let r = p.adjust_free_pool_size();
        p.free_pool_max = keep;
        r
    }
    /// Flushes all bindings; see [`Pool::flush_all`].
    pub fn flush_all(&self) {
        self.pool.borrow_mut().flush_all();
    }
    /// Empty: texture density debugging has no effect.
    pub fn texture_density_debug(&self, _on: bool) {}

    /// Size of the free list.
    pub fn free_list_len(&self) -> usize {
        self.pool.borrow().free_list.len()
    }

    /// (bindings in use, their bytes, free bindings, their bytes).
    pub fn counters(&self) -> (u32, u32, u32, u32) {
        let p = self.pool.borrow();
        (p.used_count, p.used_bytes, p.free_count, p.free_bytes)
    }

    /// Writes the stats text into `out`, replacing its contents, and returns the length written.
    pub fn get_stats_string(&self, out: &mut String) -> i32 {
        *out = self.stats_string();
        out.len().trunc::<i32>()
    }

    /// The stats text, see [`stats_text`].
    pub fn stats_string(&self) -> String {
        let p = self.pool.borrow();
        stats_text(p.free_bytes, p.used_bytes, p.used_count, p.free_count)
    }

    /// On the reload-textures message, reloads every keyed FSH in key order and uploads each one again.
    pub fn do_message(&self, msg_type: u32) -> bool {
        if msg_type != MSG_RELOAD_TEXTURES {
            return true;
        }
        let (source, keys) = {
            let p = self.pool.borrow();
            let keys: Vec<((u32, u32), usize)> = p.by_key.iter().map(|(&k, &v)| (k, v)).collect();
            (p.source.clone(), keys)
        };
        let Some(source) = source else { return true };
        for ((instance, group), k) in keys {
            let key = TGI { type_id: TYPE_FSH, group_id: group, instance_id: instance };
            source.with_texture(&key, &mut |info| self.pool.borrow().set_binding_image_data(k, info));
        }
        true
    }
}

impl TextureBindingFactory {
    /// Interface ID 1 and the factory's own interface ID return this factory. The system-service ID returns the service sub-object and the debug-display ID returns the debug-display sub-object. Each successful query adds a reference, because the caller clones the `Rc`.
    pub fn query_interface(&self, iid: u32) -> bool {
        matches!(iid, 1 | 0xFAC0_E219 | 0x287F_B697 | 0x088C_EB67)
    }
}

impl Drop for TextureBindingFactory {
    /// Shuts the factory down, then the free list, key map and binding table are dropped along with the pool.
    fn drop(&mut self) {
        if self.pool.try_borrow_mut().is_ok() {
            self.shutdown();
        }
    }
}

impl TextureBindingFactoryInterface for TextureBindingFactory {
    fn get_binding_key(&self, key: &TGI) -> Option<TextureBindingRef> {
        let map_key = (key.instance_id, key.group_id);
        {
            let mut guard = self.pool.borrow_mut();
            let p = &mut *guard;
            // A key whose record was destroyed while its instance was 0 would dangle
            // in the original (DestroyBinding only erases keys with instance != 0);
            // the port drops such an entry and loads again.
            if let Some(&k) = p.by_key.get(&map_key)
                && !p.recs.contains_key(&k)
            {
                p.by_key.remove(&map_key);
            }
            if let Some(&k) = p.by_key.get(&map_key) {
                let r = p.recs.get_mut(&k).unwrap();
                if !r.in_use {
                    p.free_list.remove(&r.free_seq);
                    p.free_bytes = p.free_bytes.wrapping_sub(r.size);
                    p.used_bytes = p.used_bytes.wrapping_add(r.size);
                    p.free_count = p.free_count.wrapping_sub(1);
                    p.used_count = p.used_count.wrapping_add(1);
                    r.in_use = true;
                }
                return Some(p.handle(k));
            }
        }
        let source = self.pool.borrow().source.clone()?;
        let mut out = None;
        source.with_texture(key, &mut |info| {
            let mut p = self.pool.borrow_mut();
            let k = match p.get_free_binding(info) {
                Some(k) => k,
                None => match p.create_new_binding(info) {
                    Some(k) => k,
                    None => return,
                },
            };
            let r = p.recs.get_mut(&k).unwrap();
            r.in_use = true;
            r.key_group = key.group_id;
            r.key_instance = key.instance_id;
            p.by_key.insert(map_key, k);
            p.set_binding_image_data(k, info);
            out = Some(p.handle(k));
        });
        out
    }
}
