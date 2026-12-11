//! A 32-byte description of a surface, passed by value to the blitters and returned from the lock calls.
//! Layout: `{ void* bits; int64 stride; uint32 width; uint32 height; uint32 colorType; uint32 bytesPerPixel }`.

#[derive(Clone, Copy, Debug)]
pub struct BufferSurfaceDesc {
    /// First byte of the first row that will be touched.
    pub bits: *mut u8,
    /// Bytes from one row to the next; negative when walking bottom-up.
    pub stride: isize,
    pub width: u32,
    pub height: u32,
    pub color_type: u32,
    pub bytes_per_pixel: u32,
    /// This exists only in Avenue, not in the original game's struct: the surface is the front
    /// end's UI layer ([`crate::buffer::BufferInterface::is_alpha_layer`]), whose alpha byte holds
    /// coverage (premultiplied) instead of the padding byte of X8R8G8B8. The span renderers and
    /// blitters keep it (opaque writes set it to 0xFF, and blends follow the "over" rule of
    /// [`layer_over_alpha`]). The colour channels are computed exactly as without it.
    pub layer: bool,
}

/// This exists only in Avenue, for the UI layer (see [`BufferSurfaceDesc::layer`]): the alpha
/// byte left on a layer pixel of alpha `old` by a blend of `weight` (out of 256, the weight every
/// 8888 blend of the engine uses for the colour). An opaque pixel (0xFF) stays opaque, so over an
/// opaque pixel the layer is the original's pixel. Over a hole (0), the result is the blend's
/// coverage, and the colour, blended towards the hole's 0, is premultiplied by it.
#[inline]
pub fn layer_over_alpha(old: u32, weight: u32) -> u32 {
    let old = old & 0xff;
    (old + (((255 - old) * weight.min(256) + 128) >> 8)).min(255)
}

impl Default for BufferSurfaceDesc {
    fn default() -> Self {
        Self {
            bits: std::ptr::null_mut(),
            stride: 0,
            width: 0,
            height: 0,
            color_type: 0,
            bytes_per_pixel: 0,
            layer: false,
        }
    }
}

/// `DrawSoftRender::cBltInfo`. `BltNoClip` only fills the color key (offset
/// 0x18) and the "has key" byte (0x1c); the rest is unused there.
#[derive(Clone, Copy, Debug, Default)]
pub struct BltInfo {
    pub color_key: u32,
    pub has_color_key: bool,
}
