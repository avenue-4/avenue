//! Texture surfaces.
//! A texture surface holds all of its mip levels in one block of memory in the surface's pixel format.
//! Locking a level marks the surface dirty; the device uploads the whole surface to its GL texture at the next draw that uses it.
//! The GL texture object's parameters and this module's own record of them live here too.

use super::tex_convert::{DDPF_FOURCC, DdPixelFormat};
use std::sync::Arc;

/// GL enums the texture object state uses.
pub mod gl {
    pub const NEAREST: u32 = 0x2600;
    pub const LINEAR: u32 = 0x2601;
    pub const NEAREST_MIPMAP_NEAREST: u32 = 0x2700;
    pub const LINEAR_MIPMAP_NEAREST: u32 = 0x2701;
    pub const NEAREST_MIPMAP_LINEAR: u32 = 0x2702;
    pub const LINEAR_MIPMAP_LINEAR: u32 = 0x2703;
    pub const CLAMP: u32 = 0x2900;
    pub const REPEAT: u32 = 0x2901;
    pub const RGBA4: u32 = 0x8056;
    pub const RGB5_A1: u32 = 0x8057;
    pub const RGB8: u32 = 0x8051;
    pub const RGBA8: u32 = 0x8058;
    pub const RGBA: u32 = 0x1908;
    pub const COMPRESSED_RGBA_S3TC_DXT1: u32 = 0x83f1;
    pub const COMPRESSED_RGBA_S3TC_DXT3: u32 = 0x83f2;
    pub const COMPRESSED_RGBA_S3TC_DXT5: u32 = 0x83f3;
}

/// GL internal format `MacOpenGL::GetOpenGLFormat` picks for a pixel format.
/// `FourCC` formats index `d_100a27bd0` by digit: DXT1 and DXT2 use the DXT1
/// format, DXT3 and DXT5 theirs, DXT4 falls back to plain RGBA.
// The explicit `3` arm documents the DXT2/DXT3 mapping next to the fallback.
#[allow(clippy::match_same_arms)]
pub fn gl_internal_format(pf: &DdPixelFormat) -> u32 {
    if pf.flags & DDPF_FOURCC != 0 {
        let k = pf.fourcc.wrapping_sub(0x3154_5844).rotate_left(8);
        return match k {
            0 | 1 => gl::COMPRESSED_RGBA_S3TC_DXT1,
            2 => gl::COMPRESSED_RGBA_S3TC_DXT3,
            3 => gl::RGBA,
            4 => gl::COMPRESSED_RGBA_S3TC_DXT5,
            _ => gl::RGBA,
        };
    }
    if pf.flags & 1 == 0 {
        if pf.bits == 32 { gl::RGB8 } else { gl::RGBA }
    } else if pf.bits == 16 {
        match pf.a {
            0x8000 => gl::RGB5_A1,
            0xf000 => gl::RGBA4,
            _ => gl::RGBA,
        }
    } else if pf.bits == 32 {
        gl::RGBA8
    } else {
        gl::RGBA
    }
}

/// `CDirectDrawSurface7::GetLevelSizeInBytes(width`, height, format).
pub fn level_size_in_bytes(width: u32, height: u32, pf: &DdPixelFormat) -> usize {
    if pf.flags & DDPF_FOURCC != 0 {
        if pf.fourcc & 0x00ff_ffff != 0x0054_5844 {
            return 0;
        }
        let digit = pf.fourcc >> 24;
        let block = if digit == 0x31 {
            8
        } else if digit.wrapping_sub(0x31) < 5 {
            16
        } else {
            0
        };
        let bw = if width == 0 { 1 } else { (width + 3) >> 2 };
        let bh = if height == 0 { 1 } else { (height + 3) >> 2 };
        return (bw * bh * block) as usize;
    }
    let bits = if pf.flags & 2 == 0 && pf.flags & 0x400 == 0 && pf.flags & 0x40 == 0 { 0 } else { pf.bits };
    (width.max(1) as usize * height.max(1) as usize * bits as usize) >> 3
}

/// Parameters of a GL texture object (GL's defaults for a new object).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlTexParams {
    pub wrap_s: u32,
    pub wrap_t: u32,
    pub mag_filter: u32,
    pub min_filter: u32,
    pub max_level: u32,
}

impl Default for GlTexParams {
    fn default() -> Self {
        Self {
            wrap_s: gl::REPEAT,
            wrap_t: gl::REPEAT,
            mag_filter: gl::LINEAR,
            min_filter: gl::NEAREST_MIPMAP_LINEAR,
            max_level: 1000,
        }
    }
}

/// The shim's `OpenGLTextureState`, kept as the surface's private data: what
/// it believes the GL object holds. GL calls the shim makes without going
/// through it (a filter set while the stage has no surface) change the
/// object but not this copy, so the two are kept apart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShimTexState {
    /// f4: the surface was locked since the last upload.
    pub dirty: bool,
    /// f8: glTexImage2D has defined the storage.
    pub defined: bool,
    /// f0 != 0: glGenTextures ran.
    pub created: bool,
    pub params: GlTexParams,
}

static NEXT_UID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A `Send` snapshot of a [`TextureSurface`] (see [`TextureSurface::snap`]): the cache key
/// (`uid`, `generation`), the description, the GL parameters and the shared memory.
#[derive(Clone, Debug)]
pub struct TexSnap {
    pub uid: u64,
    pub generation: u64,
    pub width: u32,
    pub height: u32,
    pub mip_count: u32,
    pub format: DdPixelFormat,
    pub memory: Arc<[u8]>,
    pub gl: GlTexParams,
    pub uploaded_levels: u32,
    pub refresh_levels: u32,
}

/// A texture surface: description, memory and GL state.
pub struct TextureSurface {
    /// Unique for the life of the process (the renderer's cache key).
    pub uid: u64,
    /// The texture handle the surface was created for (recordings and
    /// debugging only).
    pub debug_id: u32,
    pub width: u32,
    pub height: u32,
    /// dwMipMapCount (at least 1).
    pub mip_count: u32,
    pub format: DdPixelFormat,
    /// All levels, back to back.
    ///
    /// Shared copy-on-write (`Arc<[u8]>`): [`TextureSurface::snap`] hands the same bytes to a
    /// renderer thread, and a later write ([`TextureSurface::memory_mut`]) replaces them when a
    /// snapshot still holds them, so an in-flight frame keeps the bytes it was recorded with.
    pub memory: Arc<[u8]>,
    /// The GL texture object's parameters.
    pub gl: GlTexParams,
    /// Levels the GL object holds (defined by its first upload).
    pub uploaded_levels: u32,
    /// Levels the last upload refreshed from `memory`.
    pub refresh_levels: u32,
    /// The shim's bookkeeping.
    pub shim: ShimTexState,
    /// Bumped on every upload so the renderer knows to refresh its copy.
    pub generation: u64,
}

impl TextureSurface {
    /// `CDirectDrawSurface7::CDirectDrawSurface7` for a texture: memory for
    /// `mip_count` levels (`GetImageSizeInBytes`).
    pub fn new(debug_id: u32, width: u32, height: u32, mip_count: u32, format: DdPixelFormat) -> Self {
        let mut s = Self {
            uid: NEXT_UID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            debug_id,
            width,
            height,
            mip_count: mip_count.max(1),
            format,
            memory: Arc::from(Vec::new()),
            gl: GlTexParams::default(),
            uploaded_levels: 0,
            refresh_levels: 0,
            shim: ShimTexState::default(),
            generation: 0,
        };
        s.memory = vec![0u8; s.image_size_in_bytes()].into();
        s
    }

    /// The surface memory for writing (Lock): copy-on-write against any [`TexSnap`] still holding
    /// the bytes. This exists only in Avenue; the original writes the one buffer in place, and the
    /// copy keeps a recorded frame equal to what GL had already been given.
    pub fn memory_mut(&mut self) -> &mut [u8] {
        if Arc::get_mut(&mut self.memory).is_none() {
            self.memory = Arc::from(&*self.memory);
        }
        Arc::get_mut(&mut self.memory).expect("unique after copy")
    }

    /// The renderer's view of the surface: everything it reads, with the memory shared. This exists
    /// only in Avenue (the renderer thread cannot hold the shared, single-threaded surface handle).
    pub fn snap(&self) -> TexSnap {
        TexSnap {
            uid: self.uid,
            generation: self.generation,
            width: self.width,
            height: self.height,
            mip_count: self.mip_count,
            format: self.format,
            memory: Arc::clone(&self.memory),
            gl: self.gl,
            uploaded_levels: self.uploaded_levels,
            refresh_levels: self.refresh_levels,
        }
    }

    /// `CDirectDrawSurface7::GetImageSizeInBytes`.
    pub fn image_size_in_bytes(&self) -> usize {
        let (mut w, mut h) = (self.width, self.height);
        let mut total = 0;
        let mut level = 1;
        while w | h != 0 {
            let lw = w.max(1);
            let lh = h.max(1);
            total += level_size_in_bytes(lw, lh, &self.format);
            if level >= self.mip_count {
                break;
            }
            w = lw >> 1;
            h = lh >> 1;
            level += 1;
        }
        total
    }

    /// Size of mip level `level`, never below 1×1.
    pub fn level_dims(&self, level: u32) -> (u32, u32) {
        ((self.width >> level).max(1), (self.height >> level).max(1))
    }

    /// Whether the format is a `DXTn` `FourCC`.
    pub fn is_compressed(&self) -> bool {
        self.format.flags & DDPF_FOURCC != 0
    }

    /// `CDirectDrawSurface7::Lock` on mip level `level` (reached through
    /// GetAttachedSurface): (byte offset of the level, pitch). For
    /// compressed formats the pitch is the level's linear size. Marks the
    /// surface dirty, as Lock does for textures.
    pub fn lock_level(&mut self, level: u32) -> (usize, usize) {
        let (mut w, mut h) = (self.width, self.height);
        let mut offset = 0usize;
        let mut remaining = level + 1;
        let (lw, size) = loop {
            let lw = w.max(1);
            let lh = h.max(1);
            let size = level_size_in_bytes(lw, lh, &self.format);
            remaining -= 1;
            if remaining == 0 {
                break (lw, size);
            }
            offset += size;
            let more = (lw | lh) & !1 != 0;
            w = lw >> 1;
            h = lh >> 1;
            if !more {
                break (w, size);
            }
        };
        self.shim.dirty = true;
        let pitch = if self.is_compressed() {
            size
        } else {
            let bits = if self.format.flags & 0x442 == 0 { 0 } else { self.format.bits };
            ((bits * lw) >> 3) as usize
        };
        (offset, pitch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The renderer thread receives `TexSnap`s; the port needs them `Send + Sync` (no original
    /// counterpart, the original has one thread).
    #[test]
    fn tex_snap_is_send() {
        fn send<T: Send + Sync>() {}
        send::<TexSnap>();
    }

    /// A write after a snapshot must not change the snapshot's bytes (GL had already been given
    /// them at the last upload, 0x1000... `CDirectDrawSurface7::Lock` marks dirty only).
    #[test]
    fn write_after_snap_copies() {
        let pf = DdPixelFormat { flags: 0x41, bits: 32, ..Default::default() };
        let mut s = TextureSurface::new(1, 4, 4, 1, pf);
        let snap = s.snap();
        s.memory_mut()[0] = 9;
        assert_eq!(snap.memory[0], 0);
        assert_eq!(s.memory[0], 9);
        let snap2 = s.snap();
        s.memory_mut()[1] = 7;
        assert_eq!(snap2.memory[1], 0);
    }
}
