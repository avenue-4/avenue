//! The FSH texture resource (type ID `0x7AB50E44`) and its factory.
//! The reader lives in `av_image::fsh`: `ShapeFile` handles the file container and `TextureLayout::read` parses it. This module adds the resource object, the factory's type gate and the info-only path.
//! Layout: a persist-resource base, a shape file, buffer info (frames, levels, width, height, format, data type, mip pointer table), and an info-only flag.

use av_image::fsh::{ShapeFile, TYPE_FSH, TYPE_FSH_ALT, TextureLayout};
use persist::dbpf::TGI;

use crate::texture_binding::TextureBufferInfo;

/// `ResTexture`.
pub const IID_IS3D_RES_TEXTURE: u32 = 0x1AB5_0C3F;
/// `COM_cFSHTextureFactoryCLSID` (registered by `COMDirector`).
pub const CLSID_FSH_TEXTURE_FACTORY: u32 = 0x3AB5_0E2A;

/// `FSHTexture`.
#[derive(Clone, Debug)]
pub struct FSHTexture {
    pub key: TGI,
    pub file: ShapeFile,
    pub layout: TextureLayout,
}

impl FSHTexture {
    /// `create_instance` accepts only type `0x7AB50E44`. `serial_read` also accepts `0x7AB50E45`, which no instance created by this factory can have.
    /// With `info_only` set, the shape file's info-only open always returns false on every path, so the info-only load always fails.
    pub fn read(key: TGI, bytes: &[u8], info_only: bool) -> Option<FSHTexture> {
        if key.type_id != TYPE_FSH {
            return None;
        }
        Self::serial_read(key, key.type_id, bytes, info_only)
    }

    /// Reads a resource of type `resource_type`.
    pub fn serial_read(key: TGI, resource_type: u32, bytes: &[u8], info_only: bool) -> Option<FSHTexture> {
        if resource_type != TYPE_FSH && resource_type != TYPE_FSH_ALT {
            return None;
        }
        if info_only {
            return None;
        }
        let mut file = ShapeFile::open_record(bytes)?;
        let layout = TextureLayout::read(resource_type, &mut file)?;
        Some(FSHTexture { key, file, layout })
    }

    /// `GetBufInfo()` (`this + 0x50`): the mip table points into the file bytes.
    pub fn buf_info(&self) -> TextureBufferInfo<'_> {
        let bytes = self.file.bytes();
        let l = &self.layout;
        TextureBufferInfo {
            frames: l.frames,
            levels: l.levels,
            width: l.width.cast_unsigned(),
            height: l.height.cast_unsigned(),
            format: l.format,
            data_type: l.data_type,
            level_data: l.level_offsets.iter().map(|&o| bytes.get(o..).unwrap_or(&[])).collect(),
        }
    }
}

/// The persist-resource base of the texture.
pub const IID_IGZ_PERSIST_RESOURCE: u32 = 0x456B_8F1D;

impl FSHTexture {
    /// Creates a default texture: the persist-resource base with key 0, a default shape file, and 41 zero bytes for the buffer info and the info-only flag.
    pub fn new() -> Self {
        FSHTexture {
            key: TGI { type_id: 0, group_id: 0, instance_id: 0 },
            file: ShapeFile::new(),
            layout: TextureLayout {
                format: 0,
                data_type: 0,
                width: 0,
                height: 0,
                levels: 0,
                frames: 0,
                level_offsets: Vec::new(),
                code: 0,
            },
        }
    }

    /// Interface IDs: the texture interface `0x1AB50C3F` returns this, the persist-resource interface `0x456B8F1D` returns the base, and any other ID (including the generic unknown interface `1`, which is not delegated to the base) returns
    ///     0.
    /// Every successful answer adds a reference; here the caller clones the `Rc` instead.
    pub fn query_interface(&self, iid: u32) -> bool {
        matches!(iid, IID_IS3D_RES_TEXTURE | IID_IGZ_PERSIST_RESOURCE)
    }
}

impl Default for FSHTexture {
    fn default() -> Self {
        Self::new()
    }
}

/// `FSHTextureFactory`: the factory itself holds nothing of its own (the
/// `PersistResourceFactory` base keeps the registration), so it is a unit type; the
/// reading is [`FSHTexture::read`] / [`FSHTexture::serial_read`].
#[derive(Debug, Default)]
pub struct FSHTextureFactory;

impl FSHTextureFactory {
    /// Returns 0: FSH textures are never written.
    pub fn serial_write(&self, _res: &FSHTexture, _rec: &mut [u8]) -> bool {
        false
    }
}

impl Drop for FSHTextureFactory {
    /// Empty destructor body: only the base cleanup runs.
    fn drop(&mut self) {}
}
