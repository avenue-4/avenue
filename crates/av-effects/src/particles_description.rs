//! ParticlesDescriptionBase, fn:operator: port of the original game module (sheet R2-O0-09).
//!
//! The fields keep the offset names of tools/sc4skel.py: the parser and the readers (other
//! fichas) give them meaning. Values written as integers by the constructor are floats whose
//! bit pattern is cited next to them.

use ::av_lib::load_save_help::{read_s3d_vector3, read_vec_f32, read_vec_u32};
use av_iface::types::{BoundingBox, Vector2, Vector3};
pub use av_iface::types::{FxParticlesDescription, ParticlesDescriptionBase, TimedEffect, TractorPoint, Wiggle};
use av_iface::*;

use crate::effects_resource::read_records;

/// Reads a tractor point: two 3D vectors, then two 32-bit floats stored in the point's last two float fields.
/// Returns the result of the last float read.
pub fn read_tractor_point(s: &dyn IStream, p: &mut TractorPoint) -> bool {
    read_s3d_vector3(s, &mut p.position);
    read_s3d_vector3(s, &mut p.tangent);
    s.get_float32(&mut p.unknown_f32_18);
    s.get_float32(&mut p.scale)
}

/// `Clone` makes the full copy of this description.
/// Reading a 2D vector from the stream is handled by [`Self::assign`], which delegates to the shared load/save helper.
use ::av_lib::load_save_help::read_s3d_vector2;

// Reads a bounding box from the stream using the shared load/save helper.
use ::av_lib::load_save_help::read_s3d_bounding_box;

/// The original passes `&this->fNN` to the reader; the fields here are flat floats, so the value
/// goes through a copy of the current contents (a failed `GetFloat32` leaves it as it was, as in the
/// original).
fn rd_v2(s: &dyn IStream, x: &mut f32, y: &mut f32) {
    let mut v = Vector2 { x: *x, y: *y };
    read_s3d_vector2(s, &mut v);
    (*x, *y) = (v.x, v.y);
}

fn rd_v3(s: &dyn IStream, x: &mut f32, y: &mut f32, z: &mut f32) {
    let mut v = Vector3 { x: *x, y: *y, z: *z };
    read_s3d_vector3(s, &mut v);
    (*x, *y, *z) = (v.x, v.y, v.z);
}

fn rd_bbox(s: &dyn IStream, f: [&mut f32; 6]) {
    let [a, b, c, d, e, g] = f;
    let mut bb = BoundingBox { min: Vector3 { x: *a, y: *b, z: *c }, max: Vector3 { x: *d, y: *e, z: *g } };
    read_s3d_bounding_box(s, &mut bb);
    (*a, *b, *c) = (bb.min.x, bb.min.y, bb.min.z);
    (*d, *e, *g) = (bb.max.x, bb.max.y, bb.max.z);
}

/// The stream reader of FxParticlesDescription; the record itself lives in `av_iface::types`
/// (etapa J2), so the method that needs `av_lib` is an extension trait here.
pub trait ParticlesDescriptionRead {
    fn read_version1(&mut self, s: &dyn IStream) -> bool;
}

impl ParticlesDescriptionRead for FxParticlesDescription {
    /// Reads the version 1 layout in order: unsigned 8-, 16- and 32-bit integers, 32-bit floats, and a string.
    /// The first two 64-bit fields are read as 32-bit unsigned values and zero-extended.
    /// The three element counts are read as 32-bit values and size their lists as the records are read. If reading a count fails, it is treated as 0.
    /// Returns the result of the last float read, or false, ending the read, when a vector or list cannot be read.
    fn read_version1(&mut self, s: &dyn IStream) -> bool {
        let d = &mut self.base;
        let mut l52 = 0u32;
        s.get_uint32(&mut l52);
        d.qword_0 = u64::from(l52);
        s.get_uint32(&mut l52);
        d.qword_10 = u64::from(l52);
        rd_v2(s, &mut d.float_18, &mut d.float_1c);
        s.get_float32(&mut d.float_20);
        s.get_uint32(&mut d.dword_24);
        s.get_float32(&mut d.float_28);
        rd_v2(s, &mut d.float_2c, &mut d.float_30);
        rd_v2(s, &mut d.float_34, &mut d.float_38);
        rd_bbox(
            s,
            [&mut d.float_3c, &mut d.float_40, &mut d.float_44, &mut d.float_48, &mut d.float_4c, &mut d.float_50],
        );
        rd_v2(s, &mut d.float_54, &mut d.float_58);
        rd_bbox(
            s,
            [&mut d.float_5c, &mut d.float_60, &mut d.float_64, &mut d.float_68, &mut d.float_6c, &mut d.float_70],
        );
        s.get_float32(&mut d.float_74);
        s.get_float32(&mut d.float_78);
        s.get_float32(&mut d.float_7c);
        s.get_float32(&mut d.float_80);
        s.get_float32(&mut d.float_84);
        rd_v3(s, &mut d.float_88, &mut d.float_8c, &mut d.float_90);
        if !read_vec_f32(s, &mut d.floats_98) {
            return false;
        }
        s.get_uint32(&mut l52);
        let vectors = read_records(s, &mut d.vectors_b0, l52, Vector3::default, |v| {
            read_s3d_vector3(s, v);
            true
        });
        if !(vectors
            && read_vec_f32(s, &mut d.floats_c8)
            && read_vec_f32(s, &mut d.floats_e0)
            && read_vec_f32(s, &mut d.floats_f8)
            && read_vec_f32(s, &mut d.floats_110))
        {
            return false;
        }
        s.get_uint32(&mut d.dword_128);
        s.get_uint8(&mut d.byte_12c);
        s.get_uint8(&mut d.byte_12d);
        s.get_float32(&mut d.float_130);
        s.get_float32(&mut d.float_134);
        rd_v3(s, &mut d.float_138, &mut d.float_13c, &mut d.float_140);
        s.get_float32(&mut d.float_144);
        s.get_float32(&mut d.float_148);
        rd_v3(s, &mut d.float_14c, &mut d.float_150, &mut d.float_154);
        s.get_float32(&mut d.float_158);
        s.get_float32(&mut d.float_15c);
        s.get_uint32(&mut l52);
        let wiggles = read_records(s, &mut d.wiggles, l52, Wiggle::default, |w| {
            s.get_float32(&mut w.value_0);
            read_s3d_vector3(s, &mut w.vector_4);
            read_s3d_vector3(s, &mut w.vector_10);
            true
        });
        if !wiggles {
            return false;
        }
        s.get_float32(&mut d.float_178);
        rd_v2(s, &mut d.float_17c, &mut d.float_180);
        rd_v3(s, &mut d.float_184, &mut d.float_188, &mut d.float_18c);
        if !read_vec_f32(s, &mut d.floats_190) {
            return false;
        }
        for f in &mut d.floats_1a8 {
            s.get_float32(f);
        }
        s.get_float32(&mut d.float_1bc);
        s.get_float32(&mut d.float_1c0);
        s.get_float32(&mut d.float_1c4);
        rd_v2(s, &mut d.float_1c8, &mut d.float_1cc);
        // The inlined operator>>(IStream&, std::string&) with the shared `inString` static.
        let mut text = String::new();
        crate::misc_effect_definitions::read_std_string(s, &mut text);
        d.string_1d0 = text.into_bytes();
        s.get_uint16(&mut d.word_1e8);
        s.get_uint16(&mut d.word_1ea);
        s.get_float32(&mut d.float_1ec);
        rd_v2(s, &mut d.float_1f0, &mut d.float_1f4);
        rd_v2(s, &mut d.float_1f8, &mut d.float_1fc);
        s.get_float32(&mut d.float_200);
        s.get_float32(&mut d.float_204);
        rd_v3(s, &mut d.float_208, &mut d.float_20c, &mut d.float_210);
        s.get_float32(&mut d.float_214);
        s.get_float32(&mut d.float_218);
        s.get_float32(&mut d.float_21c);
        if !read_vec_f32(s, &mut d.floats_220) {
            return false;
        }
        s.get_float32(&mut d.float_238);
        s.get_uint32(&mut d.dword_23c);
        s.get_uint32(&mut l52);
        let points = read_records(s, &mut d.tractor_points, l52, TractorPoint::default, |p| {
            read_tractor_point(s, p);
            true
        });
        if !points {
            return false;
        }
        s.get_float32(&mut d.float_258);
        s.get_float32(&mut d.float_278);
        s.get_float32(&mut d.float_27c);
        if !read_vec_u32(s, &mut d.dwords_280) {
            return false;
        }
        s.get_float32(&mut d.float_298);
        s.get_float32(&mut d.float_29c);
        if !read_vec_f32(s, &mut d.floats_2a0) {
            return false;
        }
        s.get_float32(&mut d.float_2b8)
    }
}
