//! Data records of the effects and lot/flora code that the interfaces pass by reference
//! (etapa J2, sheet J2-fx): they were `dyn Any` placeholders the owners downcast. The owners
//! (`av_effects`, `av_sim`, `av_networks`) re-export them; methods that need the owner crate
//! (stream readers) stay there as extension traits.

use std::cell::Cell;
use std::rc::Rc;

use super::{Transform, Vector3};

/// A tractor point: two 3D vectors followed by two floats, the floats at byte offsets 0x18 and 0x1c.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct TractorPoint {
    pub position: Vector3,
    pub tangent: Vector3,
    pub unknown_f32_18: f32,
    pub scale: f32,
}

/// A wiggle entry (0x1c bytes), stored in a vector: a float followed by two 3D vectors. Copied by assignment.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct Wiggle {
    pub value_0: f32,
    pub vector_4: Vector3,
    pub vector_10: Vector3,
}

/// A timed effect, stored in a vector whose elements need dropping. Holds a string at offset 0 and a float at offset 0x18.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TimedEffect {
    /// The effect name (a string).
    pub name: Vec<u8>,
    /// The time.
    pub time: f32,
}

/// Assignment copies every field. Dropping frees the vectors from last to first, then the string.
/// Fields at bytes 0x12e..0x130 and 0x25c..0x260 are not initialised by the constructor and start at zero here.
#[derive(Clone, Debug, PartialEq)]
pub struct ParticlesDescriptionBase {
    pub qword_0: u64,
    pub qword_8: u64,
    pub qword_10: u64,
    pub float_18: f32,
    pub float_1c: f32,
    pub float_20: f32,
    /// Offset 0x24: read as a u32.
    pub dword_24: u32,
    pub float_28: f32,
    pub float_2c: f32,
    pub float_30: f32,
    pub float_34: f32,
    pub float_38: f32,
    pub float_3c: f32,
    pub float_40: f32,
    pub float_44: f32,
    pub float_48: f32,
    pub float_4c: f32,
    pub float_50: f32,
    pub float_54: f32,
    pub float_58: f32,
    pub float_5c: f32,
    pub float_60: f32,
    pub float_64: f32,
    pub float_68: f32,
    pub float_6c: f32,
    pub float_70: f32,
    /// Eight dwords, zero (five floats, a 3D vector and one more dword that nothing reads).
    pub float_74: f32,
    pub float_78: f32,
    pub float_7c: f32,
    pub float_80: f32,
    pub float_84: f32,
    pub float_88: f32,
    pub float_8c: f32,
    pub float_90: f32,
    pub dword_94: u32,
    pub floats_98: Vec<f32>,
    pub vectors_b0: Vec<Vector3>,
    pub floats_c8: Vec<f32>,
    pub floats_e0: Vec<f32>,
    pub floats_f8: Vec<f32>,
    pub floats_110: Vec<f32>,
    /// A 32-bit unsigned integer, then two 8-bit unsigned integers (the assignment operator copies
    /// the whole range with one memcpy).
    pub dword_128: u32,
    pub byte_12c: u8,
    pub byte_12d: u8,
    /// Never written by the constructor nor read by `ReadVersion1`.
    pub padding_12e: [u8; 2],
    pub float_130: f32,
    pub float_134: f32,
    pub float_138: f32,
    pub float_13c: f32,
    pub float_140: f32,
    pub float_144: f32,
    pub float_148: f32,
    pub float_14c: f32,
    pub float_150: f32,
    pub float_154: f32,
    pub float_158: f32,
    pub float_15c: f32,
    pub wiggles: Vec<Wiggle>,
    pub float_178: f32,
    pub float_17c: f32,
    pub float_180: f32,
    pub float_184: f32,
    pub float_188: f32,
    pub float_18c: f32,
    pub floats_190: Vec<f32>,
    /// Five floats, zero.
    pub floats_1a8: [f32; 5],
    pub float_1bc: f32,
    pub float_1c0: f32,
    pub float_1c4: f32,
    pub float_1c8: f32,
    pub float_1cc: f32,
    /// A string (bytes).
    pub string_1d0: Vec<u8>,
    pub word_1e8: u16,
    pub word_1ea: u16,
    pub float_1ec: f32,
    pub float_1f0: f32,
    pub float_1f4: f32,
    pub float_1f8: f32,
    pub float_1fc: f32,
    pub float_200: f32,
    pub float_204: f32,
    pub float_208: f32,
    pub float_20c: f32,
    pub float_210: f32,
    pub float_214: f32,
    pub float_218: f32,
    pub float_21c: f32,
    pub floats_220: Vec<f32>,
    pub float_238: f32,
    pub dword_23c: u32,
    pub tractor_points: Vec<TractorPoint>,
    pub float_258: f32,
    pub dword_25c: u32,
    pub timed_effects: Vec<TimedEffect>,
    pub float_278: f32,
    pub float_27c: f32,
    pub dwords_280: Vec<u32>,
    pub float_298: f32,
    pub float_29c: f32,
    pub floats_2a0: Vec<f32>,
    pub float_2b8: f32,
}

impl ParticlesDescriptionBase {
    /// Constructs with one element in each of seven vectors, in order: 30.0, white (1,1,1), 1.0, 1.0, 1.0, 0.0, and 400.0.
    pub fn new() -> Self {
        Self {
            qword_0: 0,
            qword_8: 0,
            qword_10: 0,
            // Two 2.0 values stored at offsets 0x18 and 0x1c.
            float_18: 2.0,
            float_1c: 2.0,
            // `f20 = 0x3f800000` as a u64 store: `f24` becomes 0
            float_20: 1.0,
            dword_24: 0,
            float_28: 0.0,
            float_2c: -1.0,
            float_30: -1.0,
            float_34: -1.0,
            float_38: f32::from_bits(0xbf80_0000),
            float_3c: 0.0,
            float_40: 1.0,
            float_44: 0.0,
            float_48: 0.0,
            float_4c: f32::from_bits(0x3f80_0000),
            float_50: 0.0,
            float_54: 0.0,
            float_58: 0.0,
            float_5c: -1.0,
            float_60: -1.0,
            float_64: -1.0,
            float_68: 1.0,
            float_6c: f32::from_bits(0x3f80_0000),
            float_70: f32::from_bits(0x3f80_0000),
            float_74: 0.0,
            float_78: 0.0,
            float_7c: 0.0,
            float_80: 0.0,
            float_84: 0.0,
            float_88: 0.0,
            float_8c: 0.0,
            float_90: 0.0,
            dword_94: 0,
            floats_98: vec![f32::from_bits(0x41f0_0000)],
            vectors_b0: vec![Vector3 { x: 1.0, y: 1.0, z: 1.0 }],
            floats_c8: vec![1.0],
            floats_e0: vec![1.0],
            floats_f8: vec![1.0],
            floats_110: vec![0.0],
            dword_128: 0,
            byte_12c: 0,
            byte_12d: 0,
            padding_12e: [0; 2],
            float_130: 0.0,
            float_134: 0.0,
            float_138: 0.0,
            float_13c: 0.0,
            float_140: 0.0,
            float_144: 0.0,
            float_148: 0.0,
            float_14c: 0.0,
            float_150: 0.0,
            float_154: 0.0,
            float_158: 0.0,
            float_15c: 0.0,
            wiggles: Vec::new(),
            float_178: 0.0,
            float_17c: 1.0,
            float_180: 0.0,
            float_184: 0.0,
            float_188: 1.0,
            float_18c: 0.0,
            floats_190: Vec::new(),
            floats_1a8: [0.0; 5],
            float_1bc: -1_000_000_000.0,
            float_1c0: 0.0,
            float_1c4: 1.0,
            float_1c8: -10_000.0,
            float_1cc: f32::from_bits(0x461c_4000),
            string_1d0: Vec::new(),
            word_1e8: 0,
            word_1ea: 1,
            float_1ec: 1.0,
            float_1f0: 5.0,
            float_1f4: 5.0,
            float_1f8: 50.0,
            float_1fc: f32::from_bits(0x4248_0000),
            float_200: f32::from_bits(0x3dcc_cccd),
            float_204: f32::from_bits(0x3e4c_cccd),
            float_208: 0.0,
            float_20c: 0.0,
            float_210: 0.0,
            float_214: 0.0,
            float_218: 0.0,
            float_21c: 0.0,
            floats_220: Vec::new(),
            float_238: f32::from_bits(0x3f80_0000),
            dword_23c: 0,
            tractor_points: Vec::new(),
            float_258: 0.0,
            dword_25c: 0,
            timed_effects: Vec::new(),
            float_278: 0.0,
            float_27c: 0.0,
            dwords_280: Vec::new(),
            float_298: 0.0,
            float_29c: f32::from_bits(0x4080_0000),
            floats_2a0: vec![f32::from_bits(0x43c8_0000)],
            float_2b8: f32::from_bits(0x4080_0000),
        }
    }

    /// Copies every field from `src`: the vectors are assigned and the string is cloned.
    /// `&mut self` cannot alias `src`, so no self-assignment check is needed.
    pub fn assign(&mut self, src: &ParticlesDescriptionBase) -> &mut Self {
        self.clone_from(src);
        self
    }
}

impl Default for ParticlesDescriptionBase {
    fn default() -> Self {
        Self::new()
    }
}

/// Full particle description: the base plus a reference count kept in the base's tail padding.
/// The count is only tracked here; the owning `Box`/`Rc` frees the object on drop, so reaching zero does not free it.
#[derive(Debug, PartialEq)]
pub struct FxParticlesDescription {
    pub base: ParticlesDescriptionBase,
    pub ref_count: Cell<u32>,
}

impl FxParticlesDescription {
    /// Constructor: builds the base, then zeroes the reference count.
    pub fn new() -> Self {
        Self { base: ParticlesDescriptionBase::new(), ref_count: Cell::new(0) }
    }

    /// Increments the reference count and returns the new value.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n
    }

    /// Decrements the reference count and returns the new value. Freeing happens through the owner, not here (see the struct note).
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get().wrapping_sub(1);
        self.ref_count.set(n);
        n
    }

    /// Copies the base description only; the reference count is not copied.
    pub fn assign(&mut self, src: &FxParticlesDescription) -> &mut Self {
        self.base.assign(&src.base);
        self
    }
}

impl Default for FxParticlesDescription {
    fn default() -> Self {
        Self::new()
    }
}

/// White colour (1,1,1), used by the decal constructor.
const K_COLOR_WHITE: Vector3 = Vector3 { x: 1.0, y: 1.0, z: 1.0 };

/// Decal description (0xa8 bytes).
#[derive(Clone, Debug, PartialEq)]
pub struct FxDecalDescription {
    pub qword_0: u64,
    pub dword_8: u32,
    /// Two bytes, set by `movw $0x100` to 0 and 1.
    pub byte_fc: u8,
    pub byte_fd: u8,
    pub float_10: f32,
    /// Lists of floats.
    pub floats_18: Vec<f32>,
    pub floats_30: Vec<f32>,
    pub floats_48: Vec<f32>,
    /// A list of 3D vectors.
    pub vectors_60: Vec<Vector3>,
    /// A list of floats.
    pub floats_78: Vec<f32>,
    /// Four-float rotation, default [0, 0, 0, 1.0].
    pub rotation: [f32; 4],
    pub dword_a0: u32,
    pub dword_a4: u32,
}

impl FxDecalDescription {
    /// Defaults: 0 at offset 0x0, 0 at 0x8, 0x100 at 0xc, 5.0 at 0x10.
    /// Vectors each start with one element: {0.0}, {1.0}, {1.0}, white, {1.0}. Rotation is [0, 0, 0, 1.0] and the final field is 0.
    pub fn new() -> Self {
        Self {
            qword_0: 0,
            dword_8: 0,
            byte_fc: 0,
            byte_fd: 1,
            float_10: 5.0,
            floats_18: vec![0.0],
            floats_30: vec![1.0],
            floats_48: vec![1.0],
            vectors_60: vec![K_COLOR_WHITE],
            floats_78: vec![1.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            dword_a0: 0,
            dword_a4: 0,
        }
    }
}

impl Default for FxDecalDescription {
    fn default() -> Self {
        Self::new()
    }
}

/// The shake description (`FxShakeDescription`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FxShakeDescription {
    pub float_0: f32,
    pub float_4: f32,
    /// Lists of floats.
    pub floats_8: Vec<f32>,
    pub floats_20: Vec<f32>,
    pub float_38: f32,
    /// The base table (`kShakeBaseTableTypes`).
    pub base_table: i32,
}

/// The light description (`FxLightDescription`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FxLightDescription {
    /// A list of 3D vectors.
    pub vectors: Vec<Vector3>,
    /// A list of floats.
    pub floats: Vec<f32>,
    pub float_30: f32,
}

/// Message trigger: an int followed by a string. Adding a trigger copies the int and clones the string.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FxMessageTriggerDescription {
    pub trigger_id: u32,
    /// A string.
    pub name: String,
}

/// Description record (0x80 bytes) for an effect.
#[derive(Clone, Debug, Default)]
pub struct DescriptionRec {
    /// A string.
    pub name: String,
    pub byte_18: u8,
    pub dword_20: u32,
    /// A transform (`Transform`).
    pub transform: Transform,
    pub byte_60: u8,
    pub byte_61: u8,
    pub word_62: u16,
    pub word_64: u16,
    pub floats_68: [f32; 4],
    pub last_tick: u16,
    pub word_7a: u16,
    pub int_7c: i32,
}

/// Event record (0x28 bytes).
#[derive(Clone, Debug, Default)]
pub struct EventRec {
    pub id: u32,
    /// A string.
    pub name: String,
    pub float_20: f32,
    pub sfx_id: u32,
}

/// `FxEffectDescription` (sizeof 0x68, sc4skel): the concrete type behind
/// `av_iface::types::FxEffectDescription` (`dyn Any`).
#[derive(Clone, Debug, Default)]
pub struct FxEffectDescription {
    /// Stored as a u32 at offset 0 and zero-extended to 64 bits.
    pub id: u64,
    /// Written straight into the low dword; the dword after it is not touched.
    pub value: u32,
    pub dword_fc: u32,
    /// A list of descriptions (`DescriptionRec`).
    pub descriptions: Vec<DescriptionRec>,
    /// A list of events (`EventRec`).
    pub events: Vec<EventRec>,
    pub int_40: i32,
    /// Never accessed.
    pub unused_44: [u32; 3],
    /// A string.
    pub name: String,
}

/// StaticFloraData (sizeof 0x188): the fields the simulator reads. R-O0-03c owns the class.
pub struct StaticFloraData {
    /// The flora type (the map key).
    pub flora_type: u32,
    pub dword_4: u32,
    /// The type that `SimulateExistingFloraOccupant` seeds.
    pub seed_type: Cell<u32>,
    /// The inversion flag used by `GetElevationIndex`; also used by
    /// `AdjustFloraPositionFromTerrainChange`.
    pub elevation_inverted: u8,
    /// Age of maturity (days).
    pub maturity_age: f32,
    /// Age from which it seeds.
    pub seeding_start_age: f32,
    /// Days between seedings.
    pub seeding_interval: f32,
    /// Seeds per seeding (rounded).
    pub seeds_per_seeding: f32,
    /// Radius used when seeding.
    pub seeding_radius: f32,
    /// The two maximum ages.
    pub max_age_24: f32,
    pub max_age_28: f32,
    pub float_2c: f32,
    /// Lowest propagation score.
    pub min_propagation_score: f32,
    /// The chance of seeding.
    pub seeding_probability: f32,
    pub float_38: f32,
    pub float_3c: f32,
    pub float_40: f32,
    pub float_44: f32,
    pub float_48: f32,
    pub float_4c: f32,
    /// Propagation score 0..255 by [elevation index][moisture type].
    pub table: [[u8; 16]; 16],
    pub dword_150: u32,
    /// A list of 32-bit unsigned values, freed when the struct is dropped.
    pub values_158: Vec<u32>,
    /// The 64-bit value of property 0x49cac341.
    pub property_value: i64,
    /// The flora exemplar, shared by both sides of the port.
    /// Written by the flora simulator when it loads the static data and read by the flora occupant.
    pub exemplar: Option<Rc<dyn crate::ResExemplarInterface>>,
    /// Flags: bit 0 = `DoMonthlySimulation` never seeds it; bit 1 = ages without the 0x51
    /// switch.
    pub flags: u32,
    /// Reference count.
    pub ref_count: Cell<u32>,
}

impl StaticFloraData {
    /// Default static flora data: offset 0x34 is zero, the vectors at 0x158 and 0x178 are empty, refcount is 1.
    /// Fields not set by the default setup (0x154, 0x170, and the flags at 0x180) start at zero here.
    pub fn new() -> Self {
        Self {
            flora_type: 0,
            dword_4: 0,
            seed_type: Cell::new(0),
            elevation_inverted: 0,
            maturity_age: 0.0,
            seeding_start_age: 0.0,
            seeding_interval: 0.0,
            seeds_per_seeding: 0.0,
            seeding_radius: 0.0,
            max_age_24: 0.0,
            max_age_28: 0.0,
            float_2c: 0.0,
            min_propagation_score: 0.0,
            seeding_probability: 0.0,
            float_38: 0.0,
            float_3c: 0.0,
            float_40: 0.0,
            float_44: 0.0,
            float_48: 0.0,
            float_4c: 0.0,
            table: [[0; 16]; 16],
            dword_150: 0,
            values_158: Vec::new(),
            property_value: 0,
            exemplar: None,
            flags: 0,
            ref_count: Cell::new(1),
        }
    }

    /// Decrements the reference count (at 0x184) if it is at least 2 and returns the new value. Otherwise returns 0.
    /// Here the object is an `Rc`, so Drop runs when the last `Rc` goes, right after the caller drops the one it released.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get();
        if n >= 2 {
            self.ref_count.set(n - 1);
            return n - 1;
        }
        0
    }
}

impl Drop for StaticFloraData {
    /// Drop: takes the pointer at 0x178 out and releases it first. A second release happens only if the first put something back in that slot, which nothing does.
    /// Then the vector at 0x158 is freed.
    fn drop(&mut self) {
        if let Some(p) = self.exemplar.take() {
            drop(p);
            drop(self.exemplar.take());
        }
        self.values_158 = Vec::new();
    }
}

impl Default for StaticFloraData {
    fn default() -> Self {
        Self::new()
    }
}

/// A 64-byte record stored by value in the vector at offset 0xd8. Byte 0 is compared, bytes 1 and 2 are read as unsigned, and byte 3 is compared.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LotConfigObject {
    /// Type (0 building, 2 base, 3 foundation...).
    pub kind: u8,
    /// (bits 0x30: level of detail used in the Load filter).
    pub flags_1: u8,
    pub byte_2: u8,
    /// Bit 31 of the 3rd word.
    pub flags_3: u8,
    /// Position.
    pub x: f32,
    pub y: f32,
    pub z: f32,
    /// Rectangle.
    pub rect_10: f32,
    pub rect_14: f32,
    pub rect_18: f32,
    pub rect_1c: f32,
    pub dword_20: u32,
    /// Object ID.
    pub object_id: u32,
    /// A list of unsigned 32-bit integers.
    pub ids: Vec<u32>,
}
