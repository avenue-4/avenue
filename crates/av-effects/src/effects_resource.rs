//! The persist factory of the effects resource. The generic persist-factory behaviour (COM plumbing, the other `CreateInstance`, `Read` and `Write`) comes from its base and is not defined here.

use framework::object::RoleLookup as _;

use av_api::prelude::ctx;
use av_iface::*;
use framework::DynObj;
use framework::cast::*;

/// Persist type id of the effects resource; the serial read and write checks compare against it.
pub const EFFECTS_RESOURCE_TYPE: u32 = 0xea51_18b0;
/// Class id under which the effects resource's class object is registered.
pub const CLSID_EFFECTS_RESOURCE: u32 = 0x2a51_18ad;
/// Class of EffectsResourceFactory (the COMDirector table entry).
pub const CLSID_EFFECTS_RESOURCE_FACTORY: u32 = 0xea51_18b5;

impl EffectsResource {
    /// The effects resource behind any interface handle to it, read from this crate's typed slot:
    /// the factory's serial read and write and the collection merge use the struct itself. None
    /// for an object this crate did not create (a test double).
    pub fn concrete<I: ?Sized>(handle: &Rc<I>) -> Option<Rc<EffectsResource>> {
        THREAD_STATE.with(|tls| tls.resources.get(handle))
    }
}

/// Factory for the effects resource. The base supplies the reference count and a lock; the base's interface lookup, `CreateInstance` from a record, `Read` and `Write` are provided here for this type.
pub struct EffectsResourceFactory {}

impl EffectsResourceFactory {
    /// Creates the factory with the base persist factory initialised and this type's vtable; nothing else is set up.
    pub fn new() -> Rc<Self> {
        Rc::new(EffectsResourceFactory {})
    }
}

impl Drop for EffectsResourceFactory {
    /// Teardown is entirely the base factory's; this type adds nothing.
    fn drop(&mut self) {}
}

impl Object for EffectsResourceFactory {
    // Interface lookup answers the two interface ids the base factory supports. Reference counting frees the object when the count reaches zero and has no other side effect.
    framework::interfaces! { EffectsResourceFactory {
        dyn PersistResourceFactory,
        dyn Object,
    } }
}

impl EffectsResourceFactory {
    /// Creates an instance for a type id. For the effects type, it gets the effects class object, asks it for the requested interface and releases the class object. For any other type it returns `None` and false. `None` is the null output.
    pub fn create_instance_of(&self, type_id: u32, iid: u32) -> Option<DynObj> {
        if type_id != EFFECTS_RESOURCE_TYPE {
            return None;
        }
        let obj = ctx().create::<dyn EffectsResourceInterface>(CLSID_EFFECTS_RESOURCE)?;
        obj.by_id(iid)
    }

    /// Serial read: returns false unless the resource is of the effects type and the record provides an input stream; then reads the resource from that stream.
    pub fn serial_read(
        &self,
        resource: &Rc<dyn PersistResourceInterface>,
        record: &Rc<dyn PersistDBSerialRecord>,
    ) -> bool {
        if resource.get_type() != EFFECTS_RESOURCE_TYPE {
            return false;
        }
        let Some(stream) = framework::concrete_slot::role_of::<dyn IStream, _>(record) else {
            return false;
        };
        let r = EffectsResource::concrete(resource).expect("the effects type's resource is a cSC4EffectsResource");
        r.read(&*stream)
    }

    /// Serial write: same as serial read, but with an output stream and the resource's `Write`.
    pub fn serial_write(
        &self,
        resource: &Rc<dyn PersistResourceInterface>,
        record: &Rc<dyn PersistDBSerialRecord>,
    ) -> bool {
        if resource.get_type() != EFFECTS_RESOURCE_TYPE {
            return false;
        }
        let Some(stream) = framework::concrete_slot::role_of::<dyn OStream, _>(record) else {
            return false;
        };
        let r = EffectsResource::concrete(resource).expect("the effects type's resource is a cSC4EffectsResource");
        r.write(&*stream)
    }

    /// Shared body of `read` and `write`: gets the record's serial interface and returns false without it; otherwise calls serial read or serial write.
    fn serial(
        &self,
        resource: &Rc<dyn PersistResourceInterface>,
        record: &Rc<dyn PersistDBRecord>,
        write: bool,
    ) -> bool {
        let Some(serial) = Rc::clone(record).as_serial_record() else {
            return false;
        };
        if write { self.serial_write(resource, &serial) } else { self.serial_read(resource, &serial) }
    }
}

impl PersistResourceFactory for EffectsResourceFactory {
    /// Creates an instance by forwarding to the child's `create_instance`. The output is written only on success.
    fn create_instance(
        &self,
        type_id: u32,
        iid: u32,
        out: &mut Option<DynObj>,
        _a3: u32,
        _outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        match self.create_instance_of(type_id, iid) {
            Some(f) => {
                *out = Some(f);
                true
            }
            None => false,
        }
    }
    /// Creates a resource of the record's type, sets its key from the record and reads it from the record. If reading succeeds, queries the resource for the requested interface.
    /// Unlike the original game, no lock is held; the resource manager runs on the game thread.
    fn create_instance_from_record(
        &self,
        record: &Rc<dyn PersistDBRecord>,
        iid: u32,
        out: &mut Option<DynObj>,
        flags: u32,
        outer: Option<&Rc<dyn Object>>,
    ) -> bool {
        let mut obj = None;
        if !PersistResourceFactory::create_instance(
            self,
            record.get_key().type_id,
            IID_IGZ_PERSIST_RESOURCE,
            &mut obj,
            flags,
            outer,
        ) {
            return false;
        }
        let Some(resource) = obj.and_then(|f| f.role::<dyn PersistResourceInterface>()) else {
            return false;
        };
        resource.set_key(&record.get_key());
        if !self.read(&resource, record) {
            return false;
        }
        match resource.by_id(iid) {
            Some(f) => {
                *out = Some(f);
                true
            }
            None => false,
        }
    }
    /// Reads the resource's contents from the record.
    fn read(&self, resource: &Rc<dyn PersistResourceInterface>, record: &Rc<dyn PersistDBRecord>) -> bool {
        self.serial(resource, record, false)
    }
    /// Writes the resource's contents to the record.
    fn write(&self, resource: &Rc<dyn PersistResourceInterface>, record: &Rc<dyn PersistDBRecord>) -> bool {
        self.serial(resource, record, true)
    }
}

// ---------------------------------------------------------------------------------------------
// EffectsResource (sheet R-O0-02) and the stream operators of the effect descriptions.
// ---------------------------------------------------------------------------------------------

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use ::av_lib::load_save_help::{
    MAX_VECTOR_COUNT, read_s3d_vector3, read_vec_f32, read_vec_u32, write_s3d_bounding_box, write_s3d_vector2,
    write_s3d_vector3,
};
use av_iface::types::{BoundingBox, DynamicParticleDescriptionData, Transform, Vector2, Vector3};

use crate::effects_collection::{CameraParams, EffectsCollection, MessageTriggerDescription};
use crate::effects_parser::{DecalDescription, LightDescription, ShakeDescription};
use crate::misc_effect_definitions::{
    DescriptionRec, EventRec, FxEffectDescription, read_description_rec, read_event_rec, read_std_string,
};
use crate::particles_description::{FxParticlesDescription, TimedEffect, TractorPoint, Wiggle, read_tractor_point};
use crate::thread_state::THREAD_STATE;

/// Reads a list of `count` records into `v`: the slots already there are read over, and new ones (from `new`) are
/// added only as they are reached. A count above [`MAX_VECTOR_COUNT`] leaves the list unchanged and returns false.
/// A record that `item` rejects, or that leaves the stream in error, ends the read with false.
pub(crate) fn read_records<T>(
    s: &dyn IStream,
    v: &mut Vec<T>,
    count: u32,
    mut new: impl FnMut() -> T,
    mut item: impl FnMut(&mut T) -> bool,
) -> bool {
    if count > MAX_VECTOR_COUNT {
        return false;
    }
    let count = count as usize;
    v.truncate(count);
    for i in 0..count {
        if i == v.len() {
            v.push(new());
        }
        if !item(&mut v[i]) || s.get_error() {
            return false;
        }
    }
    true
}

// ---- LoadSaveHelp writers ----

/// The bytes of a string up to the first NUL, NUL-terminated: what the stream's string writer
/// receives in every writer below.
fn set_c_str(s: &dyn OStream, text: &[u8]) -> u32 {
    let end = text.iter().position(|&b| b == 0).unwrap_or(text.len());
    let mut z = Vec::with_capacity(end + 1);
    z.extend_from_slice(&text[..end]);
    z.push(0);
    s.set_rz_char_str(std::ffi::CStr::from_bytes_until_nul(&z).expect("ends with NUL"))
}

/// Writes a float vector as a u32 length followed by each f32 element.
pub fn write_vec_f32(s: &dyn OStream, v: &[f32]) {
    let n = v.len().trunc::<u32>();
    s.set_uint32(n);
    let n = n.cast_signed();
    if n <= 0 {
        return;
    }
    for x in &v[..n.wrap::<usize>()] {
        s.set_float32(*x);
    }
}

/// Writes a u32 vector as a u32 length followed by each u32 element.
pub fn write_vec_u32(s: &dyn OStream, v: &[u32]) {
    let n = v.len().trunc::<u32>();
    s.set_uint32(n);
    let n = n.cast_signed();
    if n <= 0 {
        return;
    }
    for x in &v[..n.wrap::<usize>()] {
        s.set_uint32(*x);
    }
}

/// Writes the 3D transform: nine rotation floats row by row, four more floats, then the one-byte flag written as a u32.
pub fn transform_legacy_save(s: &dyn OStream, t: &Transform) -> bool {
    for row in &t.rot.rows {
        s.set_float32(row.x);
        s.set_float32(row.y);
        s.set_float32(row.z);
    }
    for x in &t.trans_scale {
        s.set_float32(*x);
    }
    s.set_uint32(u32::from(t.generation))
}

/// Reads a 2D vector as two floats, x then y. This is a private copy here; no shared version exists yet.
fn read_s3d_vector2(s: &dyn IStream, v: &mut Vector2) -> bool {
    s.get_float32(&mut v.x);
    s.get_float32(&mut v.y)
}

/// Reads a bounding box as six floats, min then max. It is the counterpart of [`write_s3d_bounding_box`]; no shared reader exists yet.
fn read_s3d_bounding_box(s: &dyn IStream, b: &mut BoundingBox) -> bool {
    s.get_float32(&mut b.min.x);
    s.get_float32(&mut b.min.y);
    s.get_float32(&mut b.min.z);
    s.get_float32(&mut b.max.x);
    s.get_float32(&mut b.max.y);
    s.get_float32(&mut b.max.z)
}

/// The original reads into `&this->fNN`; flat float fields go through a copy of the current
/// contents, so a failed read leaves them as they were.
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

fn wr_v2(s: &dyn OStream, x: f32, y: f32) {
    write_s3d_vector2(s, &Vector2 { x, y });
}

fn wr_v3(s: &dyn OStream, x: f32, y: f32, z: f32) {
    write_s3d_vector3(s, &Vector3 { x, y, z });
}

fn wr_bbox(s: &dyn OStream, f: [f32; 6]) {
    write_s3d_bounding_box(
        s,
        &BoundingBox { min: Vector3 { x: f[0], y: f[1], z: f[2] }, max: Vector3 { x: f[3], y: f[4], z: f[5] } },
    );
}

/// A float field kept as its bit pattern (`u32`/`i32` in the record) read by `GetFloat32`.
fn rd_bits(s: &dyn IStream, bits: &mut u32) {
    let mut f = f32::from_bits(*bits);
    s.get_float32(&mut f);
    *bits = f.to_bits();
}

fn rd_ibits(s: &dyn IStream, bits: &mut i32) {
    let mut u = (*bits).cast_unsigned();
    rd_bits(s, &mut u);
    *bits = u.cast_signed();
}

// ---- FxShakeDescription ----

/// Reads a shake description: two floats, two float vectors, one float, then a flag byte. If the byte read fails it is 0 rather than uninitialised. Returns false, ending the read, when a vector cannot be read.
pub fn read_shake_description(s: &dyn IStream, d: &mut ShakeDescription) -> bool {
    s.get_float32(&mut d.float_0);
    s.get_float32(&mut d.float_4);
    if !(read_vec_f32(s, &mut d.floats_8) && read_vec_f32(s, &mut d.floats_20)) {
        return false;
    }
    s.get_float32(&mut d.float_38);
    let mut l33 = 0u8;
    s.get_uint8(&mut l33);
    d.base_table = i32::from(l33);
    true
}

/// Writes a shake description: two floats, two float vectors, one float, then the flag byte truncated to a u8.
pub fn write_shake_description(s: &dyn OStream, d: &ShakeDescription) -> bool {
    s.set_float32(d.float_0);
    s.set_float32(d.float_4);
    write_vec_f32(s, &d.floats_8);
    write_vec_f32(s, &d.floats_20);
    s.set_float32(d.float_38);
    s.set_uint8(d.base_table.trunc::<u8>())
}

// ---- FxDecalDescription ----

/// Reads a decal description: a u32 and another u32, two bytes, a float, three float vectors, a count and that many 3D vectors, a float vector, four floats and a 2D vector.
/// If the second byte reads as zero, it becomes 2 and the first field gains bit 0x40. Locals default to 0 when a read fails.
/// Returns false, ending the read, when a float vector or the 3D-vector list cannot be read.
pub fn read_decal_description(s: &dyn IStream, d: &mut DecalDescription) -> bool {
    let mut l = 0u32;
    s.get_uint32(&mut l);
    d.qword_0 = u64::from(l);
    s.get_uint32(&mut d.dword_8);
    s.get_uint8(&mut d.byte_fc);
    s.get_uint8(&mut d.byte_fd);
    s.get_float32(&mut d.float_10);
    if !(read_vec_f32(s, &mut d.floats_18) && read_vec_f32(s, &mut d.floats_30) && read_vec_f32(s, &mut d.floats_48)) {
        return false;
    }
    let mut n = 0u32;
    s.get_uint32(&mut n);
    let vectors = read_records(s, &mut d.vectors_60, n, Vector3::default, |v| {
        read_s3d_vector3(s, v);
        true
    });
    if !(vectors && read_vec_f32(s, &mut d.floats_78)) {
        return false;
    }
    for f in &mut d.rotation {
        s.get_float32(f);
    }
    rd_bits(s, &mut d.dword_a0);
    rd_bits(s, &mut d.dword_a4);
    if d.byte_fd == 0 {
        d.byte_fd = 2;
        d.qword_0 |= 0x40;
    }
    true
}

/// Writes a decal description, mirroring the reader: the same fields in the same order, with the 3D-vector count written as an int and the 2D vector last.
pub fn write_decal_description(s: &dyn OStream, d: &DecalDescription) {
    s.set_uint32(d.qword_0.trunc::<u32>());
    s.set_uint32(d.dword_8);
    s.set_uint8(d.byte_fc);
    s.set_uint8(d.byte_fd);
    s.set_float32(d.float_10);
    write_vec_f32(s, &d.floats_18);
    write_vec_f32(s, &d.floats_30);
    write_vec_f32(s, &d.floats_48);
    let n = d.vectors_60.len().trunc::<i32>();
    s.set_uint32(n.cast_unsigned());
    for v in &d.vectors_60[..n.max(0).wrap::<usize>()] {
        write_s3d_vector3(s, v);
    }
    write_vec_f32(s, &d.floats_78);
    for f in &d.rotation {
        s.set_float32(*f);
    }
    wr_v2(s, f32::from_bits(d.dword_a0), f32::from_bits(d.dword_a4));
}

// ---- FxParticlesDescription ----

/// Reads a timed effect: a string through the shared string reader, where a failed read leaves the previous text in place, then a float. Returns the float read's success.
pub fn read_timed_effect(s: &dyn IStream, e: &mut TimedEffect) -> bool {
    let mut name = String::new();
    crate::misc_effect_definitions::read_std_string(s, &mut name);
    e.name = name.into_bytes();
    s.get_float32(&mut e.time)
}

/// The fields the particles writer reads directly from a timed effect: its string and its float.
fn timed_effect_fields(e: &TimedEffect) -> (&[u8], f32) {
    (&e.name, e.time)
}

/// Writes a tractor point: two 3D vectors, then two floats.
pub fn write_tractor_point(s: &dyn OStream, p: &TractorPoint) -> bool {
    write_s3d_vector3(s, &p.position);
    write_s3d_vector3(s, &p.tangent);
    s.set_float32(p.unknown_f32_18);
    s.set_float32(p.scale)
}

/// Reads a particles description: the version-1 fields, then an extra u32 field, then the timed-effect list.
/// Several u32 fields and four counts go through one local and are stored zero-extended; each count sizes its list as the records are read. If the first u32 read fails the local is 0 rather than uninitialised.
/// The name string goes through the shared string reader. Returns false, ending the read, when a vector or list cannot be read.
pub fn read_particles_description(s: &dyn IStream, p: &mut FxParticlesDescription) -> bool {
    let d = &mut p.base;
    let mut l52 = 0u32;
    s.get_uint32(&mut l52);
    d.qword_0 = u64::from(l52);
    s.get_uint32(&mut l52);
    d.qword_8 = u64::from(l52);
    s.get_uint32(&mut l52);
    d.qword_10 = u64::from(l52);
    rd_v2(s, &mut d.float_18, &mut d.float_1c);
    s.get_float32(&mut d.float_20);
    s.get_uint32(&mut d.dword_24);
    s.get_float32(&mut d.float_28);
    rd_v2(s, &mut d.float_2c, &mut d.float_30);
    rd_v2(s, &mut d.float_34, &mut d.float_38);
    rd_bbox(s, [&mut d.float_3c, &mut d.float_40, &mut d.float_44, &mut d.float_48, &mut d.float_4c, &mut d.float_50]);
    rd_v2(s, &mut d.float_54, &mut d.float_58);
    rd_bbox(s, [&mut d.float_5c, &mut d.float_60, &mut d.float_64, &mut d.float_68, &mut d.float_6c, &mut d.float_70]);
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
    let mut text = String::new();
    read_std_string(s, &mut text);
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
    let points = read_records(s, &mut d.tractor_points, l52, TractorPoint::default, |t| {
        read_tractor_point(s, t);
        true
    });
    if !points {
        return false;
    }
    s.get_float32(&mut d.float_258);
    s.get_uint32(&mut l52);
    let timed = read_records(s, &mut d.timed_effects, l52, TimedEffect::default, |e| {
        read_timed_effect(s, e);
        true
    });
    if !timed {
        return false;
    }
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
    s.get_float32(&mut d.float_2b8);
    true
}

/// Writes a particles description, mirroring the reader in the same field order. Counts are the vector sizes as int. Wiggles are written inline as a float and two 3D vectors. Tractor points and timed effects use their own writers. The string is written as its C string, and the description ends with a float.
pub fn write_particles_description(s: &dyn OStream, p: &FxParticlesDescription) -> bool {
    let d = &p.base;
    s.set_uint32(d.qword_0.trunc::<u32>());
    s.set_uint32(d.qword_8.trunc::<u32>());
    s.set_uint32(d.qword_10.trunc::<u32>());
    wr_v2(s, d.float_18, d.float_1c);
    s.set_float32(d.float_20);
    s.set_uint32(d.dword_24);
    s.set_float32(d.float_28);
    wr_v2(s, d.float_2c, d.float_30);
    wr_v2(s, d.float_34, d.float_38);
    wr_bbox(s, [d.float_3c, d.float_40, d.float_44, d.float_48, d.float_4c, d.float_50]);
    wr_v2(s, d.float_54, d.float_58);
    wr_bbox(s, [d.float_5c, d.float_60, d.float_64, d.float_68, d.float_6c, d.float_70]);
    s.set_float32(d.float_74);
    s.set_float32(d.float_78);
    s.set_float32(d.float_7c);
    s.set_float32(d.float_80);
    s.set_float32(d.float_84);
    wr_v3(s, d.float_88, d.float_8c, d.float_90);
    write_vec_f32(s, &d.floats_98);
    let n = d.vectors_b0.len().trunc::<i32>();
    s.set_uint32(n.cast_unsigned());
    for v in &d.vectors_b0[..n.max(0).wrap::<usize>()] {
        write_s3d_vector3(s, v);
    }
    write_vec_f32(s, &d.floats_c8);
    write_vec_f32(s, &d.floats_e0);
    write_vec_f32(s, &d.floats_f8);
    write_vec_f32(s, &d.floats_110);
    s.set_uint32(d.dword_128);
    s.set_uint8(d.byte_12c);
    s.set_uint8(d.byte_12d);
    s.set_float32(d.float_130);
    s.set_float32(d.float_134);
    wr_v3(s, d.float_138, d.float_13c, d.float_140);
    s.set_float32(d.float_144);
    s.set_float32(d.float_148);
    wr_v3(s, d.float_14c, d.float_150, d.float_154);
    s.set_float32(d.float_158);
    s.set_float32(d.float_15c);
    let n = d.wiggles.len().trunc::<i32>();
    s.set_uint32(n.cast_unsigned());
    for w in &d.wiggles[..n.max(0).wrap::<usize>()] {
        s.set_float32(w.value_0);
        write_s3d_vector3(s, &w.vector_4);
        write_s3d_vector3(s, &w.vector_10);
    }
    s.set_float32(d.float_178);
    wr_v2(s, d.float_17c, d.float_180);
    wr_v3(s, d.float_184, d.float_188, d.float_18c);
    write_vec_f32(s, &d.floats_190);
    for f in &d.floats_1a8 {
        s.set_float32(*f);
    }
    s.set_float32(d.float_1bc);
    s.set_float32(d.float_1c0);
    s.set_float32(d.float_1c4);
    wr_v2(s, d.float_1c8, d.float_1cc);
    set_c_str(s, &d.string_1d0);
    s.set_uint16(d.word_1e8);
    s.set_uint16(d.word_1ea);
    s.set_float32(d.float_1ec);
    wr_v2(s, d.float_1f0, d.float_1f4);
    wr_v2(s, d.float_1f8, d.float_1fc);
    s.set_float32(d.float_200);
    s.set_float32(d.float_204);
    wr_v3(s, d.float_208, d.float_20c, d.float_210);
    s.set_float32(d.float_214);
    s.set_float32(d.float_218);
    s.set_float32(d.float_21c);
    write_vec_f32(s, &d.floats_220);
    s.set_float32(d.float_238);
    s.set_uint32(d.dword_23c);
    let n = d.tractor_points.len().trunc::<i32>();
    s.set_uint32(n.cast_unsigned());
    for t in &d.tractor_points[..n.max(0).wrap::<usize>()] {
        write_tractor_point(s, t);
    }
    s.set_float32(d.float_258);
    let n = d.timed_effects.len().trunc::<i32>();
    s.set_uint32(n.cast_unsigned());
    for e in &d.timed_effects[..n.max(0).wrap::<usize>()] {
        let (text, f18) = timed_effect_fields(e);
        set_c_str(s, text);
        s.set_float32(f18);
    }
    s.set_float32(d.float_278);
    s.set_float32(d.float_27c);
    write_vec_u32(s, &d.dwords_280);
    s.set_float32(d.float_298);
    s.set_float32(d.float_29c);
    write_vec_f32(s, &d.floats_2a0);
    s.set_float32(d.float_2b8)
}

// ---- CameraParameters ----

/// Reads camera params: a u16 version that is discarded, a float vector, then four floats. Returns false, ending the read, when the vector cannot be read.
pub fn read_camera_params(s: &dyn IStream, c: &mut CameraParams) -> bool {
    let mut l26 = 0u16;
    s.get_uint16(&mut l26);
    if !read_vec_f32(s, &mut c.zoom_heights) {
        return false;
    }
    for w in &mut c.raw_words {
        rd_bits(s, w);
    }
    true
}

/// Writes camera params: a zero u16 version, a float vector, three floats, then a final float.
pub fn write_camera_params(s: &dyn OStream, c: &CameraParams) -> bool {
    s.set_uint16(0);
    write_vec_f32(s, &c.zoom_heights);
    s.set_float32(f32::from_bits(c.raw_words[0]));
    s.set_float32(f32::from_bits(c.raw_words[1]));
    s.set_float32(f32::from_bits(c.raw_words[2]));
    s.set_float32(f32::from_bits(c.raw_words[3]))
}

// ---- FxEffectDescription ----

/// Writes a description record in order: name, a byte, a u32, the transform, two bytes, two u16 values, four floats, two more u16 values, then a signed 32-bit value.
pub fn write_description_rec(s: &dyn OStream, r: &DescriptionRec) -> bool {
    set_c_str(s, r.name.as_bytes());
    s.set_uint8(r.byte_18);
    s.set_uint32(r.dword_20);
    transform_legacy_save(s, &r.transform);
    s.set_uint8(r.byte_60);
    s.set_uint8(r.byte_61);
    s.set_uint16(r.word_62);
    s.set_uint16(r.word_64);
    for f in &r.floats_68 {
        s.set_float32(*f);
    }
    s.set_uint16(r.last_tick);
    s.set_uint16(r.word_7a);
    s.set_sint32(r.int_7c)
}

/// Writes an event record: a u32, the name as a char string, a float, then a u32.
pub fn write_event_rec(s: &dyn OStream, r: &EventRec) -> bool {
    s.set_uint32(r.id);
    set_c_str(s, r.name.as_bytes());
    s.set_float32(r.float_20);
    s.set_uint32(r.sfx_id)
}

/// Reads an effect description: two u32 fields, then a count and list of description records, a count and list of event records, the name through the shared string reader, then three u32 fields.
/// Unlike the version-1 path, it does not clear the trailing field. Locals default to 0 when a read fails.
/// Returns false, ending the read, when a list cannot be read.
pub fn read_effect_description(s: &dyn IStream, e: &mut FxEffectDescription) -> bool {
    let mut l60 = 0u32;
    s.get_uint32(&mut l60);
    e.id = u64::from(l60);
    s.get_uint32(&mut e.value);
    let mut n = 0u32;
    s.get_uint32(&mut n);
    let descriptions = read_records(s, &mut e.descriptions, n, DescriptionRec::default, |r| {
        read_description_rec(s, r);
        true
    });
    if !descriptions {
        return false;
    }
    let mut n = 0u32;
    s.get_uint32(&mut n);
    let events = read_records(s, &mut e.events, n, EventRec::default, |r| {
        read_event_rec(s, r);
        true
    });
    if !events {
        return false;
    }
    read_std_string(s, &mut e.name);
    let mut f40 = e.int_40.cast_unsigned();
    s.get_uint32(&mut f40);
    e.int_40 = f40.cast_signed();
    s.get_uint32(&mut e.unused_44[0]);
    s.get_uint32(&mut e.unused_44[1]);
    true
}

/// Writes an effect description mirroring the reader: two u32 fields, the description records, the event records, the name as a char string, two u32 fields, then one final u32.
pub fn write_effect_description(s: &dyn OStream, e: &FxEffectDescription) -> bool {
    s.set_uint32(e.id.trunc::<u32>());
    s.set_uint32(e.value);
    let n = e.descriptions.len().trunc::<i32>();
    s.set_uint32(n.cast_unsigned());
    for r in &e.descriptions[..n.max(0).wrap::<usize>()] {
        write_description_rec(s, r);
    }
    let n = e.events.len().trunc::<i32>();
    s.set_uint32(n.cast_unsigned());
    for r in &e.events[..n.max(0).wrap::<usize>()] {
        write_event_rec(s, r);
    }
    set_c_str(s, e.name.as_bytes());
    s.set_uint32(e.int_40.cast_unsigned());
    s.set_uint32(e.unused_44[0]);
    s.set_uint32(e.unused_44[1])
}

// ---- FxLightDescription ----

/// Reads a light description: a count and list of 3D vectors, a float vector, then a float. A failed count read leaves the count at 0. Returns false, ending the read, when the list or the float vector cannot be read.
pub fn read_light_description(s: &dyn IStream, d: &mut LightDescription) -> bool {
    let mut n = 0u32;
    s.get_uint32(&mut n);
    let vectors = read_records(s, &mut d.vectors, n, Vector3::default, |v| {
        read_s3d_vector3(s, v);
        true
    });
    if !(vectors && read_vec_f32(s, &mut d.floats)) {
        return false;
    }
    s.get_float32(&mut d.float_30);
    true
}

/// Writes a light description: the vector count as a u32 and each vector, then the float vector, then a final float.
pub fn write_light_description(s: &dyn OStream, d: &LightDescription) -> bool {
    let n = d.vectors.len().trunc::<i32>();
    s.set_uint32(n.cast_unsigned());
    for v in &d.vectors[..n.max(0).wrap::<usize>()] {
        write_s3d_vector3(s, v);
    }
    write_vec_f32(s, &d.floats);
    s.set_float32(d.float_30)
}

// ---- FxMessageTriggerDescription ----

/// Reads a message trigger description: a u32, then a string through the shared string reader.
pub fn read_message_trigger_description(s: &dyn IStream, d: &mut MessageTriggerDescription) {
    s.get_uint32(&mut d.trigger_id);
    read_std_string(s, &mut d.name);
}

/// Writes a message trigger description: a u32, then the string as a char string. Returns the write's result.
pub fn write_message_trigger_description(s: &dyn OStream, d: &MessageTriggerDescription) -> u32 {
    s.set_uint32(d.trigger_id);
    set_c_str(s, d.name.as_bytes())
}

// ---- DynamicParticleDescription ----

/// Reads the description fields in order: a u32 stored zero-extended into the first field, the name string, a u32, a vector of u32, then six f32 values kept as raw bits.
/// A local left uninitialized when a read fails starts at 0 here. Returns false, ending the read, when the u32 vector cannot be read.
pub fn read_dynamic_particle_description(s: &dyn IStream, d: &mut DynamicParticleDescriptionData) -> bool {
    let mut l36 = 0u32;
    s.get_uint32(&mut l36);
    d.mesh_id = u64::from(l36);
    read_std_string(s, &mut d.string_18);
    let mut f48 = d.field_48.cast_unsigned();
    s.get_uint32(&mut f48);
    d.field_48 = f48.cast_signed();
    if !read_vec_u32(s, &mut d.vector_50) {
        return false;
    }
    rd_ibits(s, &mut d.scale);
    rd_ibits(s, &mut d.field_34);
    rd_ibits(s, &mut d.field_38);
    rd_ibits(s, &mut d.field_3c);
    rd_ibits(s, &mut d.field_40);
    rd_ibits(s, &mut d.field_44);
    true
}

/// Writes the description fields in the same order: the low 32 bits of the first field as a u32, the name as a zero-terminated string, a u32, a vector of u32, then six f32 values.
pub fn write_dynamic_particle_description(s: &dyn OStream, d: &DynamicParticleDescriptionData) -> bool {
    s.set_uint32(d.mesh_id.trunc::<u32>());
    set_c_str(s, d.string_18.as_bytes());
    s.set_uint32(d.field_48.cast_unsigned());
    write_vec_u32(s, &d.vector_50);
    for w in [d.scale, d.field_34, d.field_38, d.field_3c, d.field_40] {
        s.set_float32(f32::from_bits(w.cast_unsigned()));
    }
    s.set_float32(f32::from_bits(d.field_44.cast_unsigned()))
}

// ---- EffectsResource ----

/// Owns the effects resource: the effects-collection state and the persist-resource state live in one object, with a name and a list of strings.
/// The collection and persist-resource interfaces are one Rust object, so querying either returns the same Rc. Dropping the last reference frees memory through the Rc. The reference count is only reported, with no deleting-destructor step.
pub struct EffectsResource {
    /// Self handle: `GetRefCount` (an `&self` interface method) answers the `Rc`'s strong count.
    me: Weak<EffectsResource>,
    /// Holds an `EffectsCollection`.
    pub collection: EffectsCollection,
    /// Holds a `PersistResourceKey`.
    key: Cell<PersistResourceKey>,
    /// Holds a string, set and read through the name methods.
    name: RefCell<String>,
    /// Holds a list of strings. Only the destructor touches it in this sheet.
    pub string_list: RefCell<Vec<String>>,
}

impl EffectsResource {
    /// Creates an empty resource: collection state initialized, reference count and key zeroed, name empty and string list empty.
    pub fn new() -> Rc<Self> {
        let r = Rc::new_cyclic(|me| EffectsResource {
            me: me.clone(),
            collection: EffectsCollection::new(),
            key: Cell::new(PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 }),
            name: RefCell::new(String::new()),
            string_list: RefCell::new(Vec::new()),
        });
        THREAD_STATE.with(|tls| tls.resources.publish(&r));
        r
    }

    /// Reads the resource from the stream. The version must be 3 or 4, otherwise returns false.
    /// Each section has its own u16 sub-version and a u32 count, and its list takes that many records as they are read: particles (a new description per slot, read with the version-1 reader when the sub-version is 1), decals, shakes and lights.
    /// Then six component tables (brush, attractor, scrubber, sequence, sound, camera): a count, then a new description per slot, each read; a description that refuses its record ends the read, except a scrubber, whose reader always answers false. Version 4 adds dynamic particles.
    /// Then effects (version-1 reader when the sub-version is 1) and the effect name index: string and u32 pairs inserted as multi-entries until the pair ('end', -1), which is not inserted.
    /// A u8 camera flag, with camera params read when set. Then bindings: a count, then a string, f0 and f4 per entry. Then a sub-version and the message triggers. Returns true.
    /// A count above [`MAX_VECTOR_COUNT`], a record that cannot be read, or an effect name index cut before its closing pair ends the read with false, as does a stream left in error. Shared locals start at 0, so a failed read yields 0.
    pub fn read(&self, s: &dyn IStream) -> bool {
        use crate::misc_effect_definitions::EffectDescriptionRead;
        use crate::particles_description::ParticlesDescriptionRead;
        let mut version = 0u16;
        let mut sub = 0u16;
        s.get_uint16(&mut version);
        if version.wrapping_sub(3) > 1 {
            return false;
        }
        let mut n = 0u32;
        let mut st = self.collection.s.borrow_mut();
        let st = &mut *st;
        s.get_uint16(&mut sub);
        s.get_uint32(&mut n);
        let particles = read_records(
            s,
            &mut st.particles,
            n,
            || Rc::new(FxParticlesDescription::new()),
            |p| {
                let mut d = FxParticlesDescription::new();
                let ok = if sub == 1 { d.read_version1(s) } else { read_particles_description(s, &mut d) };
                if ok {
                    *p = Rc::new(d);
                }
                ok
            },
        );
        if !particles {
            return false;
        }
        s.get_uint16(&mut sub);
        s.get_uint32(&mut n);
        if !read_records(s, &mut st.decals, n, DecalDescription::default, |d| read_decal_description(s, d)) {
            return false;
        }
        s.get_uint16(&mut sub);
        s.get_uint32(&mut n);
        if !read_records(s, &mut st.shakes, n, ShakeDescription::default, |d| read_shake_description(s, d)) {
            return false;
        }
        s.get_uint16(&mut sub);
        s.get_uint32(&mut n);
        if !read_records(s, &mut st.lights, n, LightDescription::default, |d| read_light_description(s, d)) {
            return false;
        }
        // The component tables [0..6] (the first six component records): types 3..8.
        type NewDesc = fn() -> Rc<dyn ComponentDescription>;
        let makers: [NewDesc; 6] = [
            || crate::brush_effect::BrushDescription::new(),
            || crate::attractor_effect::AttractorDescription::new(),
            || crate::scrubber_effect::ScrubberDescription::new(),
            || crate::sequence_effect::SequenceDescription::new(),
            || crate::sound_effect::SoundDescription::new(),
            || crate::camera_effect::CameraDescription::new(),
        ];
        for (k, make) in makers.iter().enumerate() {
            let mut c = 0u32;
            s.get_uint32(&mut c);
            let tables = read_records(
                s,
                &mut st.components[k].descs,
                c,
                || None,
                |slot| {
                    let d = make();
                    d.add_ref();
                    if let Some(old) = slot.replace(d.clone()) {
                        old.release();
                    }
                    // The scrubber's reader (type 5) answers false even for a whole record; a cut one still
                    // fails here through the stream's error.
                    d.read(s) || d.type_() == 5
                },
            );
            if !tables {
                return false;
            }
        }
        if version == 4 {
            s.get_uint16(&mut sub);
            s.get_uint32(&mut n);
            let new = || Rc::new(RefCell::new(DynamicParticleDescriptionData::default()));
            let dynamics = read_records(s, &mut st.dynamics, n, new, |d| {
                *d = new();
                read_dynamic_particle_description(s, &mut d.borrow_mut())
            });
            if !dynamics {
                return false;
            }
        }
        s.get_uint16(&mut sub);
        s.get_uint32(&mut n);
        let effects = read_records(s, &mut st.effects, n, FxEffectDescription::default, |e| {
            if sub == 1 { e.read_version1(s) } else { read_effect_description(s, e) }
        });
        if !effects {
            return false;
        }
        loop {
            let mut name = String::new();
            read_std_string(s, &mut name);
            let mut v = 0u32;
            if !s.get_uint32(&mut v) {
                return false;
            }
            if name == "end" && v.cast_signed() == -1 {
                break;
            }
            st.effect_index.insert(name, v.cast_signed());
        }
        s.get_uint8(&mut st.camera_set);
        if st.camera_set != 0 && !read_camera_params(s, &mut st.camera) {
            return false;
        }
        s.get_uint32(&mut n);
        let new = || (String::new(), crate::effects_collection::EffectKey::default());
        let bindings = read_records(s, &mut st.bindings, n, new, |(name, key)| {
            read_std_string(s, name);
            s.get_uint32(&mut key.low);
            s.get_uint32(&mut key.high);
            true
        });
        if !bindings {
            return false;
        }
        s.get_uint16(&mut sub);
        s.get_uint32(&mut n);
        let triggers = read_records(s, &mut st.triggers, n, MessageTriggerDescription::default, |t| {
            read_message_trigger_description(s, t);
            true
        });
        triggers && !s.get_error()
    }

    /// Writes the resource at version 4, the inverse of read. Each section gets a u16 sub-version (particles 2, decals 1, shakes 0, lights 0) and a u32 count, followed by its records.
    /// The six component tables are written as a count, then each description. Then dynamic particles (sub-version 1), effects (sub-version 2), and the effect name index in hash-table node order (key string, then index u32), closed by ('end', -1).
    /// Then a u8 camera flag, with camera params when set. Bindings: a count, then name, f0 and f4. Then sub-version 0 and the message triggers. Returns true.
    /// Stream results are ignored.
    pub fn write(&self, s: &dyn OStream) -> bool {
        let st = self.collection.s.borrow();
        s.set_uint16(4);
        s.set_uint16(2);
        s.set_uint32(st.particles.len().trunc::<u32>());
        for p in &st.particles {
            write_particles_description(s, p);
        }
        s.set_uint16(1);
        s.set_uint32(st.decals.len().trunc::<u32>());
        for d in &st.decals {
            write_decal_description(s, d);
        }
        s.set_uint16(0);
        s.set_uint32(st.shakes.len().trunc::<u32>());
        for d in &st.shakes {
            write_shake_description(s, d);
        }
        s.set_uint16(0);
        s.set_uint32(st.lights.len().trunc::<u32>());
        for d in &st.lights {
            write_light_description(s, d);
        }
        // The component tables [0..6] (the first six component records of the table).
        for rec in st.components.iter().take(6) {
            s.set_uint32(rec.descs.len().trunc::<u32>());
            for d in &rec.descs {
                // The original calls through the stored pointer without a null check.
                d.as_ref().expect("component description slot is set").write(s);
            }
        }
        s.set_uint16(1);
        s.set_uint32(st.dynamics.len().trunc::<u32>());
        for d in &st.dynamics {
            write_dynamic_particle_description(s, &d.borrow());
        }
        s.set_uint16(2);
        s.set_uint32(st.effects.len().trunc::<u32>());
        for e in &st.effects {
            write_effect_description(s, e);
        }
        for (k, &v) in &st.effect_index {
            set_c_str(s, k.as_bytes());
            s.set_uint32(v.cast_unsigned());
        }
        set_c_str(s, b"end");
        s.set_uint32(u32::MAX);
        s.set_uint8(st.camera_set);
        if st.camera_set != 0 {
            write_camera_params(s, &st.camera);
        }
        s.set_uint32(st.bindings.len().trunc::<u32>());
        for (name, key) in &st.bindings {
            set_c_str(s, name.as_bytes());
            s.set_uint32(key.low);
            s.set_uint32(key.high);
        }
        s.set_uint16(0);
        s.set_uint32(st.triggers.len().trunc::<u32>());
        for t in &st.triggers {
            write_message_trigger_description(s, t);
        }
        true
    }

    /// Returns the class ID of this resource type: 0x2a5118ad.
    pub fn get_gzclsid(&self) -> u32 {
        CLSID_EFFECTS_RESOURCE
    }
}

impl Drop for EffectsResource {
    /// Nothing to do here: the fields free their own memory when dropped, and none has an observable destructor.
    fn drop(&mut self) {}
}

impl Object for EffectsResource {
    // Interface lookup: the collection IID (0xc97cf5ce) returns the collection part of this object, and the resource IID (0xca51189b) returns this object.
    // Any other IID is delegated to the persist-resource part, which answers the IUnknown IID and the persist-resource IID (0x456b8f1d).
    // AddRef and Release use the persist-resource count. Releasing the last reference only deletes. The IUnknown defaults apply, so GetRefCount reports the Rc's count.
    framework::interfaces! { EffectsResource {
        dyn EffectsCollectionInterface,
        dyn EffectsResourceInterface,
        dyn Object,
        dyn PersistResourceInterface,
    } }
}

impl EffectsResourceInterface for EffectsResource {
    /// Replaces the name with a copy of the given string.
    fn set_name(&self, new_name: &str) {
        let mut n = self.name.borrow_mut();
        n.clear();
        n.push_str(new_name);
    }

    /// Returns the stored name.
    fn name(&self) -> String {
        self.name.borrow().clone()
    }

    /// Adds this resource to the target collection. The target is assumed to be an effects collection, which here means an effects resource. A missing or foreign target panics.
    fn add_to_collection(&self, target: Option<&Rc<dyn EffectsCollectionInterface>>) {
        let target = target.expect("cSC4EffectsResource::AddToCollection: null collection");
        crate::effects_collection::with_collection(target, |c| self.add_to_collection_of(c))
            .expect("cSC4EffectsResource::AddToCollection: the target is not a cSC4EffectsCollection");
    }
}

impl EffectsResource {
    /// Adds this resource's collection part to the given collection. The effects manager's 'load' cheat passes its own collection.
    pub fn add_to_collection_of(&self, target: &EffectsCollection) {
        self.collection.add_to_collection(target);
    }
}

/// The nested persist-resource part: its own methods on the `key` field and the count.
impl PersistResourceInterface for EffectsResource {
    fn get_key(&self) -> PersistResourceKey {
        self.key.get()
    }
    fn set_key(&self, new_key: &PersistResourceKey) -> bool {
        self.key.set(*new_key);
        true
    }
    fn get_type(&self) -> u32 {
        self.key.get().type_id
    }
    fn get_group(&self) -> u32 {
        self.key.get().group_id
    }
    fn get_instance(&self) -> u32 {
        self.key.get().instance_id
    }
    fn set_type(&self, type_id: u32) -> bool {
        let mut k = self.key.get();
        k.type_id = type_id;
        self.key.set(k);
        true
    }
    fn set_group(&self, group_id: u32) -> bool {
        let mut k = self.key.get();
        k.group_id = group_id;
        self.key.set(k);
        true
    }
    fn set_instance(&self, instance_id: u32) -> bool {
        let mut k = self.key.get();
        k.instance_id = instance_id;
        self.key.set(k);
        true
    }
    /// Returns the persist-resource reference count. The count is the Rc's own count, and cloning the Rc is what adds a reference (see the notes on type-safe seams in the architecture docs).
    fn get_ref_count(&self) -> u32 {
        self.me.strong_count().trunc::<u32>()
    }
}

/// Collection interface methods for this resource's collection part. The descriptions are the interface records defined elsewhere.
impl EffectsCollectionInterface for EffectsResource {
    framework::delegate! { to self.collection;
        fn begin_collection(&self);
        fn end_collection(&self);
        fn add_effect_description(&self, name: &str, effect_description: &FxEffectDescription);
        fn get_effect_description(&self, name: &str, out_effect_description: Option<&mut FxEffectDescription>) -> bool;
        fn add_particle_description(&self, name: &str, particles_description: &FxParticlesDescription);
        fn get_particle_description(&self, name: &str, out_particles_description: Option<&mut FxParticlesDescription>) -> bool;
        fn add_dynamic_particle_description(&self, name: &str, dynamic_particle_description: &DynamicParticleDescription);
        fn get_dynamic_particle_description(&self, name: &str, out_dynamic_particle_description: Option<&mut DynamicParticleDescription>) -> bool;
        fn add_decal_description(&self, name: &str, decal_description: &FxDecalDescription);
        fn get_decal_description(&self, name: &str, out_decal_description: Option<&mut FxDecalDescription>) -> bool;
        fn add_shake_description(&self, name: &str, shake_description: &FxShakeDescription);
        fn get_shake_description(&self, name: &str, out_shake_description: Option<&mut FxShakeDescription>) -> bool;
        fn add_light_description(&self, name: &str, light_description: &FxLightDescription);
        fn get_light_description(&self, name: &str, out_light_description: Option<&mut FxLightDescription>) -> bool;
        fn add_component_description(&self, name: Option<&str>, component_description: Option<&Rc<dyn ComponentDescription>>) -> i32;
    }
    fn get_component_description(
        &self,
        name: &str,
        priority: u32,
        out_component_description: Option<&mut Option<Rc<dyn ComponentDescription>>>,
    ) -> bool {
        self.collection.get_component_description(name, priority, out_component_description)
    }
    framework::delegate! { to self.collection;
        fn set_camera_params(&self, camera_params: &CameraParams);
        fn add_effect_binding(&self, name: &str, group: u32, instance: u32);
        fn add_message_trigger(&self, message_trigger_description: &FxMessageTriggerDescription);
    }
    fn update_effect_priority(&self, name: &str, priority: u32, new_name: &str) -> bool {
        self.collection.update_effect_priority(name, priority, Some(new_name))
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_broken_records;
