//! Cache of the textures a buffer is uploaded to when it is used as a blt source on the `SimGL` engine.
//! The render context installs it as the buffer's hardware cache when the buffer is set as an image.
//! The buffer is split by a [`TileSetup`] (16..256 pixel tiles); each tile is one driver texture. Refresh uploads the tiles again whenever the buffer changed (change counter) or the cache was invalidated (the transparent color changed). Buffers with a transparent color go through a scratch image where the color-keyed pixels lose their alpha.
//! Fields: the source buffer (not reference-counted by the cache), the uploaded texture handles, the texture format, the tile setup, a dirty flag, the change counter seen at the last refresh, and the last access clock.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use framework::Object;

use crate::buffer::{BufferHardwareCache, BufferInterface};
use crate::draw::image_util::{
    blt_colorkey_to_alpha_argb1555, blt_colorkey_to_alpha_argb4444, blt_colorkey_to_alpha_argb8888,
};
use crate::draw::system::draw_system;
use crate::draw::tile_setup::{SubTile, TileSetup};
use framework::cast::*;

/// What [`BufferSimGLCacheInterface::get_tile`] returns for one tile.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SimGLTile {
    /// The driver texture of the tile.
    pub texture: u32,
    /// Tile size (Size).
    pub size: (u32, u32),
    pub sub_tiles: Vec<SubTile>,
}

/// `d_100a2afe0`: the eGDInternalTextureFormat `CreateTexture` gets for color
/// types 2..=9 (4 for anything else).
const TEXTURE_FORMATS: [u32; 8] = [4, 4, 3, 4, 3, 2, 1, 4];

/// The `SimGL` buffer cache interface used by the render context when setting an image and when rendering a buffer to the screen.
/// Interface ID `0xeb4d101f`.
pub trait BufferSimGLCacheInterface: Object {
    /// slot 3 `GetTileCount`.
    fn get_tile_count(&self) -> u32;
    /// slot 4 `GetMaxFragments`.
    fn get_max_fragments(&self) -> u32;
    /// slot 5 GetTile(index, ...): the original's out parameters as one
    /// value.
    fn get_tile(&self, index: u32) -> SimGLTile;
}
framework::interface_id!(dyn BufferSimGLCacheInterface = super::ids::IID_IGZBUFFERSIMGLCACHE);

/// Plain-data scalar state of the cache.
#[derive(Clone, Copy, Debug, Default)]
struct SimGlCacheState {
    /// Texture format of the tiles.
    texture_format: u32,
    /// The textures need an upload.
    dirty: bool,
    /// The buffer's change counter at the last upload.
    change_counter: u32,
    /// Draw system clock of the last access.
    last_access: u32,
}

const _: fn() = || {
    fn s<T: Send + Sync>() {}
    s::<SimGlCacheState>()
};

/// BufferSimGLCache.
pub struct BufferSimGLCache {
    me: Weak<BufferSimGLCache>,
    /// 0x20
    buffer: RefCell<Option<Weak<dyn BufferInterface>>>,
    /// 0x28
    textures: RefCell<Vec<u32>>,
    /// 0x48
    tiles: RefCell<TileSetup>,
    /// Plain-data scalar state.
    st: RefCell<SimGlCacheState>,
}

impl BufferSimGLCache {
    /// Creates an empty cache that is not marked dirty.
    pub fn new() -> Rc<BufferSimGLCache> {
        Rc::new_cyclic(|w| BufferSimGLCache {
            me: w.clone(),
            buffer: RefCell::new(None),
            textures: RefCell::new(Vec::new()),
            tiles: RefCell::new(TileSetup::new()),
            st: RefCell::new(SimGlCacheState::default()),
        })
    }

    /// This cache as the draw system keeps it (a plain pointer there).
    fn as_registered(&self) -> Weak<dyn BufferHardwareCache> {
        self.me.clone()
    }

    fn buffer(&self) -> Option<Rc<dyn BufferInterface>> {
        self.buffer.borrow().as_ref().and_then(std::rc::Weak::upgrade)
    }

    /// Number of tiles the buffer is split into.
    pub fn get_tile_count(&self) -> u32 {
        self.tiles.borrow().get_tile_count()
    }

    /// Maximum number of fragments reported by this cache.
    pub fn get_max_fragments(&self) -> u32 {
        self.tiles.borrow().get_max_fragments_per_tile()
    }

    /// Returns the tile at `index`. An out-of-range index yields an empty tile, with texture 0 when no textures are allocated, instead of going out of bounds.
    pub fn get_tile(&self, index: u32) -> SimGLTile {
        let tiles = self.tiles.borrow();
        if index >= tiles.get_tile_count() {
            return SimGLTile::default();
        }
        let t = tiles.get_tile(index.cast_signed());
        SimGLTile {
            texture: self.textures.borrow().get(index as usize).copied().unwrap_or(0),
            size: (t.width, t.height),
            sub_tiles: t.sub_tiles.clone(),
        }
    }

    /// Shutdown: what the destructor runs too.
    fn shutdown_impl(&self) {
        if let Some(ds) = draw_system() {
            ds.unregister_buffer_cache(&self.as_registered());
        }
        self.shutdown_cache();
        *self.buffer.borrow_mut() = None;
    }

    /// The color-keyed upload of Refresh: every piece goes through
    /// `BltColorkeyToAlpha` into one scratch image (sized for the largest
    /// tile, zeroed once and not cleared between tiles), which is then
    /// loaded as the whole tile.
    #[allow(clippy::too_many_arguments)]
    fn upload_color_keyed(
        &self,
        driver: &dyn crate::simgl::driver::GDriverInterface,
        buffer: &dyn BufferInterface,
        color_type: u32,
        tex_type: u32,
        bits: *mut u8,
        stride: u32,
        bpp: u32,
    ) {
        let tiles = self.tiles.borrow();
        let count = tiles.get_tile_count().cast_signed();
        let key = buffer.get_transparent_color().unwrap_or(0);
        let mut max_area = 0u32;
        for i in 0..count {
            let t = tiles.get_tile(i);
            let a = t.height.wrapping_mul(t.width);
            if a >= max_area {
                max_area = a;
            }
        }
        let mut scratch = vec![0u8; max_area.wrapping_mul(bpp) as usize];
        let sel = color_type.wrapping_sub(4);
        for i in 0..count {
            let t = tiles.get_tile(i);
            let tw = t.width;
            for sub in &t.sub_tiles {
                if sel > 5 {
                    continue;
                }
                let src = bits.wrapping_add(
                    (u64::from(sub.src_y) * u64::from(stride)).wrap::<usize>() + sub.src_x.wrapping_mul(bpp) as usize,
                );
                let at = sub.tile_y.wrapping_mul(tw).wrapping_add(sub.tile_x);
                #[allow(clippy::multiple_unsafe_ops_per_block)]
                // one match: scratch offset and the conversion call per format
                // SAFETY: the pieces are clipped to the buffer and placed
                // inside their tile, which fits in the scratch image.
                unsafe {
                    match sel {
                        0 | 2 => blt_colorkey_to_alpha_argb1555(
                            scratch.as_mut_ptr().add(at.wrapping_mul(2) as usize),
                            i64::from(tw.wrapping_mul(2)),
                            src,
                            i64::from(stride),
                            sub.width,
                            sub.height,
                            key,
                        ),
                        3 => blt_colorkey_to_alpha_argb4444(
                            scratch.as_mut_ptr().add(at.wrapping_mul(2) as usize),
                            i64::from(tw.wrapping_mul(2)),
                            src,
                            i64::from(stride),
                            sub.width,
                            sub.height,
                            key,
                        ),
                        5 => blt_colorkey_to_alpha_argb8888(
                            scratch.as_mut_ptr().add(at.wrapping_mul(4) as usize),
                            i64::from(tw.wrapping_mul(4)),
                            src,
                            i64::from(stride),
                            sub.width,
                            sub.height,
                            key,
                        ),
                        // RGB565 and XRGB8888 keep whatever the scratch holds.
                        _ => {}
                    }
                }
            }
            let texture = self.textures.borrow().get(i.wrap::<usize>()).copied().unwrap_or(0);
            driver.load_texture_level(texture, 0, 0, 0, tw, t.height, 3, tex_type, tw, &scratch);
        }
    }

    /// The plain upload of Refresh: each piece is loaded straight from the buffer into its place in
    /// the tile texture, with the buffer's row length in pixels. A buffer without surfaces (the
    /// screen buffer) is uploaded all the same in the original, from its null bits plus the piece's
    /// offset.
    ///
    /// Unlike the original game, a buffer without surfaces loads nothing. A load with no bytes
    /// converts nothing (the texture loader reads only the bytes it is given) and only marked the
    /// texture's memory changed, so the whole tile went to the GPU again unchanged: a full-screen
    /// conversion loop and upload per `Swap`. The tiles keep the memory they had, the pixels drawn
    /// are the same.
    fn upload_direct(
        &self,
        driver: &dyn crate::simgl::driver::GDriverInterface,
        buffer: &dyn BufferInterface,
        tex_type: u32,
        bits: *mut u8,
        stride: u32,
        bpp: u32,
    ) {
        if bits.is_null() {
            return;
        }
        let tiles = self.tiles.borrow();
        let count = tiles.get_tile_count().cast_signed();
        let surface_len = stride as usize * buffer.height() as usize;
        for i in 0..count {
            let t = tiles.get_tile(i);
            for sub in &t.sub_tiles {
                let texture = self.textures.borrow().get(i.wrap::<usize>()).copied().unwrap_or(0);
                // stride / bpp: a signed 64-bit division in the original
                // (it faults on bpp 0).
                if bpp == 0 {
                    continue;
                }
                let row_length = (i64::from(stride) / i64::from(bpp.cast_signed())).trunc::<u32>();
                let offset = i64::from(sub.src_y.cast_signed())
                    .wrapping_mul(i64::from(stride))
                    .wrapping_add(i64::from(sub.src_x.cast_signed()).wrapping_mul(i64::from(bpp.cast_signed())));
                // The driver reads `height` rows of `row_length` pixels from
                // here; hand it the rest of the surface.
                let start = (offset.max(0).wrap::<usize>()).min(surface_len);
                // SAFETY: `bits` (not null, checked above) addresses `stride * height` bytes and
                // `start <= surface_len`.
                let from = unsafe { bits.add(start) };
                // SAFETY: as above, `surface_len - start` bytes follow `from` inside the surface.
                let data: &[u8] = unsafe { std::slice::from_raw_parts(from, surface_len - start) };
                driver.load_texture_level(
                    texture, 0, sub.tile_x, sub.tile_y, sub.width, sub.height, 3, tex_type, row_length, data,
                );
            }
        }
    }
}

impl BufferSimGLCacheInterface for BufferSimGLCache {
    fn get_tile_count(&self) -> u32 {
        BufferSimGLCache::get_tile_count(self)
    }
    fn get_max_fragments(&self) -> u32 {
        BufferSimGLCache::get_max_fragments(self)
    }
    fn get_tile(&self, index: u32) -> SimGLTile {
        BufferSimGLCache::get_tile(self, index)
    }
}

impl Object for BufferSimGLCache {
    // Exposes `Object`, `BufferHardwareCache` and `BufferSimGLCacheInterface`.
    framework::interfaces! { BufferSimGLCache {
        dyn Object,
        dyn BufferHardwareCache,
        dyn BufferSimGLCacheInterface,
    } }
}

impl BufferHardwareCache for BufferSimGLCache {
    fn as_simgl_cache(&self) -> Option<Rc<dyn BufferSimGLCacheInterface>> {
        let me: Rc<dyn BufferSimGLCacheInterface> = self.me.upgrade()?;
        Some(me)
    }
    /// Init(BufferInterface*): keeps the buffer and registers with the draw
    /// system (the original assumes the service exists).
    fn init(&self, buffer: Weak<dyn BufferInterface>) -> bool {
        *self.buffer.borrow_mut() = Some(buffer);
        if let Some(ds) = draw_system() {
            ds.register_buffer_cache(self.as_registered());
        }
        true
    }

    /// Shutdown: unregisters, frees the textures, forgets the buffer.
    fn shutdown(&self) -> bool {
        self.shutdown_impl();
        true
    }

    /// `InitCache`: splits the buffer into tiles and creates one texture per
    /// tile (format from the color type, one level, hint 1). Without a
    /// buffer or a driver the original would crash; here it fails.
    fn init_cache(&self, _arg: u32) -> bool {
        self.shutdown_cache();
        let Some(buffer) = self.buffer() else { return false };
        let area = buffer.get_buffer_area();
        self.tiles.borrow_mut().init(
            area.right.wrapping_sub(area.left).cast_unsigned(),
            area.bottom.wrapping_sub(area.top).cast_unsigned(),
            16,
            256,
            1,
        );
        let Some(gs) = crate::services::graphic_system() else { return false };
        let driver = gs.get_gdriver();
        let count = self.tiles.borrow().get_tile_count();
        if self.textures.borrow().is_empty() {
            let i = buffer.get_color_type().color_type.wrapping_sub(2);
            self.st.borrow_mut().texture_format = if i < 8 { TEXTURE_FORMATS[i as usize] } else { 4 };
        }
        self.textures.borrow_mut().resize(count as usize, 0);
        let texture_format = self.st.borrow().texture_format;
        if count != 0 {
            let Some(driver) = driver else { return false };
            for i in 0..count {
                let (w, h) = {
                    let tiles = self.tiles.borrow();
                    let t = tiles.get_tile(i.cast_signed());
                    (t.width, t.height)
                };
                let texture = driver.create_texture(texture_format, w, h, 1, 1);
                self.textures.borrow_mut()[i as usize] = texture;
            }
        }
        self.st.borrow_mut().dirty = true;
        true
    }

    /// `ShutdownCache`: deletes the textures (from a copy of the list, which
    /// is emptied first). Nothing happens without a driver.
    fn shutdown_cache(&self) -> bool {
        if self.textures.borrow().is_empty() {
            return true;
        }
        let Some(gs) = crate::services::graphic_system() else { return true };
        if let Some(driver) = gs.get_gdriver() {
            let textures = std::mem::take(&mut *self.textures.borrow_mut());
            driver.delete_textures(&textures);
        }
        true
    }

    /// `IsDirty`: also notices a buffer change through its change counter.
    fn is_dirty(&self) -> bool {
        let st = *self.st.borrow();
        if st.dirty {
            return true;
        }
        let Some(buffer) = self.buffer() else { return false };
        if buffer.get_change_counter() == st.change_counter {
            return false;
        }
        self.st.borrow_mut().dirty = true;
        true
    }

    fn invalidate(&self) {
        self.st.borrow_mut().dirty = true;
    }

    fn is_allocated(&self) -> bool {
        !self.textures.borrow().is_empty()
    }

    /// Refresh(clock): records the access, creates the textures if needed
    /// and uploads the tiles when the buffer changed.
    fn refresh(&self, clock: u32) -> bool {
        self.st.borrow_mut().last_access = clock;
        if self.textures.borrow().is_empty() {
            self.init_cache(clock);
        }
        if !self.is_dirty() {
            return true;
        }
        let Some(buffer) = self.buffer() else { return true };
        let color_type = buffer.get_color_type().color_type;
        let tex_type = if color_type == 9 {
            1
        } else if color_type == 7 {
            13
        } else {
            10
        };
        let bits = buffer.get_color_surface_bits();
        let stride = buffer.get_color_surface_stride().cast_unsigned();
        let bpp = buffer.get_bytes_per_pixel();
        if let Some(gs) = crate::services::graphic_system()
            && let Some(driver) = gs.get_gdriver()
        {
            if buffer.get_transparency() {
                // The color-keyed path reads the pixels: without surfaces
                // the original faults there, here nothing is uploaded.
                if !bits.is_null() {
                    self.upload_color_keyed(driver.as_ref(), buffer.as_ref(), color_type, tex_type, bits, stride, bpp);
                }
            } else {
                self.upload_direct(driver.as_ref(), buffer.as_ref(), tex_type, bits, stride, bpp);
            }
        }
        let counter = buffer.get_change_counter();
        let mut st = self.st.borrow_mut();
        st.dirty = false;
        st.change_counter = counter;
        true
    }

    fn get_last_access(&self) -> u32 {
        self.st.borrow().last_access
    }
}

impl Drop for BufferSimGLCache {
    /// ~BufferSimGLCache calls Shutdown.
    fn drop(&mut self) {
        self.shutdown_impl();
    }
}
