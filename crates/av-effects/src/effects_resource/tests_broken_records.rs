//! Broken effects records: a vector that cannot be read, or a record cut short, fails the load.
use super::*;
use crate::misc_effect_definitions::EffectDescriptionRead;
use crate::particles_description::ParticlesDescriptionRead;
use crate::sequence_effect::SequenceDescription;

use ::av_lib::load_save_help::MAX_VECTOR_COUNT;
use framework::string::EngineString;

/// A little-endian record stream. With `endless` it serves zeros forever; otherwise reading past the bytes fails and
/// puts the stream in error. The `bad_count`-th unsigned 32-bit read (from 0) yields `bad_value`, a count no vector
/// may have.
#[derive(Default)]
struct Rec {
    bytes: RefCell<Vec<u8>>,
    pos: Cell<usize>,
    error: Cell<bool>,
    endless: bool,
    u32_reads: Cell<u32>,
    bad_count: Option<u32>,
    bad_value: u32,
}

impl Rec {
    fn zeros(bad_count: Option<u32>) -> Rec {
        Rec { endless: true, bad_count, bad_value: u32::MAX, ..Rec::default() }
    }
    fn take<const N: usize>(&self) -> Option<[u8; N]> {
        if self.endless {
            return Some([0; N]);
        }
        let p = self.pos.get();
        let bytes = self.bytes.borrow();
        let Some(b) = bytes.get(p..p + N).filter(|_| !self.error.get()) else {
            self.error.set(true);
            return None;
        };
        self.pos.set(p + N);
        b.try_into().ok()
    }
    fn put(&self, b: &[u8]) -> bool {
        self.bytes.borrow_mut().extend_from_slice(b);
        true
    }
}

impl Object for Rec {}

macro_rules! num {
    ($get:ident, $t:ty, $n:literal) => {
        fn $get(&self, v: &mut $t) -> bool {
            self.take::<$n>().map(|b| *v = <$t>::from_le_bytes(b)).is_some()
        }
    };
}

impl IStream for Rec {
    num!(get_sint8, i8, 1);
    num!(get_uint8, u8, 1);
    num!(get_sint16, i16, 2);
    num!(get_uint16, u16, 2);
    num!(get_sint32, i32, 4);
    num!(get_sint64, i64, 8);
    num!(get_uint64, u64, 8);
    num!(get_float32, f32, 4);
    num!(get_float64, f64, 8);
    fn get_uint32(&self, v: &mut u32) -> bool {
        let k = self.u32_reads.replace(self.u32_reads.get() + 1);
        let read = self.take::<4>().map(|b| *v = u32::from_le_bytes(b)).is_some();
        if self.bad_count == Some(k) {
            *v = self.bad_value;
        }
        read
    }
    fn get_gz_str(&self, out: &mut EngineString) -> bool {
        if self.endless {
            return true;
        }
        let mut text = Vec::new();
        loop {
            match self.take::<1>() {
                Some([0]) => break,
                Some([c]) => text.push(c),
                None => return false,
            }
        }
        *out = EngineString::from(String::from_utf8_lossy(&text).as_ref());
        true
    }
    fn skip(&self, _: u32) -> bool {
        unreachable!()
    }
    fn get_rz_char_str(&self, _: &mut [u8]) -> u32 {
        unreachable!()
    }
    fn get_gz_serializable(&self, _: &dyn Serializable) -> bool {
        unreachable!()
    }
    fn get_void(&self, _: &mut [u8]) -> bool {
        unreachable!()
    }
    fn get_error(&self) -> bool {
        self.error.get()
    }
    fn set_user_data(&self, _: Option<&Rc<dyn VariantInterface>>) {
        unreachable!()
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        unreachable!()
    }
}

macro_rules! put {
    ($set:ident, $t:ty) => {
        fn $set(&self, v: $t) -> bool {
            self.put(&v.to_le_bytes())
        }
    };
}

impl OStream for Rec {
    put!(set_sint8, i8);
    put!(set_uint8, u8);
    put!(set_sint16, i16);
    put!(set_uint16, u16);
    put!(set_sint32, i32);
    put!(set_uint32, u32);
    put!(set_sint64, i64);
    put!(set_uint64, u64);
    put!(set_float32, f32);
    put!(set_float64, f64);
    fn set_rz_char_str(&self, v: &std::ffi::CStr) -> u32 {
        u32::from(self.put(v.to_bytes_with_nul()))
    }
    fn flush(&self) {}
    fn set_gz_str(&self, _: &EngineString) -> bool {
        unreachable!()
    }
    fn set_gz_serializable(&self, _: &dyn Serializable) -> bool {
        unreachable!()
    }
    fn set_void(&self, _: &[u8]) -> bool {
        unreachable!()
    }
    fn get_error(&self) -> bool {
        false
    }
    fn set_user_data(&self, _: Option<&Rc<dyn VariantInterface>>) {
        unreachable!()
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        unreachable!()
    }
}

/// Reads a record of zeros (every count 0), which must load, then once per vector with that vector's count refused,
/// which must fail. `counts` are the positions of the vector counts among the unsigned 32-bit reads.
fn each_refused_vector_fails(counts: &[u32], read: impl Fn(&Rec) -> bool) {
    assert!(read(&Rec::zeros(None)), "the whole record loads");
    for &k in counts {
        assert!(!read(&Rec::zeros(Some(k))), "refused vector count at unsigned read {k}");
    }
}

/// Behaviour: a shake description with an unreadable float vector fails. Why: the original writes a count and that many floats, so a refused count is a broken record.
#[test]
fn shake_description_with_a_refused_vector_fails() {
    each_refused_vector_fails(&[0, 1], |s| read_shake_description(s, &mut ShakeDescription::default()));
}

/// Behaviour: a decal description with an unreadable float vector fails. Why: as for the shake description.
#[test]
fn decal_description_with_a_refused_vector_fails() {
    each_refused_vector_fails(&[2, 3, 4, 6], |s| read_decal_description(s, &mut DecalDescription::default()));
}

/// Behaviour: a particles description with an unreadable float or u32 vector fails. Why: as for the shake description.
#[test]
fn particles_description_with_a_refused_vector_fails() {
    each_refused_vector_fails(&[4, 6, 7, 8, 9, 12, 13, 17, 18], |s| {
        read_particles_description(s, &mut FxParticlesDescription::new())
    });
}

/// Behaviour: a version 1 particles description with an unreadable float or u32 vector fails. Why: as for the shake description.
#[test]
fn version_1_particles_description_with_a_refused_vector_fails() {
    each_refused_vector_fails(&[3, 5, 6, 7, 8, 11, 12, 15, 16], |s| FxParticlesDescription::new().read_version1(s));
}

/// Behaviour: camera params with an unreadable float vector fail. Why: as for the shake description.
#[test]
fn camera_params_with_a_refused_vector_fail() {
    each_refused_vector_fails(&[0], |s| read_camera_params(s, &mut CameraParams::new()));
}

/// Behaviour: a light description with an unreadable float vector fails. Why: as for the shake description.
#[test]
fn light_description_with_a_refused_vector_fails() {
    each_refused_vector_fails(&[1], |s| read_light_description(s, &mut LightDescription::default()));
}

/// Behaviour: a dynamic particle description with an unreadable u32 vector fails. Why: as for the shake description.
#[test]
fn dynamic_particle_description_with_a_refused_vector_fails() {
    each_refused_vector_fails(&[2], |s| {
        read_dynamic_particle_description(s, &mut DynamicParticleDescriptionData::default())
    });
}

/// Reads a record of zeros once per list, with that list's count one above the limit, which must fail. `counts` are
/// the positions of the list counts among the unsigned 32-bit reads.
fn each_count_past_the_limit_fails(counts: &[u32], read: impl Fn(&Rec) -> bool) {
    assert!(read(&Rec::zeros(None)), "the whole record loads");
    for &k in counts {
        let s = Rec { bad_value: MAX_VECTOR_COUNT + 1, ..Rec::zeros(Some(k)) };
        assert!(!read(&s), "count past the limit at unsigned read {k}");
    }
}

/// Behaviour: a decal description with a 3D vector count past the limit fails. Why: the original's writer stores the length of a real list; a larger count is a broken record and must not size the list.
#[test]
fn decal_vector_count_past_the_limit_fails() {
    each_count_past_the_limit_fails(&[5], |s| read_decal_description(s, &mut DecalDescription::default()));
}

/// Behaviour: a particles description with a 3D vector, wiggle, tractor point or timed effect count past the limit fails. Why: as for the decal.
#[test]
fn particles_list_count_past_the_limit_fails() {
    each_count_past_the_limit_fails(&[5, 11, 15, 16], |s| {
        read_particles_description(s, &mut FxParticlesDescription::new())
    });
}

/// Behaviour: a version 1 particles description with a 3D vector, wiggle or tractor point count past the limit fails. Why: as for the decal.
#[test]
fn version_1_particles_list_count_past_the_limit_fails() {
    each_count_past_the_limit_fails(&[4, 10, 14], |s| FxParticlesDescription::new().read_version1(s));
}

/// Behaviour: a light description with a vector count past the limit fails. Why: as for the decal.
#[test]
fn light_vector_count_past_the_limit_fails() {
    each_count_past_the_limit_fails(&[0], |s| read_light_description(s, &mut LightDescription::default()));
}

/// Behaviour: an effect description with a description or event count past the limit fails. Why: as for the decal.
#[test]
fn effect_description_count_past_the_limit_fails() {
    each_count_past_the_limit_fails(&[2, 3], |s| read_effect_description(s, &mut FxEffectDescription::default()));
}

/// Behaviour: a version 1 effect description with a description or event count past the limit fails. Why: as for the decal.
#[test]
fn version_1_effect_description_count_past_the_limit_fails() {
    each_count_past_the_limit_fails(&[2, 3], |s| FxEffectDescription::default().read_version1(s));
}

/// Behaviour: a sequence description with an item count past the limit fails. Why: as for the decal.
#[test]
fn sequence_item_count_past_the_limit_fails() {
    each_count_past_the_limit_fails(&[0], |s| SequenceDescription::new().read(s));
}

/// Behaviour: a sequence description cut right after its item count fails, having added at most the item it was reading. Why: the record cannot supply the items it announces.
#[test]
fn sequence_item_count_past_the_record_fails() {
    // Version, then the item count.
    let mut bytes = 1u16.to_le_bytes().to_vec();
    bytes.extend_from_slice(&1000u32.to_le_bytes());
    let d = SequenceDescription::new();
    assert!(!d.read(&Rec { bytes: RefCell::new(bytes), ..Rec::default() }));
    assert!(d.items.borrow().len() <= 1, "{} items", d.items.borrow().len());
}

/// The written record of an empty resource with `desc` in component table `table`.
fn record_with_component(table: usize, desc: Rc<dyn ComponentDescription>) -> Vec<u8> {
    let r = EffectsResource::new();
    r.collection.s.borrow_mut().components[table].descs.push(Some(desc));
    let s = Rec::default();
    assert!(r.write(&s));
    s.bytes.take()
}

/// Behaviour: a written resource holding each kind of component description loads. Why: it is what the writer produces; the scrubber's reader answers false even then.
#[test]
fn written_resource_with_each_component_loads() {
    let descs: [Rc<dyn ComponentDescription>; 6] = [
        crate::brush_effect::BrushDescription::new(),
        crate::attractor_effect::AttractorDescription::new(),
        crate::scrubber_effect::ScrubberDescription::new(),
        SequenceDescription::new(),
        crate::sound_effect::SoundDescription::new(),
        crate::camera_effect::CameraDescription::new(),
    ];
    for (table, desc) in descs.into_iter().enumerate() {
        assert!(load_resource(record_with_component(table, desc)), "component table {table}");
    }
}

/// Behaviour: a component description that refuses its record fails the resource load. Why: as for the decal.
#[test]
fn refused_component_fails_the_resource() {
    let mut rec = record_with_component(3, SequenceDescription::new());
    // The sequence table's count, then the description: version (u16), item count, flags.
    const COUNT: usize = 38;
    const ITEMS: usize = COUNT + 4 + 2;
    assert_eq!(rec[COUNT..COUNT + 4], 1u32.to_le_bytes(), "the sequence table's count");
    assert_eq!(rec[ITEMS..ITEMS + 8], [0; 8], "the item count and the flags");
    rec[ITEMS..ITEMS + 4].copy_from_slice(&(MAX_VECTOR_COUNT + 1).to_le_bytes());
    // Without the flags the rest of the record lines up after the refused count, so only the refusal can fail it.
    rec.drain(ITEMS + 4..ITEMS + 8);
    assert!(!load_resource(rec));
}

/// The written record of a resource holding `decals` default decals.
fn resource_record(decals: usize) -> Vec<u8> {
    let r = EffectsResource::new();
    r.collection.s.borrow_mut().decals.resize(decals, DecalDescription::default());
    let s = Rec::default();
    assert!(r.write(&s));
    s.bytes.take()
}

fn load_resource(bytes: Vec<u8>) -> bool {
    let s = Rec { bytes: RefCell::new(bytes), ..Rec::default() };
    EffectsResource::new().read(&s)
}

/// Offsets of the list counts in the record of an empty resource: particles, decals, shakes, lights, the six
/// component tables, dynamic particles, effects, bindings and message triggers.
const RESOURCE_COUNTS: [usize; 14] = [4, 10, 16, 22, 26, 30, 34, 38, 42, 46, 52, 58, 71, 77];

/// Loads the record of an empty resource cut right after the count at `at`, with that count replaced by `count`.
/// Returns the load's result and how many list entries the resource holds afterwards.
fn load_cut_after_count(at: usize, count: u32) -> (bool, usize) {
    let mut rec = resource_record(0);
    assert_eq!(rec[at..at + 4], [0; 4], "an empty list's count at {at}");
    rec[at..at + 4].copy_from_slice(&count.to_le_bytes());
    rec.truncate(at + 4);
    let r = EffectsResource::new();
    let ok = r.read(&Rec { bytes: RefCell::new(rec), ..Rec::default() });
    let st = r.collection.s.borrow();
    let entries = st.particles.len()
        + st.decals.len()
        + st.shakes.len()
        + st.lights.len()
        + st.components.iter().map(|c| c.descs.len()).sum::<usize>()
        + st.dynamics.len()
        + st.effects.len()
        + st.bindings.len()
        + st.triggers.len();
    (ok, entries)
}

/// Behaviour: a resource list count past the limit fails the load without adding entries. Why: the original writes the length of a real list; a larger count is a broken record.
#[test]
fn resource_count_past_the_limit_adds_nothing() {
    for at in RESOURCE_COUNTS {
        assert_eq!(load_cut_after_count(at, MAX_VECTOR_COUNT + 1), (false, 0), "count at {at}");
    }
}

/// Behaviour: a resource cut right after a list count fails, having added at most the entry it was reading. Why: the record cannot supply the entries it announces.
#[test]
fn resource_count_past_the_record_fails() {
    for at in RESOURCE_COUNTS {
        let (ok, entries) = load_cut_after_count(at, 1000);
        assert!(!ok && entries <= 1, "count at {at}: loaded {ok}, {entries} entries");
    }
}

/// Behaviour: a written resource loads. Why: the reader takes the fields in the writer's order.
#[test]
fn written_resource_loads() {
    assert!(load_resource(resource_record(1)));
}

/// Behaviour: a resource cut inside a decal's first vector count fails. Why: the record cannot supply the decal.
#[test]
fn resource_cut_inside_a_decal_fails() {
    let mut rec = resource_record(1);
    // Version, particle section (sub-version, count), decal section header, then the decal's 14 leading bytes.
    rec.truncate(2 + 6 + 6 + 14 + 2);
    assert!(!load_resource(rec));
}

/// Behaviour: a resource cut before the closing pair of its effect name index fails. Why: the original writes the pair ('end', -1) after the last name; without it the index never closes.
#[test]
fn resource_cut_before_the_index_end_fails() {
    let mut rec = resource_record(0);
    // The closing pair (4 + 4 bytes), the camera flag, the bindings count and the trigger section.
    rec.truncate(rec.len() - 19);
    assert!(!load_resource(rec));
}
