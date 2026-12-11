//! Textures are indices into a table of handles. Freed indices are reused last-freed-first and keep the parameters they had; allocating a texture only resets its valid flag and size.
//! Texture 0 is created at device setup as a 1×1 opaque white ARGB8888 texture.

use std::cell::RefCell;
use std::rc::Rc;

use super::d3d::SurfaceRef;
use super::surface::TextureSurface;
use super::tex_convert::{self, DdPixelFormat, FormatInfo, TexOp};
use framework::cast::*;

/// cTexHandle (56 bytes).
#[derive(Clone)]
pub struct TexHandle {
    /// f0
    pub valid: bool,
    /// f4, f8
    pub width: u32,
    pub height: u32,
    /// fc
    pub levels: u32,
    /// f10 (`SetPriority`)
    pub priority: f32,
    /// f14: eGDInternalTextureFormat.
    pub internal_format: u32,
    /// f18: eGDTextureHintFlags (bit 0 set by SetPriority(0.95)).
    pub hints: u32,
    /// f1c..f28: the four eGDTextureParamType values (mag filter, min
    /// filter, wrap s, wrap t).
    pub params: [u32; 4],
    /// f30
    pub surface: Option<SurfaceRef>,
}

impl Default for TexHandle {
    /// The handle `NewTexture` appends (cTexHandle as built on its stack).
    fn default() -> Self {
        Self {
            valid: false,
            width: 0,
            height: 0,
            levels: 0,
            priority: 0.5,
            internal_format: 4,
            hints: 0,
            params: [0, 0, 3, 3],
            surface: None,
        }
    }
}

/// `nSGLDX7::cTextureManager`.
pub struct TextureManager {
    /// f10/f18 are set: Init ran and the device is present.
    pub has_device: bool,
    /// f20: format of each internal format (`Init_PopulateInternalFormatTable`).
    pub internal_formats: [FormatInfo; 8],
    /// f160: converter by [source format][internal format].
    pub converters: [[Option<TexOp>; 8]; 15],
    /// f520: the handles.
    pub handles: Vec<TexHandle>,
    /// f538: freed handle indices.
    pub free: Vec<u32>,
    initialized: bool,
}

impl Default for TextureManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TextureManager {
    pub fn new() -> Self {
        Self {
            has_device: false,
            internal_formats: [FormatInfo::default(); 8],
            converters: [[None; 8]; 15],
            handles: Vec::new(),
            free: Vec::new(),
            initialized: false,
        }
    }

    /// `cTextureManager::Init(dd`, device, formats): builds the format and
    /// converter tables and the default texture. Does nothing once done.
    pub fn init(&mut self, formats: &[FormatInfo]) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        self.has_device = true;
        self.internal_formats = tex_convert::populate_internal_format_table(formats);
        for (s, row) in self.converters.iter_mut().enumerate() {
            for (i, slot) in row.iter_mut().enumerate() {
                *slot = tex_convert::find_texture_converter(s.trunc::<u32>(), self.internal_formats[i].dest);
            }
        }
        self.create_default_textures();
    }

    /// `cTextureManager::CreateDefaultTextures`.
    fn create_default_textures(&mut self) -> bool {
        let t = self.new_texture();
        self.create_texture(t, 0, 4, 1, 1, 1);
        let white = 0xffff_ffffu32.to_le_bytes();
        self.load_texture_level(0, 0, 0, 0, 1, 1, 3, 1, 1, &white)
    }

    /// `cTextureManager::Shutdown`.
    pub fn shutdown(&mut self) {
        if !self.handles.is_empty() {
            self.free_texture(0);
        }
        self.handles.clear();
        self.free.clear();
        self.has_device = false;
        self.initialized = false;
    }

    fn handle(&self, t: u32) -> Option<&TexHandle> {
        self.handles.get(t as usize).filter(|h| h.valid)
    }

    /// `cTextureManager::NewTexture`.
    pub fn new_texture(&mut self) -> u32 {
        let t = if let Some(t) = self.free.pop() {
            t
        } else {
            self.handles.push(TexHandle::default());
            (self.handles.len() - 1).trunc::<u32>()
        };
        let h = &mut self.handles[t as usize];
        h.valid = true;
        h.width = 0;
        h.height = 0;
        t
    }

    /// `cTextureManager::FreeTexture`.
    pub fn free_texture(&mut self, t: u32) {
        let Some(h) = self.handles.get_mut(t as usize).filter(|h| h.valid) else {
            return;
        };
        h.surface = None;
        h.valid = false;
        self.free.push(t);
    }

    /// `cTextureManager::IsValid`.
    pub fn is_valid(&self, t: u32) -> bool {
        self.handle(t).is_some()
    }

    /// `cTextureManager::IsResident`: the handle is valid.
    pub fn is_resident(&self, t: u32) -> bool {
        self.is_valid(t)
    }

    /// `cTextureManager::HasTexture`: valid and with a surface.
    pub fn has_texture(&self, t: u32) -> bool {
        self.handle(t).is_some_and(|h| h.surface.is_some())
    }

    /// `cTextureManager::HasAlpha`: internal formats above 1 (RGB565 and
    /// RGB888) have alpha.
    pub fn has_alpha(&self, t: u32) -> bool {
        self.handle(t).is_some_and(|h| h.internal_format > 1)
    }

    /// `cTextureManager::TextureHandle`.
    pub fn texture_handle(&self, t: u32) -> Option<&TexHandle> {
        self.handle(t)
    }

    /// `cTextureManager::SetPriority`.
    pub fn set_priority(&mut self, t: u32, priority: f32) {
        if let Some(h) = self.handles.get_mut(t as usize).filter(|h| h.valid) {
            h.priority = priority;
            if priority == 0.95 {
                h.hints |= 1;
            }
        }
    }

    /// `cTextureManager::SetTextureParam`.
    pub fn set_texture_param(&mut self, t: u32, index: u32, new_value: u32) -> bool {
        let Some(h) = self.handles.get_mut(t as usize).filter(|h| h.valid) else {
            return false;
        };
        if index > 3 {
            return false;
        }
        h.params[index as usize] = new_value;
        true
    }

    /// `cTextureManager::GetTextureParams`.
    pub fn get_texture_params(&self, t: u32) -> Option<[u32; 4]> {
        self.handle(t).map(|h| h.params)
    }

    /// `cTextureManager::CreateTexture(handle`, hints, internalFormat, width,
    /// height, levels). Sizes must be 1..=4096. Without a device only the
    /// handle is updated.
    pub fn create_texture(
        &mut self,
        t: u32,
        hints: u32,
        internal_format: u32,
        width: u32,
        height: u32,
        levels: u32,
    ) -> bool {
        let has_device = self.has_device;
        let info = self.internal_formats.get(internal_format as usize).copied().unwrap_or_default();
        let Some(h) = self.handles.get_mut(t as usize).filter(|h| h.valid) else {
            return false;
        };
        if (width.wrapping_sub(1) | height.wrapping_sub(1)) > 4095 {
            return false;
        }
        h.hints = hints;
        h.width = width;
        h.height = height;
        h.levels = levels;
        h.internal_format = internal_format;
        h.surface = None;
        if !has_device {
            return true;
        }
        h.surface = Some(create_d3d_texture(t, &info.pixel_format(), width, height, levels));
        h.surface.is_some()
    }

    /// `cTextureManager::LoadTextureLevel(handle`, level, x, y, width,
    /// height, format, type, stride, data): converts the caller's pixels
    /// into the level's memory. `stride` is the source row length in
    /// pixels (0 = width). Compressed levels are only loaded whole (x = y
    /// = 0).
    #[allow(clippy::too_many_arguments)]
    pub fn load_texture_level(
        &mut self,
        t: u32,
        level: u32,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        format: u32,
        data_type: u32,
        stride: u32,
        data: &[u8],
    ) -> bool {
        let Some(h) = self.handles.get(t as usize) else {
            return false;
        };
        if !h.valid {
            return false;
        }
        let Some(surface) = h.surface.clone() else {
            return false;
        };
        if level != 0 && h.levels <= level {
            return false;
        }
        let Some(source) = tex_convert::translate_gd_format_to_source(format, data_type) else {
            return false;
        };
        let Some(op) = self.converters[source as usize][h.internal_format as usize] else {
            return false;
        };
        let bits = tex_convert::source_format_num_bits(source) as usize;
        let mut s = surface.borrow_mut();
        let (offset, pitch) = s.lock_level(level);
        let compressed = s.is_compressed();
        let dst_bpp = (s.format.bits >> 3) as usize;
        let mem = &mut s.memory_mut()[offset..];
        if !compressed {
            let src_pitch = (bits * (if stride == 0 { width } else { stride }) as usize) >> 3;
            let start = y as usize * pitch + dst_bpp * x as usize;
            if start <= mem.len() {
                tex_convert::run(op, &mut mem[start..], data, pitch, src_pitch, width as usize, height as usize);
            }
        } else if x | y == 0 {
            tex_convert::run(op, mem, data, pitch, pitch, pitch, 1);
        }
        s.generation += 1;
        true
    }

    /// `cTextureManager::InitDevice`: after a device change, recreates the
    /// surfaces of every sized texture (their pixels are lost).
    pub fn init_device(&mut self) {
        self.has_device = true;
        for t in 0..self.handles.len().trunc::<u32>() {
            let h = &self.handles[t as usize];
            if h.valid && h.width != 0 {
                let (hints, f, w, ht, l) = (h.hints, h.internal_format, h.width, h.height, h.levels);
                self.create_texture(t, hints, f, w, ht, l);
            }
        }
    }

    /// `cTextureManager::ShutdownDevice`: drops every surface.
    pub fn shutdown_device(&mut self) {
        for h in self.handles.iter_mut().filter(|h| h.valid) {
            h.surface = None;
        }
        self.has_device = false;
    }
}

/// `cTextureManager::CreateD3DTexture`: a mipmapped texture surface of the
/// given format (`IDirectDraw7::CreateSurface` on the Mac shim).
fn create_d3d_texture(t: u32, pf: &DdPixelFormat, width: u32, height: u32, levels: u32) -> SurfaceRef {
    Rc::new(RefCell::new(TextureSurface::new(t, width, height, levels.max(1), *pf)))
}
