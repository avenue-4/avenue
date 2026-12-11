//! The vendored image libraries the game was linked with — IJG libjpeg 6a,
//! libpng 1.0.5 and zlib 1.1.3 — behind the image layer's own C glue in
//! `vendor/glue/` (see `build.rs`). Everything crosses the boundary as bytes: a
//! raw GINFO ([`GimexInfo::to_raw`]), the encoded file, a pixel buffer with its
//! length.

use crate::info::{GINFO_BYTES, GimexInfo};
use framework::cast::*;
use std::os::raw::{c_int, c_uint};

#[repr(C)]
struct Out {
    data: *mut u8,
    len: usize,
    cap: usize,
}

unsafe extern "C" {
    fn gimex_jpg_info(image: *const u8, len: c_uint, ginfo: *mut u8) -> c_int;
    fn gimex_jpg_read(
        image: *const u8,
        len: c_uint,
        ginfo: *const u8,
        dst: *mut u8,
        dst_len: usize,
        stride: c_int,
    ) -> c_int;
    fn gimex_jpg_write(ginfo: *const u8, pixels: *const u8, pixels_len: usize, stride: c_int, out: *mut Out) -> c_int;
    fn gimex_png_open(image: *const u8, len: c_uint) -> c_int;
    fn gimex_png_info(image: *const u8, len: c_uint, ginfo: *mut u8) -> c_int;
    fn gimex_png_read(
        image: *const u8,
        len: c_uint,
        ginfo: *const u8,
        dst: *mut u8,
        dst_len: usize,
        stride: c_int,
    ) -> c_int;
    fn gimex_png_write(ginfo: *const u8, pixels: *const u8, pixels_len: usize, stride: c_int, out: *mut Out) -> c_int;
    fn gimex_out_free(out: *mut Out);
}

/// A GSTREAM holds at most 4 GiB; longer inputs are cut there.
fn len32(bytes: &[u8]) -> c_uint {
    bytes.len().min(u32::MAX as usize).trunc::<c_uint>()
}

type InfoFn = unsafe extern "C" fn(*const u8, c_uint, *mut u8) -> c_int;
type ReadFn = unsafe extern "C" fn(*const u8, c_uint, *const u8, *mut u8, usize, c_int) -> c_int;
type WriteFn = unsafe extern "C" fn(*const u8, *const u8, usize, c_int, *mut Out) -> c_int;

fn info(f: InfoFn, bytes: &[u8]) -> Option<GimexInfo> {
    let mut raw = vec![0u8; GINFO_BYTES];
    // SAFETY: `bytes` is valid for `len32(bytes)` bytes and `raw` for GINFO_BYTES.
    let ok = unsafe { f(bytes.as_ptr(), len32(bytes), raw.as_mut_ptr()) };
    (ok != 0).then(|| GimexInfo::from_raw(&raw))
}

fn read(f: ReadFn, bytes: &[u8], info: &GimexInfo, dst: &mut [u8], stride: i32) -> bool {
    let raw = info.to_raw();
    // SAFETY: the glue bounds-checks every access to `dst` against `dst.len()`.
    unsafe { f(bytes.as_ptr(), len32(bytes), raw.as_ptr(), dst.as_mut_ptr(), dst.len(), stride) != 0 }
}

/// The buffer a glue writer allocated; freed exactly once on drop.
struct OutBuf(Out);

impl OutBuf {
    fn empty() -> Self {
        Self(Out { data: std::ptr::null_mut(), len: 0, cap: 0 })
    }

    /// The bytes the glue produced (empty when it allocated nothing).
    fn as_slice(&self) -> &[u8] {
        if self.0.data.is_null() {
            return &[];
        }
        // SAFETY: the glue set `data`/`len` to the buffer it allocated; it stays valid until `gimex_out_free`
        // runs in `drop`, which cannot happen while `self` is borrowed.
        unsafe { std::slice::from_raw_parts(self.0.data, self.0.len) }
    }
}

impl Drop for OutBuf {
    fn drop(&mut self) {
        // SAFETY: `self.0` owns what the glue allocated (or is empty); freed exactly once, here.
        unsafe { gimex_out_free(&raw mut self.0) };
    }
}

/// Runs a writer of the glue and returns its result code.
fn write(f: WriteFn, out: &mut Vec<u8>, info: &GimexInfo, pixels: &[u8], stride: i32) -> i32 {
    let raw = info.to_raw();
    let mut o = OutBuf::empty();
    // SAFETY: the glue bounds-checks every access to `pixels` (pointer and length passed together); `raw` is the
    // info the glue expects and `o.0` is a live out-parameter.
    let code = unsafe { f(raw.as_ptr(), pixels.as_ptr(), pixels.len(), stride, &raw mut o.0) };
    // Whatever the glue allocated is copied out, even when it reports a failure code.
    out.extend_from_slice(o.as_slice());
    code
}

pub(crate) fn jpg_info(bytes: &[u8]) -> Option<GimexInfo> {
    info(gimex_jpg_info, bytes)
}

pub(crate) fn jpg_read(bytes: &[u8], info: &GimexInfo, dst: &mut [u8], stride: i32) -> bool {
    read(gimex_jpg_read, bytes, info, dst, stride)
}

pub(crate) fn jpg_write(out: &mut Vec<u8>, info: &GimexInfo, pixels: &[u8], stride: i32) -> bool {
    write(gimex_jpg_write, out, info, pixels, stride) != 0
}

pub(crate) fn png_open(bytes: &[u8]) -> i32 {
    // SAFETY: `bytes` is valid for `len32(bytes)` bytes.
    unsafe { gimex_png_open(bytes.as_ptr(), len32(bytes)) }
}

pub(crate) fn png_info(bytes: &[u8]) -> Option<GimexInfo> {
    info(gimex_png_info, bytes)
}

pub(crate) fn png_read(bytes: &[u8], info: &GimexInfo, dst: &mut [u8], stride: i32) -> bool {
    read(gimex_png_read, bytes, info, dst, stride)
}

/// 0 failed, 1 written, 2 written without its end (a frame with no rows; see
/// `gimex_png_write`).
pub(crate) fn png_write(out: &mut Vec<u8>, info: &GimexInfo, pixels: &[u8], stride: i32) -> i32 {
    write(gimex_png_write, out, info, pixels, stride)
}
