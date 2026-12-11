/// Constant holding the switch prefix `"-"`.
pub const K_UNPROCESSED_SWITCH_CHARS: &str = "-";
/// `nSCRes::kSwitchChars`: "-+" (size 0x4, `movw $0x2b2d`).
pub const K_SWITCH_CHARS: &str = "-+";
/// `nSCRes::kComment`: "#" (`movw $0x2302`).
pub const K_COMMENT: &str = "#";
/// `nSCRes::kWhiteSpace`: " \t\n\r" (size 0x8, `movl $0xd0a0920`).
pub const K_WHITE_SPACE: &str = " \t\n\r";
/// `nSCRes::kQuotes`: "'\"" (size 0x4, `movw $0x2227`).
pub const K_QUOTES: &str = "'\"";
/// `nSCRes::kOpenBrackets`: "[({" (size 0x6, `movl $0x7b285b`).
pub const K_OPEN_BRACKETS: &str = "[({";
/// `nSCRes::kCloseBrackets`: "])}" (size 0x6, `movl $0x7d295d`).
pub const K_CLOSE_BRACKETS: &str = "])}";
/// `nSCRes::kVariableStart`: "$" (`movw $0x2402`).
pub const K_VARIABLE_START: &str = "$";

/// Header constants only (3D colours and the string constants above). Nothing to do at run time.
pub fn static_init() {}

// The block and group commands (effect blocks: dynamic particle, decal, shake, light, sequence; group commands: shake, tint, chain, select, systemSequence) and the parser state they touch.

use framework::object::RoleLookup as _;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use ::av_res::res_command_parser::{
    BlockCommand, CommandParser, CommandParserInterface, EnumParseInfo, FromState, ParseError, SimpleCommand,
    SimpleCommandT, count_arguments, find_non_switch_indices, find_switch_argument_indices, parse_bool, parse_color,
    parse_enum, parse_float, parse_int, parse_uint, parse_vector2, parse_vector3, split_into_arguments,
};
use av_api::prelude::ctx;
use av_iface::types::{DynamicParticleDescriptionData, Transform, Vector2, Vector3};
use av_iface::*;
use framework::string::EngineString;

use crate::brush_effect::BrushDescription;
use crate::visual_effect::effect_flags;

use crate::attractor_effect::AttractorDescription;
use crate::camera_effect::CameraDescription;
use crate::effects_collection::MessageTriggerDescription;
use crate::misc_effect_definitions::FxEffectDescription as EffectDescription;
use crate::misc_effect_definitions::{DescriptionRec, EventRec};
use crate::particles_description::FxParticlesDescription as ParticlesDescription;
use crate::particles_description::{TractorPoint, Wiggle};
use crate::scrubber_effect::ScrubberDescription;
use crate::sequence_effect::ItemRec;
use crate::sequence_effect::SequenceDescription;
use crate::sound_effect::SoundDescription;

/// The blue colour vector, (0, 0, 1).
const K_COLOR_BLUE: Vector3 = Vector3 { x: 0.0, y: 0.0, z: 1.0 };

/// Shake base table type names: "random" maps to 0 and "sineY" maps to 1, terminated by a null entry.
pub const K_SHAKE_BASE_TABLE_TYPES: &[EnumParseInfo] = &[
    EnumParseInfo { name: Some("random"), value: 0 },
    EnumParseInfo { name: Some("sineY"), value: 1 },
    EnumParseInfo { name: None, value: 0 },
];

pub use av_iface::types::{
    FxDecalDescription as DecalDescription, FxLightDescription as LightDescription,
    FxShakeDescription as ShakeDescription,
};

/// Plain-data scalar state of [`EffectsParser`], kept in one `Send + Sync` record so a single
/// borrow reads or updates it as a unit.
#[derive(Clone, Copy, Debug)]
struct EffectsParserState {
    /// A one-byte flag. `EnableResourceSaving` sets it; `SetManager` and `ParseEnd` clear it.
    resource_saving: bool,
    /// filled in as the effects resource command parses it.
    resource_key: [u32; 3],
    /// manualRestart 0x100. Parse stores both dwords of the flags as 0.
    effect_flags: u64,
    /// The priority, 1 to 5.
    priority: u32,
    /// Not touched by the commands.
    effect_fc: u32,
    /// The startMessage values.
    start_message: [u32; 3],
    /// Not touched by the commands.
    effect_f4c: u32,
    /// The selection group of the descriptions added now (0 outside a select block).
    select_group: u32,
    /// The last selection group handed out.
    select_counter: u32,
    /// The first description of the open select block.
    select_start: u32,
    /// Whether we are inside a systemSequence block.
    system_sequence: bool,
    /// -tractorTimeScale) advances and rescales it.
    tractor_time: f32,
    /// -tractorTimeScale sets it, the tractor speeds divide by it.
    tractor_time_scale: f32,
    /// The id of the open effectGroupID block.
    group_id: u32,
}

/// The parser state: the command-parser base plus the members the effect commands read and write. The constructor and parser methods are defined separately; this only declares the state.
/// Dropping the parser frees the test effects, the remap map, the sequence, the description strings and vectors, and the four name maps, and releases the shared handles (the `Rc`s), then drops the command-parser base.
pub struct EffectsParser {
    /// Self handle: `State()` (an `&self` interface method) hands out the parser; empty for
    /// [`Self::with_base`].
    me: Weak<EffectsParser>,
    /// The base command parser, of type `CommandParser`.
    pub base: CommandParser,
    /// The effects manager interface. Set by `SetManager`, and read by the test effects command.
    pub manager: RefCell<Option<Rc<dyn EffectsManagerInterface>>>,
    /// The render properties interface, set in `ParseBegin`.
    pub render_properties: RefCell<Option<Rc<dyn RenderPropertiesInterface>>>,
    /// A list of the test effects.
    pub test_effects: RefCell<Vec<Rc<dyn VisualEffectInterface>>>,
    /// Transition type passed to start for the test effect at the same index; emptied at the start of each parse.
    pub test_effect_transitions: RefCell<Vec<u32>>,
    /// The effects resource built by an `effectsResource` block; released when that block ends and when parsing ends.
    pub resource: RefCell<Option<Rc<dyn EffectsResourceInterface>>>,
    /// The key of the effects resource being built (type, group, instance),
    /// The effects collection, held as a reference-counted interface.
    pub collection: RefCell<Option<Rc<dyn EffectsCollectionInterface>>>,
    /// A map from texture names (lower case) to ids (`DecalTexture`).
    pub textures: RefCell<BTreeMap<String, u32>>,
    /// A map from model names (lower case) to ids.
    pub models: RefCell<BTreeMap<String, u32>>,
    /// A map from sound names (lower case) to ids (soundEffect).
    pub sounds: RefCell<BTreeMap<String, u32>>,
    /// A map from brush names (lower case) to ids (brushID, brush).
    pub brushes: RefCell<BTreeMap<String, u32>>,
    /// The name of the open particles block.
    pub particles_name: RefCell<String>,
    /// The particles description being built; its fields are in
    /// `.base`.
    pub particles: RefCell<ParticlesDescription>,
    /// The name of the open dynamic particle block.
    pub dynamic_name: RefCell<String>,
    /// The dynamic particle description.
    pub dynamic: RefCell<DynamicParticleDescriptionData>,
    /// The name of the open decal block.
    pub decal_name: RefCell<String>,
    /// The decal description.
    pub decal: RefCell<DecalDescription>,
    /// The name of the open shake block.
    pub shake_name: RefCell<String>,
    /// The shake description.
    pub shake: RefCell<ShakeDescription>,
    /// The name of the open light block.
    pub light_name: RefCell<String>,
    /// The light description.
    pub light: RefCell<LightDescription>,
    /// The name of the open effects block.
    pub effect_name: RefCell<String>,
    /// The effect description of the open effects block.
    /// Flags: viewRelative 1, noAutoStop 2, hardStop 4, rigid 8,
    /// noPropagate 0x10, applyCursor 0x20, ignoreOrientation 0x40, noLODStop 0x80,
    /// Description records collected during parsing.
    pub descriptions: RefCell<Vec<DescriptionRec>>,
    /// Event records collected during parsing.
    pub events: RefCell<Vec<EventRec>>,
    /// A string holding the chained effect.
    pub chain: RefCell<String>,
    /// The name of the open sequence block.
    pub sequence_name: RefCell<String>,
    /// A reference-counted sequence description.
    pub sequence: RefCell<Option<Rc<SequenceDescription>>>,
    /// The time of the last tractor point. Parsing a particle effect stores the last
    /// point's time here (0 with none); the particle force command (-tractor ... time,
    /// The tractor time scale: 1.0 from parsing a particle effect;
    /// Remap map from effect name to its remapping.
    pub remaps: RefCell<BTreeMap<String, EffectRemapping>>,
    /// Plain scalar state, see [`EffectsParserState`].
    st: RefCell<EffectsParserState>,
}

impl EffectsParser {
    /// Current `resource_saving`.
    pub(crate) fn resource_saving(&self) -> bool {
        self.st.borrow().resource_saving
    }
    /// Sets `resource_saving`.
    pub(crate) fn set_resource_saving(&self, v: bool) {
        self.st.borrow_mut().resource_saving = v;
    }
    /// Current `resource_key`.
    pub(crate) fn resource_key(&self) -> [u32; 3] {
        self.st.borrow().resource_key
    }
    /// Sets `resource_key`.
    pub(crate) fn set_resource_key(&self, v: [u32; 3]) {
        self.st.borrow_mut().resource_key = v;
    }
    /// Current `effect_flags`.
    pub(crate) fn effect_flags(&self) -> u64 {
        self.st.borrow().effect_flags
    }
    /// Sets `effect_flags`.
    pub(crate) fn set_effect_flags(&self, v: u64) {
        self.st.borrow_mut().effect_flags = v;
    }
    /// Current `priority`.
    pub(crate) fn priority(&self) -> u32 {
        self.st.borrow().priority
    }
    /// Sets `priority`.
    pub(crate) fn set_priority(&self, v: u32) {
        self.st.borrow_mut().priority = v;
    }
    /// Current `effect_fc`.
    pub(crate) fn effect_fc(&self) -> u32 {
        self.st.borrow().effect_fc
    }
    /// Current `start_message`.
    pub(crate) fn start_message(&self) -> [u32; 3] {
        self.st.borrow().start_message
    }
    /// Sets `start_message`.
    pub(crate) fn set_start_message(&self, v: [u32; 3]) {
        self.st.borrow_mut().start_message = v;
    }
    /// Current `effect_f4c`.
    pub(crate) fn effect_f4c(&self) -> u32 {
        self.st.borrow().effect_f4c
    }
    /// Current `select_group`.
    pub(crate) fn select_group(&self) -> u32 {
        self.st.borrow().select_group
    }
    /// Sets `select_group`.
    pub(crate) fn set_select_group(&self, v: u32) {
        self.st.borrow_mut().select_group = v;
    }
    /// Current `select_counter`.
    pub(crate) fn select_counter(&self) -> u32 {
        self.st.borrow().select_counter
    }
    /// Sets `select_counter`.
    pub(crate) fn set_select_counter(&self, v: u32) {
        self.st.borrow_mut().select_counter = v;
    }
    /// Current `select_start`.
    pub(crate) fn select_start(&self) -> u32 {
        self.st.borrow().select_start
    }
    /// Sets `select_start`.
    pub(crate) fn set_select_start(&self, v: u32) {
        self.st.borrow_mut().select_start = v;
    }
    /// Current `system_sequence`.
    pub(crate) fn system_sequence(&self) -> bool {
        self.st.borrow().system_sequence
    }
    /// Sets `system_sequence`.
    pub(crate) fn set_system_sequence(&self, v: bool) {
        self.st.borrow_mut().system_sequence = v;
    }
    /// Current `tractor_time`.
    pub(crate) fn tractor_time(&self) -> f32 {
        self.st.borrow().tractor_time
    }
    /// Sets `tractor_time`.
    pub(crate) fn set_tractor_time(&self, v: f32) {
        self.st.borrow_mut().tractor_time = v;
    }
    /// Current `tractor_time_scale`.
    pub(crate) fn tractor_time_scale(&self) -> f32 {
        self.st.borrow().tractor_time_scale
    }
    /// Sets `tractor_time_scale`.
    pub(crate) fn set_tractor_time_scale(&self, v: f32) {
        self.st.borrow_mut().tractor_time_scale = v;
    }
    /// Current `group_id`.
    pub(crate) fn group_id(&self) -> u32 {
        self.st.borrow().group_id
    }
    /// Sets `group_id`.
    pub(crate) fn set_group_id(&self, v: u32) {
        self.st.borrow_mut().group_id = v;
    }
}

/// A remapping entry, written by the effect-remap command and read by the effect command.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EffectRemapping {
    /// The priority the remapped effect gets (no range check).
    pub priority: i32,
    /// The new name, empty to keep the effect's.
    pub new_name: String,
    /// 0 from setPriority, 1 once an effect block used the remap.
    pub used: i32,
}

/// Camera parameters: a vector of zoom heights and four float values. The record is defined in av_iface; the camera-params command overwrites every member, so no constructor is run here.
pub use av_iface::CameraParameters as CameraParams;

impl EffectsParser {
    /// Builds the members in their empty state around `base`. Unlike `new`, it does not fill in default values; used by the command tests.
    pub fn with_base(base: CommandParser) -> Self {
        Self {
            me: Weak::new(),
            base,
            manager: RefCell::new(None),
            render_properties: RefCell::new(None),
            test_effects: RefCell::new(Vec::new()),
            test_effect_transitions: RefCell::new(Vec::new()),
            resource: RefCell::new(None),
            st: RefCell::new(EffectsParserState {
                resource_saving: false,
                resource_key: [0; 3],
                effect_flags: 0,
                priority: 0,
                effect_fc: 0,
                start_message: [0; 3],
                effect_f4c: 0,
                select_group: 0,
                select_counter: 0,
                select_start: 0,
                system_sequence: false,
                tractor_time: 0.0,
                tractor_time_scale: 0.0,
                group_id: 0,
            }),
            collection: RefCell::new(None),
            textures: RefCell::new(BTreeMap::new()),
            models: RefCell::new(BTreeMap::new()),
            sounds: RefCell::new(BTreeMap::new()),
            brushes: RefCell::new(BTreeMap::new()),
            particles_name: RefCell::new(String::new()),
            particles: RefCell::new(ParticlesDescription::new()),
            dynamic_name: RefCell::new(String::new()),
            dynamic: RefCell::new(DynamicParticleDescriptionData::new()),
            decal_name: RefCell::new(String::new()),
            decal: RefCell::new(DecalDescription::new()),
            shake_name: RefCell::new(String::new()),
            shake: RefCell::new(ShakeDescription::default()),
            light_name: RefCell::new(String::new()),
            light: RefCell::new(LightDescription::default()),
            effect_name: RefCell::new(String::new()),
            descriptions: RefCell::new(Vec::new()),
            events: RefCell::new(Vec::new()),
            chain: RefCell::new(String::new()),
            sequence_name: RefCell::new(String::new()),
            sequence: RefCell::new(None),
            remaps: RefCell::new(BTreeMap::new()),
        }
    }

    /// Creates the parser with the command-parser base, null manager and resource handles, empty maps, default particle, dynamic particle and decal descriptions, and everything else zeroed except light strength 2.0 and priority 1.
    /// The shake float fields are left zero.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me: &Weak<Self>| {
            let mut p = Self::with_base(CommandParser::new_base());
            p.me = me.clone();
            p.light.get_mut().float_30 = f32::from_bits(0x4000_0000);
            p.set_priority(1);
            p
        })
    }

    /// Start of a parse: runs the base begin step, empties the remap map, replaces the render properties, stops every test effect in order, then releases them from last to first and empties the transition list.
    fn parse_begin_effects(&self) {
        self.base.parse_begin_base();
        self.remaps.borrow_mut().clear();
        *self.render_properties.borrow_mut() = ctx().try_render_properties();
        let effects = std::mem::take(&mut *self.test_effects.borrow_mut());
        for e in &effects {
            e.stop(VisualEffectTransitionType(1));
        }
        for e in effects.into_iter().rev() {
            drop(e);
        }
        self.test_effect_transitions.borrow_mut().clear();
    }

    /// End-of-parse success hook: walks the remap map in order (the body is empty), then runs the base's success hook (also empty).
    fn parse_end_success_effects(&self) {
        for _ in self.remaps.borrow().iter() {}
    }

    /// End of parse: releases the render properties and empties the names of the particles, decal, shake, light, effects and sequence blocks. The dynamic particle name is deliberately left alone.
    /// Releases the sequence, resets the resource-saving flag to 0, releases the resource, then runs the base's end step.
    fn parse_end_effects(&self) {
        let old = self.render_properties.borrow_mut().take();
        drop(old);
        for name in [
            &self.particles_name,
            &self.decal_name,
            &self.shake_name,
            &self.light_name,
            &self.effect_name,
            &self.sequence_name,
        ] {
            name.borrow_mut().clear();
        }
        let old = self.sequence.borrow_mut().take();
        drop(old);
        self.set_resource_saving(false);
        let old = self.resource.borrow_mut().take();
        drop(old);
        self.base.parse_end_base();
    }

    /// Registers the base commands, then the effect commands in order: effectGroup, effectsResource, effect, particles, dynamicParticle, decal, shake, light, sequence. The block commands are built on the block command type.
    fn register_commands_effects(&self) {
        let b = &self.base;
        b.register_commands_base();
        b.register_command("renderprop", RenderPropCommand::new());
        b.register_command("textureID", TextureIDCommand::new());
        b.register_command("modelID", ModelIDCommand::new());
        b.register_command("soundID", SoundIDCommand::new());
        b.register_command("brushID", BrushIDCommand::new());
        b.register_command("effectID", EffectIDCommand::new());
        b.register_command("effectGroup", EffectGroupIDCommand::new());
        b.register_command("instance", EffectGroupIDInstanceCommand::new());
        b.register_command("testEffect", TestEffectCommand::new());
        b.register_command("messageTrigger", MessageTriggerCommand::new());
        b.register_command("camera", CameraParamsCommand::new());
        b.register_command("setPriority", EffectRemapCommand::new());
        b.register_command("effectsResource", EffectsResourceCommand::new());
        b.register_command("loadResource", LoadResourceCommand::new());
        b.register_command("effect", GroupEffectCommand::new());
        b.register_command("particles", ParticleEffectCommand::new());
        b.register_command("dynamicParticle", DynamicParticleEffectCommand::new());
        b.register_command("decal", DecalEffectCommand::new());
        b.register_command("shake", ShakeEffectCommand::new());
        b.register_command("light", LightEffectCommand::new());
        b.register_command("sequence", SequenceEffectCommand::new());
    }

    /// Stores the new manager, replacing the old one. If it is non-null, asks it for the effects collection and stores the answer (null if it has none), replacing the old collection. A null manager leaves the collection unchanged.
    /// The resource-saving flag is reset to 0 in every case.
    pub fn set_manager_effects(&self, m: Option<&Rc<dyn EffectsManagerInterface>>) {
        let same = match (self.manager.borrow().as_ref(), m) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = std::mem::replace(&mut *self.manager.borrow_mut(), m.cloned());
            drop(old);
        }
        if let Some(m) = m {
            let c = manager_collection(m);
            let old = std::mem::replace(&mut *self.collection.borrow_mut(), c);
            drop(old);
        }
        self.set_resource_saving(false);
    }

    /// Starts each test effect in order with its transition type. The count is re-read after each start call.
    pub fn start_test_effects_effects(&self) {
        let mut i = 0usize;
        loop {
            let (e, t) = {
                let effects = self.test_effects.borrow();
                if i >= effects.len() {
                    return;
                }
                (effects[i].clone(), self.test_effect_transitions.borrow()[i])
            };
            e.start(VisualEffectTransitionType(t));
            i += 1;
        }
    }

    /// Parses the per-description switches in order:
    /// - `-offset v`: sets the translation and sets flag bit 0.
    /// - `-rotateX/Y/Z a`, `-rotateXYZ x y z`, `-rotateZXY z x y`: rotate the 3x3 matrix in place by the angle times 2π (via sine and cosine), setting flag bit 2.
    /// - `-scale s`: sets the scale; flag bit 2 is set unless s is exactly 1.0 (NaN also sets it). Each rotation or scale switch also bumps the 8-bit counter, which wraps, once per switch.
    /// - `-lodRange a b` sets the LOD range to a and b+1; `-lod n` sets it to n and n+1; otherwise the range is 1 to 6. A LOD inside a select group is an error: "Can't specify LOD in a select".
    /// - `-emitScale a [b]` and `-sizeScale a [b]` set the emit and size scales (b defaults to a).
    /// - `-prob p` is only valid inside a select group (an error otherwise). Stores p as a 16-bit value, p × 65535 rounded to the nearest integer.
    /// - `-ignoreLength` sets bit 0 of the flag word; `-respectLength` clears it.
    ///   Returns whether `-respectLength` was present. The switch index list is a local here rather than a file-level static.
    pub fn parse_desc_rec_options(
        &self,
        args: &mut [EngineString],
        rec: &mut DescriptionRec,
    ) -> Result<bool, ParseError> {
        let mut sva: Vec<i32> = Vec::new();
        let t = &mut rec.transform;
        if find_switch_argument_indices(&mut sva, args, "offset", 1)? {
            let v = parse_vector3(&args[sva[0].wrap::<usize>()])?;
            t.trans_scale[0] = v.x;
            t.trans_scale[1] = v.y;
            t.trans_scale[2] = v.z;
            t.flags |= 1;
            t.generation = t.generation.wrapping_add(1);
        }
        let angle = |args: &[EngineString], i: usize| -> Result<(f32, f32), ParseError> {
            Ok(sincosf(mulss(parse_float(&args[i])?, 6.283_185_5)))
        };
        if find_switch_argument_indices(&mut sva, args, "rotateX", 1)? {
            let (s, c) = angle(args, sva[0].wrap::<usize>())?;
            rotate_x(t, s, c);
        }
        if find_switch_argument_indices(&mut sva, args, "rotateY", 1)? {
            let (s, c) = angle(args, sva[0].wrap::<usize>())?;
            rotate_y(t, s, c);
        }
        if find_switch_argument_indices(&mut sva, args, "rotateZ", 1)? {
            let (s, c) = angle(args, sva[0].wrap::<usize>())?;
            rotate_z(t, s, c);
        }
        if find_switch_argument_indices(&mut sva, args, "rotateXYZ", 3)? {
            let (s, c) = angle(args, sva[0].wrap::<usize>())?;
            rotate_x(t, s, c);
            let (s, c) = angle(args, sva[1].wrap::<usize>())?;
            rotate_y(t, s, c);
            let (s, c) = angle(args, sva[2].wrap::<usize>())?;
            rotate_z(t, s, c);
        }
        if find_switch_argument_indices(&mut sva, args, "rotateZXY", 3)? {
            let (s, c) = angle(args, sva[0].wrap::<usize>())?;
            rotate_z(t, s, c);
            let (s, c) = angle(args, sva[1].wrap::<usize>())?;
            rotate_x(t, s, c);
            let (s, c) = angle(args, sva[2].wrap::<usize>())?;
            rotate_y(t, s, c);
        }
        if find_switch_argument_indices(&mut sva, args, "scale", 1)? {
            let v = parse_float(&args[sva[0].wrap::<usize>()])?;
            t.trans_scale[3] = v;
            t.flags = if v == 1.0 { t.flags & 0xfd } else { t.flags | 2 };
            t.generation = t.generation.wrapping_add(1);
        }
        let in_select = self.select_group().trunc::<u16>() != 0;
        let select_lod = || ParseError::new("Can't specify LOD in a select");
        if find_switch_argument_indices(&mut sva, args, "lodRange", 2)? {
            if in_select {
                return Err(select_lod());
            }
            rec.byte_60 = parse_uint(&args[sva[0].wrap::<usize>()])?.trunc::<u8>();
            rec.byte_61 = parse_uint(&args[sva[1].wrap::<usize>()])?.wrapping_add(1).trunc::<u8>();
        } else if find_switch_argument_indices(&mut sva, args, "lod", 1)? {
            if in_select {
                return Err(select_lod());
            }
            let v = parse_uint(&args[sva[0].wrap::<usize>()])?;
            rec.byte_60 = v.trunc::<u8>();
            rec.byte_61 = v.wrapping_add(1).trunc::<u8>();
        } else {
            rec.byte_60 = 1;
            rec.byte_61 = 6;
        }
        if find_switch_argument_indices(&mut sva, args, "emitScale", 1)? {
            let mut v = parse_float(&args[sva[0].wrap::<usize>()])?;
            rec.floats_68[0] = v;
            if sva.len() >= 2 {
                v = parse_float(&args[sva[1].wrap::<usize>()])?;
            }
            rec.floats_68[1] = v;
        }
        if find_switch_argument_indices(&mut sva, args, "sizeScale", 1)? {
            let mut v = parse_float(&args[sva[0].wrap::<usize>()])?;
            rec.floats_68[2] = v;
            if sva.len() >= 2 {
                v = parse_float(&args[sva[1].wrap::<usize>()])?;
            }
            rec.floats_68[3] = v;
        }
        if find_switch_argument_indices(&mut sva, args, "prob", 1)? {
            if !in_select {
                return Err(ParseError::new("-prob only valid inside a select group"));
            }
            let p = parse_float(&args[sva[0].wrap::<usize>()])?;
            rec.word_7a = addss(mulss(p, 65535.0), 12_582_912.0).to_bits().trunc::<u16>();
        }
        if find_switch_argument_indices(&mut sva, args, "ignoreLength", 0)? {
            rec.dword_20 |= 1;
        }
        let respect = find_switch_argument_indices(&mut sva, args, "respectLength", 0)?;
        if respect {
            rec.dword_20 &= !1;
        }
        Ok(respect)
    }

    /// Does nothing without a collection. Otherwise builds a new record, registers the description with the collection to get its index, sets the type, the select group and bit 0 of the flags from `flag`, parses the options (result ignored), and pushes the record.
    pub fn add_anon_description(
        &self,
        args: &mut [EngineString],
        desc: &Rc<dyn ComponentDescription>,
        keep_flag: bool,
    ) -> Result<(), ParseError> {
        let Some(coll) = self.collection() else { return Ok(()) };
        let mut rec = new_description_rec();
        rec.int_7c = coll.add_component_description(None, Some(desc));
        // `movl %eax, 0x18`: the dword store; the record keeps the type in its first byte.
        rec.byte_18 = desc.type_().trunc::<u8>();
        self.push_description(args, rec, keep_flag)
    }

    /// The name and type arguments are ignored: the name is the first plain argument left by the non-switch search, and the type is always 6. Does nothing without a collection.
    /// If no description with that name and type 6 exists, reports "No such description: '%s'". Otherwise builds a new record with that name, type 6, and the rest as in `add_anon_description`, with the index left at -1.
    pub fn add_description(
        &self,
        args: &mut [EngineString],
        _name: Option<&str>,
        _kind: u32,
        keep_flag: bool,
    ) -> Result<(), ParseError> {
        let Some(coll) = self.collection() else { return Ok(()) };
        // sVa[0] as the caller left it: its FindNonSwitchIndices(&sVa, args, 1) again.
        let name = first_argument(args)?;
        if !coll.get_component_description(&name, 6, None) {
            return Err(ParseError::new(format!("No such description: '{name}'")));
        }
        let mut rec = new_description_rec();
        rec.name = name;
        rec.byte_18 = 6;
        self.push_description(args, rec, keep_flag)
    }

    /// The common tail of `AddDescription` and `AddAnonDescription`: the select group (as a u16)
    /// goes into the record's last tick, bit 0 of f20 is set from `flag`, the record options are
    /// parsed, and the push onto the description list has an inlined copy that stores the transform
    /// counter as 0.
    fn push_description(
        &self,
        args: &mut [EngineString],
        mut rec: DescriptionRec,
        keep_flag: bool,
    ) -> Result<(), ParseError> {
        rec.last_tick = self.select_group().trunc::<u16>();
        rec.dword_20 = if keep_flag { rec.dword_20 | 1 } else { rec.dword_20 & !1 };
        self.parse_desc_rec_options(args, &mut rec)?;
        rec.transform.generation = 0;
        self.descriptions.borrow_mut().push(rec);
        Ok(())
    }

    fn collection(&self) -> Option<Rc<dyn EffectsCollectionInterface>> {
        self.collection.borrow().clone()
    }

    /// The `this + vtable[-0xa0]` cast to the cICommandParser virtual base that the block
    /// commands hand to `StartBlock` (slot 4). `StartBlock` only reaches the block stack of the
    /// cCommandParser part, so the base is passed.
    fn as_command_parser(&self) -> &dyn CommandParserInterface {
        &self.base
    }
}

/// The effects collection of the manager the parser fills: the manager is its own collection.
/// None for a manager this crate did not create.
fn manager_collection(m: &Rc<dyn EffectsManagerInterface>) -> Option<Rc<dyn EffectsCollectionInterface>> {
    crate::effects_manager::EffectsManager::concrete(m).map(|c| c as Rc<dyn EffectsCollectionInterface>)
}

impl Object for EffectsParser {
    // Answers the effects-parser interface and otherwise defers to the command-parser base's interfaces. Reference counting and the standard unknown-interface behaviour come from the base.
    framework::interfaces! { EffectsParser {
        dyn EffectsParserInterface,
        dyn Object,
        dyn CommandParserInterface,
    } }
}

impl CommandParserInterface for EffectsParser {
    fn base(&self) -> &CommandParser {
        &self.base
    }
    fn as_parser(&self) -> &dyn CommandParserInterface {
        self
    }
    /// Returns this parser, which is the state the commands take.
    fn state(&self) -> Option<framework::DynObj> {
        self.me.upgrade().map(|o| framework::answer!(EffectsParser, o))
    }
    /// Parse-begin hook; see `parse_begin_effects`.
    fn parse_begin(&self) {
        self.parse_begin_effects();
    }
    /// Parse-end-success hook; see `parse_end_success_effects`.
    fn parse_end_success(&self) {
        self.parse_end_success_effects();
    }
    /// Parse-end hook; see `parse_end_effects`.
    fn parse_end(&self) {
        self.parse_end_effects();
    }
    /// Ready to parse once a manager is set.
    fn ready_to_parse(&self) -> bool {
        self.manager.borrow().is_some()
    }
    /// Registers the effect commands; see `register_commands_effects`.
    fn register_commands(&self) {
        self.register_commands_effects();
    }
}

/// The interface implementation for `EffectsParserInterface`: these entry points forward to the same
/// bodies.
impl EffectsParserInterface for EffectsParser {
    fn init(&self) {
        CommandParserInterface::init(self);
    }
    fn shutdown(&self) {
        CommandParserInterface::shutdown(self);
    }
    fn parse_begin(&self) {
        CommandParserInterface::parse_begin(self);
    }
    fn parse_end_success(&self) {
        CommandParserInterface::parse_end_success(self);
    }
    fn parse_end(&self) {
        CommandParserInterface::parse_end(self);
    }
    /// The slot has no result in the av_iface signature: the error stays with the caller of
    /// cICommandParser (the file parser goes through `ICommandParser`, which keeps it).
    fn parse_command(&self, line: &str) {
        let _ = CommandParserInterface::parse_command(self, line);
    }
    fn set_variable(&self, name: &str, value: &str) {
        CommandParserInterface::set_variable(self, name, value);
    }
    fn push_namespace(&self, name: &str) {
        CommandParserInterface::push_namespace(self, name);
    }
    fn pop_namespace(&self) {
        CommandParserInterface::pop_namespace(self);
    }
    fn purge_namespace(&self, name: &str) {
        CommandParserInterface::purge_namespace(self, name);
    }
    fn state(&self) -> *mut std::ffi::c_void {
        std::ptr::from_ref::<Self>(self) as *mut std::ffi::c_void
    }
    fn ready_to_parse(&self) -> bool {
        CommandParserInterface::ready_to_parse(self)
    }
    fn variable(&self, name: &str) -> Option<String> {
        CommandParserInterface::variable(self, name)
    }
    /// Sets the manager; see `set_manager_effects`.
    fn set_manager(&self, manager: Option<&Rc<dyn EffectsManagerInterface>>) {
        self.set_manager_effects(manager);
    }
    /// Turns on resource saving by setting the flag to 1.
    fn enable_resource_saving(&self) {
        self.set_resource_saving(true);
    }
    /// Starts the test effects; see `start_test_effects_effects`.
    fn start_test_effects(&self) {
        self.start_test_effects_effects();
    }
}

/// cBlockCommandT<EffectsParser> / cSimpleCommandT<EffectsParser>: `parser->State()`
/// (slot 13) is the EffectsParser.
impl FromState for EffectsParser {
    fn with_state<R>(parser: &dyn CommandParserInterface, f: impl FnOnce(&Self) -> R) -> R {
        ::av_res::res_command_parser::with_state_face::<EffectsParser, R>(parser, f)
    }
}

/// The parser's concrete face (what `State()` names), keyed by its CLSID (0xa956ad14, the
/// COM class of EffectsParser).
impl framework::object::InterfaceId for EffectsParser {
    const IID: u32 = 0xa956_ad14;
}
framework::role_slot!(EffectsParser);

/// Builds a default record: empty name, zero flags and counter, identity matrix, zero translation, scale 1.0, LOD fields 0, 0, 1 and 16, emit and size scales 1.0, select group 0, probability 0, and index -1.
pub fn new_description_rec() -> DescriptionRec {
    let mut r = DescriptionRec::default();
    r.transform.rot.rows[0].x = 1.0;
    r.transform.rot.rows[1].y = 1.0;
    r.transform.rot.rows[2].z = 1.0;
    r.transform.trans_scale = [K_ZERO, K_ZERO, K_ZERO, 1.0];
    r.word_62 = 1;
    r.word_64 = 16;
    r.floats_68 = [1.0; 4];
    r.int_7c = -1;
    r
}

/// Rotates each row of the matrix about the X axis in place, using sine `s` and cosine `c`: the (y, z) pair becomes (s·z + c·y, z·c − y·s).
fn rotate_x(t: &mut Transform, s: f32, c: f32) {
    for r in &mut t.rot.rows {
        let (y, z) = (r.y, r.z);
        r.y = addss(mulss(s, z), mulss(c, y));
        r.z = subss(mulss(z, c), mulss(y, s));
    }
    t.flags |= 4;
    t.generation = t.generation.wrapping_add(1);
}

/// About Y: each row's (x, z) becomes (c·x - s·z, z·c + x·s).
fn rotate_y(t: &mut Transform, s: f32, c: f32) {
    for r in &mut t.rot.rows {
        let (x, z) = (r.x, r.z);
        r.x = subss(mulss(c, x), mulss(s, z));
        r.z = addss(mulss(z, c), mulss(x, s));
    }
    t.flags |= 4;
    t.generation = t.generation.wrapping_add(1);
}

/// About Z: each row's (x, y) becomes (s·y + c·x, y·c - x·s).
fn rotate_z(t: &mut Transform, s: f32, c: f32) {
    for r in &mut t.rot.rows {
        let (x, y) = (r.x, r.y);
        r.x = addss(mulss(s, y), mulss(c, x));
        r.y = subss(mulss(y, c), mulss(x, s));
    }
    t.flags |= 4;
    t.generation = t.generation.wrapping_add(1);
}

/// The inlined "Not in ... block" check: `name.size() == 0 && name.compare("") == 0`.
fn require_block(name: &RefCell<String>, what: &str) -> Result<(), ParseError> {
    if name.borrow().is_empty() {
        return Err(ParseError::new(what));
    }
    Ok(())
}

/// The inlined "Expecting ':'" check: `args[i].size() == 1 && args[i].compare(":") == 0`.
fn require_colon(token: &EngineString) -> Result<(), ParseError> {
    if token.as_str() == ":" {
        return Ok(());
    }
    Err(ParseError::new("Expecting ':'"))
}

/// The first non-switch argument (`sVa[0]` after FindNonSwitchIndices(&sVa, args, 1)). The
/// original keeps `sVa` as a file static that every call clears first: a local is the same.
fn first_argument(args: &[EngineString]) -> Result<String, ParseError> {
    let mut sva = Vec::new();
    find_non_switch_indices(&mut sva, args, 1)?;
    Ok(args[sva[0].wrap::<usize>()].as_str().to_owned())
}

/// The inlined push of an empty event record used by the group commands (flags 0, empty name,
/// 0.0 for f20, and the sfx id set to all ones). Returns nothing; the caller edits the last record.
fn push_event(parser: &EffectsParser, flags: u32, name: &str) {
    let mut events = parser.events.borrow_mut();
    events.push(EventRec { id: 0, name: String::new(), float_20: 0.0, sfx_id: 0xffff_ffff });
    let last = events.last_mut().expect("just pushed");
    last.id |= flags;
    last.name = name.to_owned();
}

/// Builds a block command with its cBlockCommand part (`me` for `StartBlock`).
macro_rules! block_command {
    ($(#[$m:meta])* $name:ident) => {
        $(#[$m])*
        pub struct $name {
            block: BlockCommand,
        }

        impl $name {
            pub fn new() -> Rc<Self> {
                Rc::new_cyclic(|me: &Weak<Self>| {
                    let me: Weak<dyn SimpleCommand> = me.clone();
                    Self { block: BlockCommand::new(me) }
                })
            }
        }
    };
}

/// Declares a plain command (8 bytes, vptr only).
macro_rules! simple_command {
    ($(#[$m:meta])* $name:ident) => {
        $(#[$m])*
        pub struct $name;

        impl $name {
            pub fn new() -> Rc<Self> {
                Rc::new(Self)
            }
        }
    };
}

// ---- group commands --------------------------------------------------------------------------

simple_command!(
    /// Group shake command; no cleanup beyond the drop.
    GroupShakeCommand
);

impl SimpleCommandT for GroupShakeCommand {
    type Parser = EffectsParser;

    /// Inside an effects block, the first argument must name a known shake when a collection is present. Pushes an event with flag 1 and that name, plus flag 2 unless `-noEpicentre` or `-noEpicenter` is given.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        require_block(&parser.effect_name, "Not in effects block")?;
        let name = first_argument(args)?;
        if let Some(c) = parser.collection()
            && !c.get_shake_description(&name, None)
        {
            return Err(ParseError::new(format!("unknown shake definition: {name}")));
        }
        push_event(parser, 1, &name);
        let mut sva = Vec::new();
        if find_switch_argument_indices(&mut sva, args, "noEpicentre", 0)? {
            return Ok(());
        }
        if find_switch_argument_indices(&mut sva, args, "noEpicenter", 0)? {
            return Ok(());
        }
        parser.events.borrow_mut().last_mut().expect("pushed above").id |= 2;
        Ok(())
    }
}

simple_command!(
    /// Dropping this command needs no custom cleanup.
    GroupTintCommand
);

impl SimpleCommandT for GroupTintCommand {
    type Parser = EffectsParser;

    /// In an effects block, when a collection is present, the first argument must be a known light; it is looked up as a light description with no output.
    /// Pushes an event with flag 8 and that name.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        require_block(&parser.effect_name, "Not in effects block")?;
        let name = first_argument(args)?;
        if let Some(c) = parser.collection()
            && !c.get_light_description(&name, None)
        {
            return Err(ParseError::new(format!("unknown light definition: {name}")));
        }
        push_event(parser, 8, &name);
        Ok(())
    }
}

simple_command!(
    /// Dropping this command needs no custom cleanup.
    GroupChainCommand
);

impl SimpleCommandT for GroupChainCommand {
    type Parser = EffectsParser;

    /// In an effects block, the first argument becomes the chained effect.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        require_block(&parser.effect_name, "Not in effects block")?;
        *parser.chain.borrow_mut() = first_argument(args)?;
        Ok(())
    }
}

block_command!(
    /// Dropping this command also tears down the block-command base.
    GroupSelectCommand
);

impl SimpleCommandT for GroupSelectCommand {
    type Parser = EffectsParser;

    /// In an effects block, starts a new selection group: the group counter is incremented and stored as a 32-bit value.
    /// The block begins at the current description count, then the block is started.
    fn parse_t(&self, _args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        require_block(&parser.effect_name, "Not in effects block")?;
        let group = parser.select_counter().wrapping_add(1);
        parser.set_select_counter(group);
        parser.set_select_group(group);
        parser.set_select_start(parser.descriptions.borrow().len().trunc::<u32>());
        self.block.start_block(parser.as_command_parser());
        Ok(())
    }

    fn block(&self) -> Option<&BlockCommand> {
        Some(&self.block)
    }

    /// Clears the group id (stored as a 32-bit zero).
    /// Over the block's descriptions, counts the nonzero weights and the zero weights (a count, not a sum).
    /// Each zero-weight description gets (`0x1_0000` - nonzero) / zero added to its weight, and the total is updated to match.
    /// The last description of the whole vector gets 0xffff - total added, wrapping at 16 bits.
    /// With no description in the block the total is 0.
    fn end_block_t(&self, parser: &EffectsParser) -> Result<(), ParseError> {
        parser.set_select_group(0);
        let start = parser.select_start() as usize;
        let mut recs = parser.descriptions.borrow_mut();
        let mut total: u32 = 0;
        if recs.len() > start {
            let mut zero: u32 = 0;
            for r in &recs[start..] {
                if r.word_7a != 0 {
                    total = total.wrapping_add(1);
                } else {
                    zero = zero.wrapping_add(1);
                }
            }
            if let Some(share) = 0x10000u32.wrapping_sub(total).checked_div(zero) {
                for r in &mut recs[start..] {
                    if r.word_7a == 0 {
                        r.word_7a = share.trunc::<u16>();
                        total = total.wrapping_add(share);
                    }
                }
            }
        }
        if let Some(last) = recs.last_mut() {
            last.word_7a = last.word_7a.wrapping_add((0xffffu32.wrapping_sub(total)).trunc::<u16>());
        }
        Ok(())
    }
}

block_command!(
    /// Dropping this command also tears down the block-command base.
    GroupSystemSequenceCommand
);

impl SimpleCommandT for GroupSystemSequenceCommand {
    type Parser = EffectsParser;

    /// In an effects block, sets the sequence flag to 1, then starts the block.
    fn parse_t(&self, _args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        require_block(&parser.effect_name, "Not in effects block")?;
        parser.set_system_sequence(true);
        self.block.start_block(parser.as_command_parser());
        Ok(())
    }

    fn block(&self) -> Option<&BlockCommand> {
        Some(&self.block)
    }

    /// Clears the sequence flag.
    fn end_block_t(&self, parser: &EffectsParser) -> Result<(), ParseError> {
        parser.set_system_sequence(false);
        Ok(())
    }
}

// ---- particles -------------------------------------------------------------------------------

simple_command!(
    /// Dropping this command needs no custom cleanup.
    ParticleEffectBaseCommand
);

impl SimpleCommandT for ParticleEffectBaseCommand {
    type Parser = EffectsParser;

    /// In a particles block, the first argument becomes the description's base effect.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        require_block(&parser.particles_name, "Not in particles block")?;
        parser.particles.borrow_mut().base.string_1d0 = first_argument(args)?.into_bytes();
        Ok(())
    }
}

// R2-O2-02c: the particles block (cParticleEffectCommand) and the subcommands color, alpha,
// aspect, emit, align and collide. The other subcommands of RegisterCommands follow.

block_command!(
    /// Dropping this command also tears down the block-command base.
    ParticleEffectCommand
);

impl SimpleCommandT for ParticleEffectCommand {
    type Parser = EffectsParser;

    /// Syntax is `name [: base]`.
    /// The name opens the block, and the description is reset to a fresh one.
    /// A third argument must be ':'; a fourth is taken from the collection's particle description when there is one.
    /// The last tractor point's float field is stored (0 when there are no tractor points), the scale value is set to 1.0, and the block is started.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        if args.len() <= 1 {
            return Err(ParseError::new("No name specified!"));
        }
        *parser.particles_name.borrow_mut() = args[1].as_str().to_owned();
        parser.particles.borrow_mut().assign(&ParticlesDescription::new());
        if args.len() >= 3 {
            require_colon(&args[2])?;
        }
        if args.len() >= 4
            && let Some(c) = parser.collection()
        {
            let base = args[3].as_str();
            let mut d = parser.particles.borrow_mut();
            let out = &mut *d;
            if !c.get_particle_description(base, Some(out)) {
                return Err(ParseError::new(format!("Unknown particle definition: {base}")));
            }
        }
        let last = parser.particles.borrow().base.tractor_points.last().map_or(0.0, |t| t.scale);
        parser.set_tractor_time(last);
        parser.set_tractor_time_scale(1.0);
        self.block.start_block(parser.as_command_parser());
        Ok(())
    }

    /// Registers a command for each name, in this order: zoom, color, alpha, size, aspect, rotate, source, emit, force, warp, randomWalk, stretch, life, rate, inject, maintain, texture, model, align, collide, terrainRepel, effectBase, timedEffect.
    /// color255, colour and colour255 use the particle color command, and alpha255 uses the particle alpha command.
    fn register_commands(&self) {
        register(&self.block, "zoom", ParticleZoomCommand::new());
        register(&self.block, "color", ParticleColorCommand::new());
        register(&self.block, "alpha", ParticleAlphaCommand::new());
        register(&self.block, "size", ParticleSizeCommand::new());
        register(&self.block, "aspect", ParticleAspectCommand::new());
        register(&self.block, "rotate", ParticleRotateCommand::new());
        register(&self.block, "source", ParticleSourceCommand::new());
        register(&self.block, "emit", ParticleEmitCommand::new());
        register(&self.block, "force", ParticleForceCommand::new());
        register(&self.block, "warp", ParticleWarpCommand::new());
        register(&self.block, "randomWalk", ParticleRandomWalkCommand::new());
        register(&self.block, "stretch", ParticleStretchCommand::new());
        register(&self.block, "life", ParticleLifeCommand::new());
        register(&self.block, "rate", ParticleRateCommand::new());
        register(&self.block, "inject", ParticleInjectCommand::new());
        register(&self.block, "maintain", ParticleMaintainCommand::new());
        register(&self.block, "texture", ParticleTextureCommand::new());
        register(&self.block, "model", ParticleModelCommand::new());
        register(&self.block, "align", ParticleAlignmentCommand::new());
        register(&self.block, "collide", ParticleCollisionCommand::new());
        register(&self.block, "terrainRepel", ParticleTerrainRepelCommand::new());
        register(&self.block, "effectBase", ParticleEffectBaseCommand::new());
        register(&self.block, "timedEffect", ParticleTimedEffectCommand::new());
        register(&self.block, "color255", ParticleColorCommand::new());
        register(&self.block, "colour", ParticleColorCommand::new());
        register(&self.block, "colour255", ParticleColorCommand::new());
        register(&self.block, "alpha255", ParticleAlphaCommand::new());
    }

    fn block(&self) -> Option<&BlockCommand> {
        Some(&self.block)
    }

    /// With a collection, adds the particle description under the name and description.
    /// Then clears the name.
    fn end_block_t(&self, parser: &EffectsParser) -> Result<(), ParseError> {
        if let Some(c) = parser.collection() {
            let name = parser.particles_name.borrow().clone();
            let d = parser.particles.borrow();
            let desc = &*d;
            c.add_particle_description(&name, desc);
        }
        parser.particles_name.borrow_mut().clear();
        Ok(())
    }
}

simple_command!(
    /// Dropping this command needs no custom cleanup.
    ParticleZoomCommand
);

impl SimpleCommandT for ParticleZoomCommand {
    type Parser = EffectsParser;

    /// With more than one argument, parses args[1] as an unsigned integer and discards the result.
    /// Otherwise reports "Not enough arguments".
    fn parse_t(&self, args: &mut Vec<EngineString>, _parser: &EffectsParser) -> Result<(), ParseError> {
        if args.len() > 1 {
            parse_uint(&args[1])?;
            return Ok(());
        }
        Err(ParseError::new("Not enough arguments"))
    }
}

/// The inlined range check of the warp switches: `!(x < 0) && !(x > 1)` (NaN passes), else
/// "argument out of range: expecting [%g..%g], got %g" with 0, 1 and x.
fn unit_range(v: f32) -> Result<f32, ParseError> {
    if !(v < 0.0) && !(v > 1.0) {
        return Ok(v);
    }
    Err(ParseError::new(format!("argument out of range: expecting [0..1], got {}", c_g(f64::from(v)))))
}

/// `__sincosf_stret` (the original's one call for both): the `x86_64` libm the original binds, emulated bit for bit in `framework::x86_libm`.
use framework::x86_libm::sincosf;

simple_command!(
    /// Dropping this command needs no custom cleanup.
    ParticleWarpCommand
);

impl SimpleCommandT for ParticleWarpCommand {
    type Parser = EffectsParser;

    /// Applies to the particles description:
    /// - `-screw x`: stores x scaled by 0.02.
    /// - `-wiggle a b c t` (4 arguments): t must lie in [0, 1], otherwise it is a range error. Otherwise pushes a wiggle {b, (0, a, 0), (cos(2πt)·c, 0, -(c·sin(2πt)))} onto the wiggle list.
    /// - `-wiggleDir a v [w]` (2 arguments): pushes a wiggle {a, w or 0, v}.
    /// - `-wiggleVerts`: sets bit 1 of the flags byte.
    /// - `-uv a v2`: stores a and v2 as the UV values and sets bit 1 of the flags byte.
    /// - `-alpha v t..` (2 arguments): the three components are set to v times the inverse length of the vector, with no zero check. The alpha list is emptied and each t in [0, 1] is pushed, then bit 1 of the flags byte is set.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        if find_switch_argument_indices(&mut sva, args, "screw", 1)? {
            let v = parse_float(&args[sva[0].wrap::<usize>()])?;
            parser.particles.borrow_mut().base.float_15c = (f64::from(v) * 0.02).to_f32_lossy();
        }
        if find_switch_argument_indices(&mut sva, args, "wiggle", 4)? {
            let a = parse_float(&args[sva[0].wrap::<usize>()])?;
            let b = parse_float(&args[sva[1].wrap::<usize>()])?;
            let c = parse_float(&args[sva[2].wrap::<usize>()])?;
            let t = unit_range(parse_float(&args[sva[3].wrap::<usize>()])?)?;
            let (sin, cos) = sincosf(mulss(t, 6.283_185_5));
            let w = Wiggle {
                value_0: b,
                vector_4: Vector3 { x: 0.0, y: a, z: 0.0 },
                vector_10: Vector3 { x: mulss(cos, c), y: 0.0, z: -mulss(c, sin) },
            };
            parser.particles.borrow_mut().base.wiggles.push(w);
        }
        if find_switch_argument_indices(&mut sva, args, "wiggleDir", 2)? {
            let a = parse_float(&args[sva[0].wrap::<usize>()])?;
            let v = parse_vector3(&args[sva[1].wrap::<usize>()])?;
            let w = if sva.len() >= 3 { parse_vector3(&args[sva[2].wrap::<usize>()])? } else { Vector3::default() };
            parser.particles.borrow_mut().base.wiggles.push(Wiggle { value_0: a, vector_4: w, vector_10: v });
        }
        if find_switch_argument_indices(&mut sva, args, "wiggleVerts", 0)? {
            parser.particles.borrow_mut().base.qword_10 |= 0x100;
        }
        if find_switch_argument_indices(&mut sva, args, "uv", 1)? {
            let a = parse_float(&args[sva[0].wrap::<usize>()])?;
            parser.particles.borrow_mut().base.float_178 = a;
            let v = parse_vector2(&args[sva[1].wrap::<usize>()])?;
            let mut d = parser.particles.borrow_mut();
            d.base.float_17c = v.x;
            d.base.float_180 = v.y;
            d.base.qword_10 |= 0x100;
        }
        if !find_switch_argument_indices(&mut sva, args, "alpha", 2)? {
            return Ok(());
        }
        let v = parse_vector3(&args[sva[0].wrap::<usize>()])?;
        let len2 = addss(mulss(v.z, v.z), addss(mulss(v.y, v.y), mulss(v.x, v.x)));
        let inv = divss(K_ONE, len2.sqrt());
        {
            let mut d = parser.particles.borrow_mut();
            d.base.float_184 = mulss(v.x, inv);
            d.base.float_188 = mulss(v.y, inv);
            d.base.float_18c = mulss(inv, v.z);
            d.base.floats_190.clear();
        }
        for &i in &sva[1..] {
            let t = unit_range(parse_float(&args[i.wrap::<usize>()])?)?;
            parser.particles.borrow_mut().base.floats_190.push(t);
        }
        parser.particles.borrow_mut().base.qword_10 |= 0x100;
        Ok(())
    }
}

simple_command!(
    /// Dropping this command needs no custom cleanup.
    ParticleTextureCommand
);

impl ParticleTextureCommand {
    /// Parse body; draw options are parsed by the shared draw-option parser.
    pub fn parse_with(
        &self,
        args: &mut Vec<EngineString>,
        parser: &EffectsParser,
        draw: impl FnOnce(&mut Vec<EngineString>, &EffectsParser) -> Result<(), ParseError>,
    ) -> Result<(), ParseError> {
        draw(args, parser)?;
        let mut sva = Vec::new();
        if find_switch_argument_indices(&mut sva, args, "vflip", 0)? {
            parser.particles.borrow_mut().base.qword_0 |= 0x4000_0000;
        }
        if find_switch_argument_indices(&mut sva, args, "hflip", 0)? {
            parser.particles.borrow_mut().base.qword_0 |= 0x2000_0000;
        }
        let min = i32::from(parser.particles.borrow().base.dword_128 == 0);
        if find_non_switch_indices(&mut sva, args, min)? <= 0 {
            return Ok(());
        }
        let name = lower(&args[sva[0].wrap::<usize>()]);
        let id = parser.textures.borrow().get(&name).copied();
        match id {
            Some(id) => {
                parser.particles.borrow_mut().base.dword_128 = id;
                Ok(())
            }
            None => Err(ParseError::new(format!("No such texture: '{}'", args[sva[0].wrap::<usize>()].as_str()))),
        }
    }
}

impl SimpleCommandT for ParticleTextureCommand {
    type Parser = EffectsParser;

    /// Parses draw options into the description.
    /// -vflip sets flag 0x40 on the flags byte, and -hflip sets 0x20.
    /// Then finds the non-switch indices, with a minimum that depends on whether the texture index is still zero.
    /// With a name, its lowercase form is looked up in the texture map to set the texture index; if it is missing, reports "No such texture: '%s'".
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        self.parse_with(args, parser, |a, p| parse_draw_options(a, &mut p.particles.borrow_mut()))
    }
}

simple_command!(
    /// Dropping this command needs no custom cleanup.
    ParticleTerrainRepelCommand
);

impl SimpleCommandT for ParticleTerrainRepelCommand {
    type Parser = EffectsParser;

    /// Sets bit 4 of the flags byte first, then finds the non-switch indices (2).
    /// Stores the two float values, then the -scout value, -vertical value and -killHeight value into their fields.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        parser.particles.borrow_mut().base.qword_0 |= 0x400;
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 2)?;
        let a = parse_float(&args[sva[0].wrap::<usize>()])?;
        parser.particles.borrow_mut().base.floats_1a8[1] = a;
        let b = parse_float(&args[sva[1].wrap::<usize>()])?;
        parser.particles.borrow_mut().base.floats_1a8[2] = b;
        if find_switch_argument_indices(&mut sva, args, "scout", 1)? {
            let v = parse_float(&args[sva[0].wrap::<usize>()])?;
            parser.particles.borrow_mut().base.floats_1a8[3] = v;
        }
        if find_switch_argument_indices(&mut sva, args, "vertical", 1)? {
            let v = parse_float(&args[sva[0].wrap::<usize>()])?;
            parser.particles.borrow_mut().base.floats_1a8[4] = v;
        }
        if find_switch_argument_indices(&mut sva, args, "killHeight", 1)? {
            let v = parse_float(&args[sva[0].wrap::<usize>()])?;
            parser.particles.borrow_mut().base.float_1bc = v;
        }
        Ok(())
    }
}

simple_command!(
    /// Dropping this command needs no custom cleanup.
    ParticleTimedEffectCommand
);

impl SimpleCommandT for ParticleTimedEffectCommand {
    type Parser = EffectsParser;

    /// Sets bit 0x80 on the flags byte, then finds the non-switch indices (2).
    /// Inserts a timed effect {name, time} before the first existing entry with a strictly greater time, or appends it if there is none.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        parser.particles.borrow_mut().base.qword_0 |= 0x8000_0000;
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 2)?;
        let name = args[sva[0].wrap::<usize>()].as_str().as_bytes().to_vec();
        let t = parse_float(&args[sva[1].wrap::<usize>()])?;
        let mut p = parser.particles.borrow_mut();
        let v = &mut p.base.timed_effects;
        let at = v.iter().position(|e| e.time > t).unwrap_or(v.len());
        v.insert(at, crate::particles_description::TimedEffect { name, time: t });
        Ok(())
    }
}

simple_command!(
    /// Dropping this command needs no custom cleanup.
    ParticleForceCommand
);

// R2-O2-02d: ParticleForceCommand::Parse and the other subcommands are after collide.

/// The x86 result of an SSE operation: a NaN produced from non-NaN operands (0 * inf, inf - inf)
/// is the x86 default NaN 0xffc00000; arm64 gives 0x7fc00000.
fn sse(r: f32, a: f32, b: f32) -> f32 {
    if r.is_nan() && !a.is_nan() && !b.is_nan() {
        return f32::from_bits(0xffc0_0000);
    }
    r
}

fn mulss(a: f32, b: f32) -> f32 {
    sse(a * b, a, b)
}

fn addss(a: f32, b: f32) -> f32 {
    sse(a + b, a, b)
}

fn subss(a: f32, b: f32) -> f32 {
    sse(a - b, a, b)
}

fn divss(a: f32, b: f32) -> f32 {
    sse(a / b, a, b)
}

/// Constant 1.0, used as a scale factor.
const K_ONE: f32 = 1.0;
/// Constant 0.0.
const K_ZERO: f32 = 0.0;

/// The inlined "-name x" range check: x outside [0, 1] (`!(x < 0) && !(x > 1)`, NaN passes) is
/// "argument out of range: expecting [%g..%g], got %g" with 0, 1 and x.
fn parse_unit_switch(args: &mut [EngineString], name: &str) -> Result<Option<f32>, ParseError> {
    let mut sva = Vec::new();
    if !find_switch_argument_indices(&mut sva, args, name, 1)? {
        return Ok(None);
    }
    let v = parse_float(&args[sva[0].wrap::<usize>()])?;
    if !(v < 0.0) && !(v > 1.0) {
        return Ok(Some(v));
    }
    Err(ParseError::new(format!("argument out of range: expecting [0..1], got {}", c_g(f64::from(v)))))
}

simple_command!(
    /// Dropping this command needs no custom cleanup.
    ParticleColorCommand
);

impl SimpleCommandT for ParticleColorCommand {
    type Parser = EffectsParser;

    /// The colors replace the description's main color list.
    /// "-vary r g b" (each component in [0, 1]) sets the color variation values.
    /// color255 and colour255 scale the colors by 1/255.
    /// No block check.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 1)?;
        parser.particles.borrow_mut().base.vectors_b0.clear();
        for &i in &sva {
            let c = parse_color(&args[i.wrap::<usize>()])?;
            parser.particles.borrow_mut().base.vectors_b0.push(Vector3 { x: c[0], y: c[1], z: c[2] });
        }
        if find_switch_argument_indices(&mut sva, args, "vary", 1)? {
            let v = parse_vector3(&args[sva[0].wrap::<usize>()])?;
            let ok = |x: f32| !(x < 0.0) && !(x > 1.0);
            if !(ok(v.x) && ok(v.y) && ok(v.z)) {
                return Err(ParseError::new(format!(
                    "argument out of range: expecting components [0..1], got [{} {} {}]",
                    c_g(f64::from(v.x)),
                    c_g(f64::from(v.y)),
                    c_g(f64::from(v.z))
                )));
            }
            let mut d = parser.particles.borrow_mut();
            d.base.float_88 = v.x;
            d.base.float_8c = v.y;
            d.base.float_90 = v.z;
        }
        if ends_255(args) {
            for v in &mut parser.particles.borrow_mut().base.vectors_b0 {
                v.x *= K_INV_255;
                v.y *= K_INV_255;
                v.z *= K_INV_255;
            }
        }
        Ok(())
    }
}

simple_command!(
    /// Dropping this command needs no custom cleanup.
    ParticleAlphaCommand
);

impl SimpleCommandT for ParticleAlphaCommand {
    type Parser = EffectsParser;

    /// The floats replace the alpha list; "-vary" sets the alpha variation.
    /// alpha255 scales the floats by 1/255.
    /// No block check.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut v = std::mem::take(&mut parser.particles.borrow_mut().base.floats_c8);
        let r = parse_float_list(args, &mut v);
        parser.particles.borrow_mut().base.floats_c8 = v;
        r?;
        if let Some(x) = parse_vary(args)? {
            parser.particles.borrow_mut().base.float_84 = x;
        }
        if ends_255(args) {
            for a in &mut parser.particles.borrow_mut().base.floats_c8 {
                *a *= K_INV_255;
            }
        }
        Ok(())
    }
}

simple_command!(
    /// Dropping this command needs no custom cleanup.
    ParticleAspectCommand
);

impl SimpleCommandT for ParticleAspectCommand {
    type Parser = EffectsParser;

    /// The floats replace the aspect list; "-vary" sets the aspect variation.
    /// No block check.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut v = std::mem::take(&mut parser.particles.borrow_mut().base.floats_f8);
        let r = parse_float_list(args, &mut v);
        parser.particles.borrow_mut().base.floats_f8 = v;
        r?;
        if let Some(x) = parse_vary(args)? {
            parser.particles.borrow_mut().base.float_78 = x;
        }
        Ok(())
    }
}

simple_command!(
    /// Dropping this command needs no custom cleanup.
    ParticleEmitCommand
);

/// `args[sva[i]]` as a float.
fn float_at(args: &[EngineString], sva: &[i32], i: usize) -> Result<f32, ParseError> {
    parse_float(&args[sva[i].wrap::<usize>()])
}

impl SimpleCommandT for ParticleEmitCommand {
    type Parser = EffectsParser;

    /// Applies to the particle description.
    /// - `-inject n`: the rate list is resized to one entry set to n, and flag 2 is set. Otherwise `-rate r...` replaces the rate list.
    /// - `-loop t [n]`: sets the loop time to t and the count to the parsed n.
    /// - `-single [t]`: sets the time to t, or 0.001 by default, and the count to 1.
    /// - Flags: -sustain and -scale set flag 8, -areaScale sets 0x10, -volumeScale sets 0x20 on the second flags byte, and -base sets 0x20 on the first flags byte.
    /// - `-delay a [b]`: sets the two delay values from a and b.
    /// - `-trigger`/`-retrigger a [b]`: sets the two trigger values, with b defaulting to a.
    /// - `-velocity v [s [spread]]`: v is normalised by its length with no zero check, so a zero vector gives NaN. The box runs from v-spread to v+spread, and the speed range is (1-spread)*s to (spread+1)*s, with s defaulting to 1 and spread to 0.
    /// - `-speed s [d]`: speed range is s-d to s+d.
    /// - `-dir v [d | "dx dy dz"]`: v is normalised when its length squared is above 0, and the box runs from v-d to v+d.
    /// - `-vel v`: v is normalised when its length squared is above 0, the box is v itself, and the speed is its length (0 otherwise).
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        if find_switch_argument_indices(&mut sva, args, "inject", 1)? {
            parser.particles.borrow_mut().base.floats_98.resize(1, 0.0);
            let v = float_at(args, &sva, 0)?;
            let mut d = parser.particles.borrow_mut();
            d.base.floats_98[0] = v;
            d.base.qword_0 |= 2;
        } else if find_switch_argument_indices(&mut sva, args, "rate", 1)? {
            parser.particles.borrow_mut().base.floats_98.clear();
            for &i in &sva {
                let v = parse_float(&args[i.wrap::<usize>()])?;
                parser.particles.borrow_mut().base.floats_98.push(v);
            }
        }
        if find_switch_argument_indices(&mut sva, args, "loop", 1)? {
            let t = float_at(args, &sva, 0)?;
            parser.particles.borrow_mut().base.float_20 = t;
            if sva.len() >= 2 {
                let n = parse_uint(&args[sva[1].wrap::<usize>()])?;
                parser.particles.borrow_mut().base.dword_24 = n;
            }
        }
        if find_switch_argument_indices(&mut sva, args, "single", 0)? {
            let t = if sva.is_empty() { f32::from_bits(0x3a83_126f) } else { float_at(args, &sva, 0)? };
            let mut d = parser.particles.borrow_mut();
            d.base.float_20 = t;
            d.base.dword_24 = 1;
        }
        if find_switch_argument_indices(&mut sva, args, "sustain", 0)? {
            parser.particles.borrow_mut().base.qword_0 |= 8;
        }
        if find_switch_argument_indices(&mut sva, args, "scale", 0)? {
            parser.particles.borrow_mut().base.qword_0 |= 0x08 << 16;
        }
        if find_switch_argument_indices(&mut sva, args, "areaScale", 0)? {
            parser.particles.borrow_mut().base.qword_0 |= 0x10 << 16;
        }
        if find_switch_argument_indices(&mut sva, args, "volumeScale", 0)? {
            parser.particles.borrow_mut().base.qword_0 |= 0x20 << 16;
        }
        if find_switch_argument_indices(&mut sva, args, "delay", 1)? {
            let a = float_at(args, &sva, 0)?;
            let b = if sva.len() >= 2 { float_at(args, &sva, 1)? } else { a };
            let mut d = parser.particles.borrow_mut();
            d.base.float_2c = a;
            d.base.float_30 = b;
        }
        if find_switch_argument_indices(&mut sva, args, "trigger", 1)?
            || find_switch_argument_indices(&mut sva, args, "retrigger", 1)?
        {
            let a = float_at(args, &sva, 0)?;
            let b = if sva.len() >= 2 { float_at(args, &sva, 1)? } else { a };
            let mut d = parser.particles.borrow_mut();
            d.base.float_34 = a;
            d.base.float_38 = b;
        }
        if find_switch_argument_indices(&mut sva, args, "velocity", 1)? {
            let v = parse_vector3(&args[sva[0].wrap::<usize>()])?;
            let speed = if sva.len() >= 2 { float_at(args, &sva, 1)? } else { 1.0 };
            let spread = if sva.len() >= 3 { float_at(args, &sva, 2)? } else { 0.0 };
            let len2 = addss(mulss(v.z, v.z), addss(mulss(v.y, v.y), mulss(v.x, v.x)));
            let inv = divss(K_ONE, len2.sqrt());
            let (x, y, z) = (mulss(v.x, inv), mulss(v.y, inv), mulss(inv, v.z));
            let mut d = parser.particles.borrow_mut();
            d.base.float_3c = subss(x, spread);
            d.base.float_40 = subss(y, spread);
            d.base.float_44 = subss(z, spread);
            d.base.float_48 = addss(spread, x);
            d.base.float_4c = addss(spread, y);
            d.base.float_50 = addss(spread, z);
            d.base.float_54 = mulss(subss(1.0, spread), speed);
            d.base.float_58 = mulss(addss(spread, 1.0), speed);
        }
        if find_switch_argument_indices(&mut sva, args, "speed", 1)? {
            let s = float_at(args, &sva, 0)?;
            let dv = if sva.len() >= 2 { float_at(args, &sva, 1)? } else { 0.0 };
            let mut d = parser.particles.borrow_mut();
            d.base.float_54 = subss(s, dv);
            d.base.float_58 = addss(s, dv);
        }
        if find_switch_argument_indices(&mut sva, args, "dir", 1)? {
            let mut v = parse_vector3(&args[sva[0].wrap::<usize>()])?;
            let (a, b, c) = if sva.len() >= 2 {
                let mut words = Vec::new();
                split_into_arguments(&mut words, args[sva[1].wrap::<usize>()].as_str())?;
                match words.len() {
                    1 => {
                        let a = parse_float(&words[0])?;
                        (a, a, a)
                    }
                    3 => (parse_float(&words[0])?, parse_float(&words[1])?, parse_float(&words[2])?),
                    _ => return Err(ParseError::new("Expecting float or vector3 for second -dir argument")),
                }
            } else {
                (K_ZERO, K_ZERO, K_ZERO)
            };
            let len2 = addss(mulss(v.z, v.z), addss(mulss(v.x, v.x), mulss(v.y, v.y)));
            if len2 > 0.0 {
                let inv = divss(K_ONE, len2.sqrt());
                v = Vector3 { x: mulss(v.x, inv), y: mulss(v.y, inv), z: mulss(v.z, inv) };
            }
            let mut d = parser.particles.borrow_mut();
            d.base.float_48 = addss(a, v.x);
            d.base.float_4c = addss(b, v.y);
            d.base.float_50 = addss(c, v.z);
            d.base.float_3c = subss(v.x, a);
            d.base.float_40 = subss(v.y, b);
            d.base.float_44 = subss(v.z, c);
        }
        if find_switch_argument_indices(&mut sva, args, "vel", 1)? {
            let mut v = parse_vector3(&args[sva[0].wrap::<usize>()])?;
            let len2 = addss(mulss(v.z, v.z), addss(mulss(v.x, v.x), mulss(v.y, v.y)));
            let len = if len2 > 0.0 {
                let len = len2.sqrt();
                let inv = divss(K_ONE, len);
                v = Vector3 { x: mulss(v.x, inv), y: mulss(v.y, inv), z: mulss(v.z, inv) };
                len
            } else {
                0.0
            };
            let mut d = parser.particles.borrow_mut();
            d.base.float_54 = len;
            d.base.float_58 = len;
            d.base.float_48 = v.x;
            d.base.float_4c = v.y;
            d.base.float_50 = v.z;
            d.base.float_3c = v.x;
            d.base.float_40 = v.y;
            d.base.float_44 = v.z;
        }
        if find_switch_argument_indices(&mut sva, args, "base", 0)? {
            parser.particles.borrow_mut().base.qword_0 |= 0x20;
        }
        Ok(())
    }
}

/// Alignment type names: camera 0, ground 1, dirX 2, dirY 3, dirZ 4, then a NULL terminator.
pub const K_ALIGN_TYPES: &[EnumParseInfo] = &[
    EnumParseInfo { name: Some("camera"), value: 0 },
    EnumParseInfo { name: Some("ground"), value: 1 },
    EnumParseInfo { name: Some("dirX"), value: 2 },
    EnumParseInfo { name: Some("dirY"), value: 3 },
    EnumParseInfo { name: Some("dirZ"), value: 4 },
    EnumParseInfo { name: None, value: 0 },
];

simple_command!(
    /// Dropping this command needs no custom cleanup.
    ParticleAlignmentCommand
);

impl SimpleCommandT for ParticleAlignmentCommand {
    type Parser = EffectsParser;

    /// In a particles block, args[1] is parsed as the alignment enum and stored as a byte in the description.
    /// `-damp x` stores x as the damping value.
    /// `-bank a b` or `-windBank a b` stores a and b as the bank values; `-windBank` also sets the wind flag `0x80`.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        require_block(&parser.particles_name, "Not in particles block")?;
        if args.len() <= 1 {
            return Err(ParseError::new("Not enough arguments"));
        }
        let t = parse_enum(&args[1], K_ALIGN_TYPES, None)?;
        parser.particles.borrow_mut().base.byte_12d = t.trunc::<u8>();
        let mut sva = Vec::new();
        if find_switch_argument_indices(&mut sva, args, "damp", 1)? {
            let v = float_at(args, &sva, 0)?;
            parser.particles.borrow_mut().base.float_214 = v;
        }
        if !find_switch_argument_indices(&mut sva, args, "bank", 2)? {
            if !find_switch_argument_indices(&mut sva, args, "windBank", 2)? {
                return Ok(());
            }
            parser.particles.borrow_mut().base.qword_10 |= 0x80;
        }
        let a = float_at(args, &sva, 0)?;
        parser.particles.borrow_mut().base.float_218 = a;
        let b = float_at(args, &sva, 1)?;
        parser.particles.borrow_mut().base.float_21c = b;
        Ok(())
    }
}

simple_command!(ParticleCollisionCommand);

impl SimpleCommandT for ParticleCollisionCommand {
    type Parser = EffectsParser;

    /// In a particles block, sets the collision flag `0x100`.
    /// `-bounce x` sets the bounce factor to x, or to 0.3 when it is zero.
    /// `-sticky` sets `0x200`; `-killOutsideCity` sets `0x800`.
    /// `-effect x` and `-death x` (x in [0, 1]) both write the same field, so whichever comes last wins. `-deathByWater x` sets the water death value.
    /// `-destroyBuildings` sets the destroy-buildings flag to 1.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        require_block(&parser.particles_name, "Not in particles block")?;
        parser.particles.borrow_mut().base.qword_0 |= 0x100;
        let mut sva = Vec::new();
        if find_switch_argument_indices(&mut sva, args, "bounce", 1)? {
            let v = float_at(args, &sva, 0)?;
            parser.particles.borrow_mut().base.floats_1a8[0] = v;
        } else if parser.particles.borrow().base.floats_1a8[0] == 0.0 {
            parser.particles.borrow_mut().base.floats_1a8[0] = f32::from_bits(0x3e99_999a);
        }
        if find_switch_argument_indices(&mut sva, args, "sticky", 0)? {
            parser.particles.borrow_mut().base.qword_0 |= 0x200;
        }
        if find_switch_argument_indices(&mut sva, args, "killOutsideCity", 0)? {
            parser.particles.borrow_mut().base.qword_0 |= 0x800;
        }
        if find_switch_argument_indices(&mut sva, args, "effect", 0)? {
            // Unlike the original game, "-effect" with no value does not read a stale sVa[0] left
            // over from the last search (the file-static vector keeps the last search's indices);
            // this port reports it.
            if sva.is_empty() {
                return Err(ParseError::new("Expecting at least 1 arguments for -effect"));
            }
            let v = float_at(args, &sva, 0)?;
            parser.particles.borrow_mut().base.float_1c0 = v;
        }
        if let Some(v) = parse_unit_switch(args, "death")? {
            parser.particles.borrow_mut().base.float_1c0 = v;
        }
        if let Some(v) = parse_unit_switch(args, "deathByWater")? {
            parser.particles.borrow_mut().base.float_1c4 = v;
        }
        if find_switch_argument_indices(&mut sva, args, "destroyBuildings", 0)? {
            parser.particles.borrow_mut().base.qword_8 |= 1;
        }
        Ok(())
    }
}

// R2-O2-02d -----------------------------------------------------------------------------------
// The particle subcommands size, rotate, source, force, randomWalk, stretch, life, rate, inject,
// maintain and model. Fields are of the particle description (`particles`) unless noted.

/// Parses the rate-curve options into the particles description.
/// `-loop t [n]` sets the loop time to t and the count to n.
/// `-single [t]` sets the time to t, or 0.001 when omitted, and the count to 1.
/// `-sustain` sets the sustain flag.
/// `-scale`, `-areaScale` and `-volumeScale` set their respective flags.
/// `-delay a [b]` sets the delay to a and the second delay to b (or a if missing).
/// `-trigger a [b]` sets the trigger values; otherwise `-retrigger a [b]` sets the retrigger values.
// Passed as a function item to `parse_with`, whose bound names `&mut Vec`.
#[allow(clippy::ptr_arg)]
pub fn parse_rate_curve_commands(args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
    let mut sva: Vec<i32> = Vec::new();
    let mut p = parser.particles.borrow_mut();
    let d = &mut p.base;
    if find_switch_argument_indices(&mut sva, args, "loop", 1)? {
        d.float_20 = parse_float(&args[sva[0].wrap::<usize>()])?;
        if sva.len() >= 2 {
            d.dword_24 = parse_uint(&args[sva[1].wrap::<usize>()])?;
        }
    }
    if find_switch_argument_indices(&mut sva, args, "single", 0)? {
        d.float_20 =
            if sva.is_empty() { f32::from_bits(0x3a83_126f) } else { parse_float(&args[sva[0].wrap::<usize>()])? };
        d.dword_24 = 1;
    }
    if find_switch_argument_indices(&mut sva, args, "sustain", 0)? {
        d.qword_0 |= 8;
    }
    if find_switch_argument_indices(&mut sva, args, "scale", 0)? {
        d.qword_0 |= 8 << 16;
    }
    if find_switch_argument_indices(&mut sva, args, "areaScale", 0)? {
        d.qword_0 |= 0x10 << 16;
    }
    if find_switch_argument_indices(&mut sva, args, "volumeScale", 0)? {
        d.qword_0 |= 0x20 << 16;
    }
    if find_switch_argument_indices(&mut sva, args, "delay", 1)? {
        let a = parse_float(&args[sva[0].wrap::<usize>()])?;
        let b = if sva.len() >= 2 { parse_float(&args[sva[1].wrap::<usize>()])? } else { a };
        d.float_2c = a;
        d.float_30 = b;
    }
    if !find_switch_argument_indices(&mut sva, args, "trigger", 1)?
        && !find_switch_argument_indices(&mut sva, args, "retrigger", 1)?
    {
        return Ok(());
    }
    let a = parse_float(&args[sva[0].wrap::<usize>()])?;
    let b = if sva.len() >= 2 { parse_float(&args[sva[1].wrap::<usize>()])? } else { a };
    d.float_34 = a;
    d.float_38 = b;
    Ok(())
}

pub const K_PARTICLE_DRAW_TYPES: &[EnumParseInfo] = &[
    EnumParseInfo { name: Some("decal"), value: 0 },
    EnumParseInfo { name: Some("decalInvertDepth"), value: 1 },
    EnumParseInfo { name: Some("decalIgnoreDepth"), value: 2 },
    EnumParseInfo { name: Some("depthDecal"), value: 3 },
    EnumParseInfo { name: Some("depthDecalMasked"), value: 4 },
    EnumParseInfo { name: Some("additive"), value: 5 },
    EnumParseInfo { name: Some("additiveIgnoreDepth"), value: 6 },
    EnumParseInfo { name: Some("modulate"), value: 7 },
    EnumParseInfo { name: None, value: 0 },
];

/// Parses draw options into the particles description.
/// `-draw type` parses the draw type enum.
/// `-light` sets the light flag; `-noCull` sets `0x10`.
/// `-sortOffset f` sets the sort offset.
pub fn parse_draw_options(args: &mut [EngineString], desc: &mut ParticlesDescription) -> Result<(), ParseError> {
    let mut sva: Vec<i32> = Vec::new();
    let d = &mut desc.base;
    if find_switch_argument_indices(&mut sva, args, "draw", 1)? {
        d.byte_12c = parse_enum(&args[sva[0].wrap::<usize>()], K_PARTICLE_DRAW_TYPES, None)?.trunc::<u8>();
    }
    if find_switch_argument_indices(&mut sva, args, "light", 0)? {
        d.qword_0 |= 1;
    }
    if find_switch_argument_indices(&mut sva, args, "noCull", 0)? {
        d.qword_0 |= 0x10;
    }
    if find_switch_argument_indices(&mut sva, args, "sortOffset", 1)? {
        d.float_130 = parse_float(&args[sva[0].wrap::<usize>()])?;
    }
    Ok(())
}

/// The `-name` value of a switch searched with min 0 whose value is read anyway (`sVa[0]`).
/// Unlike the original game, with no value it reads the stale sVa[0] of the previous search (the
/// file-static vector keeps its buffer); this port reports it, as with `-effect`.
fn first_index(sva: &[i32], name: &str) -> Result<usize, ParseError> {
    match sva.first() {
        Some(&i) => Ok(i.wrap::<usize>()),
        None => Err(ParseError::new(format!("Expecting at least 1 arguments for -{name}"))),
    }
}

simple_command!(ParticleSizeCommand);

impl SimpleCommandT for ParticleSizeCommand {
    type Parser = EffectsParser;

    /// The non-switch floats are multiplied by 50.0 and replace the size values.
    /// `-vary x` (x in [0, 1]) sets the size variance.
    /// Does not check that it is inside a particles block.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 1)?;
        parser.particles.borrow_mut().base.floats_e0.clear();
        for &i in &sva {
            let v = parse_float(&args[i.wrap::<usize>()])?;
            parser.particles.borrow_mut().base.floats_e0.push(mulss(v, 50.0));
        }
        if let Some(x) = parse_vary(args)? {
            parser.particles.borrow_mut().base.float_74 = x;
        }
        Ok(())
    }
}

simple_command!(ParticleRotateCommand);

impl SimpleCommandT for ParticleRotateCommand {
    type Parser = EffectsParser;

    /// The non-switch floats replace the rotation values.
    /// `-vary x` (x in [0, 1]) sets the rotation variance; `-offset x` sets the rotation offset.
    /// Does not check that it is inside a particles block.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut v = std::mem::take(&mut parser.particles.borrow_mut().base.floats_110);
        let r = parse_float_list(args, &mut v);
        parser.particles.borrow_mut().base.floats_110 = v;
        r?;
        if let Some(x) = parse_vary(args)? {
            parser.particles.borrow_mut().base.float_7c = x;
        }
        let mut sva = Vec::new();
        if find_switch_argument_indices(&mut sva, args, "offset", 1)? {
            let x = float_at(args, &sva, 0)?;
            parser.particles.borrow_mut().base.float_80 = x;
        }
        Ok(())
    }
}

simple_command!(ParticleSourceCommand);

impl SimpleCommandT for ParticleSourceCommand {
    type Parser = EffectsParser;

    /// The first shape switch found sets the source box, with min and max both set. Without a shape, the box is the same ±1 box.
    /// `-point [c]`: min and max are both c (zero without c).
    /// `-square s [c]`: x and z are c±s; y min is c.y and y max is c.y. Without c the corners are (s, 0, s) and (-s, -0, -s).
    /// `-quad (a b) [c]`: x is c±a, z is c±b, y as for square. Without c the max is (a, 0, b) and the min is (-a, -0, -b).
    /// `-cube s [c]`: c±s on each axis; without c, ±s.
    /// `-box v [c]`: max is v + c and min is c - v; without c, max is v and min is -v.
    /// `-dice x` sets x; the box is zero.
    /// `-model` and `-modelBase`: box from (-1, 0, -1) to (1, 0, 1).
    /// `-city [a [b]]` and `-cityWindySide [a [b]]`: the same box with y from a to b (b = a if missing; 0 to 0 without a).
    /// Flags: `-scaleParticles`, `-pinToTerrain` and `-pinToWater` set their own flags; `-terrainOnly` and `-waterOnly` set the height-mode flag and clear the matching height limit.
    /// `-seaOnly` and `-lakeOnly` set mode flags `0x30000` and `0x50000` and clear the upper height limit.
    /// `-belowHeight h` sets the maximum height; `-aboveHeight h` sets the minimum height; `-heightRange a b` sets both, all with the `0x1_0000` mode flag.
    /// `-killOutsideCity` sets `0x800`; `-resetIncoming` sets `0x200`.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        let unit_box = ([-1.0, 0.0, -1.0], [1.0, 0.0, 1.0]);
        let (min, max): ([f32; 3], [f32; 3]) = if find_switch_argument_indices(&mut sva, args, "point", 0)? {
            if sva.is_empty() {
                ([0.0; 3], [0.0; 3])
            } else {
                let c = parse_vector3(&args[sva[0].wrap::<usize>()])?;
                let p = [addss(c.x, 0.0), addss(c.y, 0.0), addss(0.0, c.z)];
                (p, p)
            }
        } else if find_switch_argument_indices(&mut sva, args, "square", 1)? {
            let s = float_at(args, &sva, 0)?;
            if sva.len() >= 2 {
                let c = parse_vector3(&args[sva[1].wrap::<usize>()])?;
                ([subss(c.x, s), c.y, subss(c.z, s)], [addss(s, c.x), addss(0.0, c.y), addss(s, c.z)])
            } else {
                ([-s, -0.0, -s], [s, 0.0, s])
            }
        } else if find_switch_argument_indices(&mut sva, args, "quad", 1)? {
            let a = parse_vector2(&args[sva[0].wrap::<usize>()])?;
            if sva.len() >= 2 {
                let c = parse_vector3(&args[sva[1].wrap::<usize>()])?;
                ([subss(c.x, a.x), c.y, subss(c.z, a.y)], [addss(a.x, c.x), addss(0.0, c.y), addss(a.y, c.z)])
            } else {
                ([subss(-0.0, a.x), -0.0, subss(-0.0, a.y)], [a.x, 0.0, a.y])
            }
        } else if find_switch_argument_indices(&mut sva, args, "cube", 1)? {
            let s = float_at(args, &sva, 0)?;
            if sva.len() >= 2 {
                let c = parse_vector3(&args[sva[1].wrap::<usize>()])?;
                ([subss(c.x, s), subss(c.y, s), subss(c.z, s)], [addss(s, c.x), addss(s, c.y), addss(s, c.z)])
            } else {
                ([-s; 3], [s; 3])
            }
        } else if find_switch_argument_indices(&mut sva, args, "box", 1)? {
            let a = parse_vector3(&args[sva[0].wrap::<usize>()])?;
            if sva.len() >= 2 {
                let c = parse_vector3(&args[sva[1].wrap::<usize>()])?;
                (
                    [subss(c.x, a.x), subss(c.y, a.y), subss(c.z, a.z)],
                    [addss(a.x, c.x), addss(a.y, c.y), addss(a.z, c.z)],
                )
            } else {
                ([subss(-0.0, a.x), subss(-0.0, a.y), subss(-0.0, a.z)], [a.x, a.y, a.z])
            }
        } else if find_switch_argument_indices(&mut sva, args, "dice", 1)? {
            let x = float_at(args, &sva, 0)?;
            parser.particles.borrow_mut().base.float_278 = x;
            ([K_ZERO; 3], [K_ZERO; 3])
        } else if find_switch_argument_indices(&mut sva, args, "model", 0)? {
            parser.particles.borrow_mut().base.qword_0 |= 0x40;
            unit_box
        } else if find_switch_argument_indices(&mut sva, args, "modelBase", 0)? {
            parser.particles.borrow_mut().base.qword_0 |= 0x80;
            unit_box
        } else {
            let city = if find_switch_argument_indices(&mut sva, args, "city", 0)? {
                parser.particles.borrow_mut().base.qword_0 |= 0x10 << 8;
                true
            } else if find_switch_argument_indices(&mut sva, args, "cityWindySide", 0)? {
                parser.particles.borrow_mut().base.qword_0 |= 0x30 << 8;
                true
            } else {
                false
            };
            let (lo, hi) = if city && !sva.is_empty() {
                let a = float_at(args, &sva, 0)?;
                let b = if sva.len() >= 2 { float_at(args, &sva, 1)? } else { a };
                (a, b)
            } else {
                (0.0, 0.0)
            };
            ([-1.0, lo, -1.0], [1.0, hi, 1.0])
        };
        {
            let mut d = parser.particles.borrow_mut();
            [d.base.float_68, d.base.float_6c, d.base.float_70] = max;
            [d.base.float_5c, d.base.float_60, d.base.float_64] = min;
        }
        let flag = |a: &mut Vec<EngineString>, name: &str, bits: u64| -> Result<bool, ParseError> {
            let mut s = Vec::new();
            let found = find_switch_argument_indices(&mut s, a, name, 0)?;
            if found {
                parser.particles.borrow_mut().base.qword_0 |= bits;
            }
            Ok(found)
        };
        flag(args, "scaleParticles", 0x40 << 16)?;
        flag(args, "pinToTerrain", 0x40 << 8)?;
        flag(args, "pinToWater", 0x80 << 8)?;
        if flag(args, "terrainOnly", 0x1 << 16)? {
            parser.particles.borrow_mut().base.float_1c8 = 0.0;
        }
        if flag(args, "waterOnly", 0x1 << 16)? {
            parser.particles.borrow_mut().base.float_1cc = 0.0;
        }
        if flag(args, "seaOnly", 0x3 << 16)? {
            parser.particles.borrow_mut().base.float_1cc = 0.0;
        }
        if flag(args, "lakeOnly", 0x5 << 16)? {
            parser.particles.borrow_mut().base.float_1cc = 0.0;
        }
        if find_switch_argument_indices(&mut sva, args, "belowHeight", 1)? {
            parser.particles.borrow_mut().base.qword_0 |= 0x1 << 16;
            let h = float_at(args, &sva, 0)?;
            parser.particles.borrow_mut().base.float_1cc = h;
        }
        if find_switch_argument_indices(&mut sva, args, "aboveHeight", 1)? {
            parser.particles.borrow_mut().base.qword_0 |= 0x1 << 16;
            let h = float_at(args, &sva, 0)?;
            parser.particles.borrow_mut().base.float_1c8 = h;
        }
        if find_switch_argument_indices(&mut sva, args, "heightRange", 2)? {
            parser.particles.borrow_mut().base.qword_0 |= 0x1 << 16;
            let a = float_at(args, &sva, 0)?;
            parser.particles.borrow_mut().base.float_1c8 = a;
            let b = float_at(args, &sva, 1)?;
            parser.particles.borrow_mut().base.float_1cc = b;
        }
        flag(args, "killOutsideCity", 0x8 << 8)?;
        if find_switch_argument_indices(&mut sva, args, "resetIncoming", 0)? {
            parser.particles.borrow_mut().base.qword_10 |= 0x2 << 8;
        }
        Ok(())
    }
}

/// Multiplies by 0.5 to get the box centre.
const K_HALF: f32 = 0.5;

/// `-name a b...`: the first value goes to one field, and the rest replace a second field.
fn parse_attractor(args: &[EngineString], sva: &[i32], parser: &EffectsParser) -> Result<(), ParseError> {
    let a = float_at(args, sva, 0)?;
    {
        let mut d = parser.particles.borrow_mut();
        d.base.float_238 = a;
        d.base.floats_220.clear();
    }
    for i in 1..sva.len() {
        let v = float_at(args, sva, i)?;
        parser.particles.borrow_mut().base.floats_220.push(v);
    }
    Ok(())
}

impl SimpleCommandT for ParticleForceCommand {
    type Parser = EffectsParser;

    /// `-reset` zeroes the force and clears the tractor points.
    /// `-gravity g` adds (0, -g, 0) to the force.
    /// `-wind v [s]` normalises v (with no zero check), scales it by s and adds it to the force.
    /// `-global_wind x` sets the global wind; `-screw x` sets the screw to x * 0.02; `-bomb x [v]` sets the bomb values; `-drag x` sets the drag.
    /// `-motherDuck a ...`, `-attractor a ...` and `-alphaAttractor a ...`: a goes to one field and the rest replace the attractor list. `-motherDuck` sets `0x08000000`; `-alphaAttractor` sets `0x04000000` and `0x10`.
    /// Otherwise `-automata n x` is only accepted while the automata list is empty or its count is nonzero. It sets a field to 1, the count to n and the list to [x].
    /// `-tractorRel p v [t]` and `-tractor p v [t]` add a tractor point at p (tractorRel is relative to the last point). With one value v it is a speed toward p from the last point (or the box centre if there is none): the difference is scaled by speed / timeScale / length when length squared is above zero. With more values it is a velocity scaled by 1 / timeScale. timeScale is read at the start.
    /// The point's first time is the current life. With t, the life advances by timeScale * t and the new life becomes the point's second time; otherwise that is 0.
    /// `-tractorResetSpeed x` sets the tractor reset speed.
    /// `-tractorTimeScale s` sets the time scale to s, scales the life and each point's times by s, and scales point velocities by 1 / s.
    /// `-terrainRepel a b [c [d [e]]]` sets five terrain-repel values; the second also sets flag `0x400`.
    /// `-explosion a ...`: a goes to the explosion field and the rest replace the explosion list. `-explosionFront a b` sets the front values.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        if find_switch_argument_indices(&mut sva, args, "reset", 0)? {
            let mut d = parser.particles.borrow_mut();
            d.base.float_138 = 0.0;
            d.base.float_13c = 0.0;
            d.base.float_140 = 0.0;
            d.base.tractor_points.clear();
        }
        if find_switch_argument_indices(&mut sva, args, "gravity", 1)? {
            let g = float_at(args, &sva, 0)?;
            let mut d = parser.particles.borrow_mut();
            d.base.float_138 = addss(d.base.float_138, 0.0);
            d.base.float_13c = subss(d.base.float_13c, g);
            d.base.float_140 = addss(0.0, d.base.float_140);
        }
        if find_switch_argument_indices(&mut sva, args, "wind", 1)? {
            let v = parse_vector3(&args[sva[0].wrap::<usize>()])?;
            let len2 = addss(mulss(v.z, v.z), addss(mulss(v.y, v.y), mulss(v.x, v.x)));
            let inv = divss(K_ONE, len2.sqrt());
            let (mut x, mut y, mut z) = (mulss(v.x, inv), mulss(v.y, inv), mulss(inv, v.z));
            if sva.len() >= 2 {
                let s = float_at(args, &sva, 1)?;
                (x, y, z) = (mulss(x, s), mulss(y, s), mulss(z, s));
            }
            let mut d = parser.particles.borrow_mut();
            d.base.float_138 = addss(x, d.base.float_138);
            d.base.float_13c = addss(y, d.base.float_13c);
            d.base.float_140 = addss(z, d.base.float_140);
        }
        if find_switch_argument_indices(&mut sva, args, "global_wind", 1)? {
            let x = float_at(args, &sva, 0)?;
            parser.particles.borrow_mut().base.float_144 = x;
        }
        if find_switch_argument_indices(&mut sva, args, "screw", 1)? {
            let x = float_at(args, &sva, 0)?;
            parser.particles.borrow_mut().base.float_15c = (f64::from(x) * 0.02).to_f32_lossy();
        }
        if find_switch_argument_indices(&mut sva, args, "bomb", 1)? {
            let x = float_at(args, &sva, 0)?;
            parser.particles.borrow_mut().base.float_148 = x;
            if sva.len() >= 2 {
                let v = parse_vector3(&args[sva[1].wrap::<usize>()])?;
                let mut d = parser.particles.borrow_mut();
                d.base.float_14c = v.x;
                d.base.float_150 = v.y;
                d.base.float_154 = v.z;
            }
        }
        if find_switch_argument_indices(&mut sva, args, "drag", 1)? {
            let x = float_at(args, &sva, 0)?;
            parser.particles.borrow_mut().base.float_158 = x;
        }
        if find_switch_argument_indices(&mut sva, args, "motherDuck", 1)? {
            parse_attractor(args, &sva, parser)?;
            parser.particles.borrow_mut().base.qword_0 |= 0x08 << 24;
        } else if find_switch_argument_indices(&mut sva, args, "attractor", 1)? {
            parse_attractor(args, &sva, parser)?;
        } else if find_switch_argument_indices(&mut sva, args, "alphaAttractor", 1)? {
            parse_attractor(args, &sva, parser)?;
            let mut d = parser.particles.borrow_mut();
            d.base.qword_0 |= 0x04 << 24;
            d.base.qword_10 |= 0x10;
        } else if find_switch_argument_indices(&mut sva, args, "automata", 2)? && {
            let d = parser.particles.borrow();
            d.base.floats_220.is_empty() || d.base.dword_23c != 0
        } {
            parser.particles.borrow_mut().base.float_238 = 1.0;
            let n = parse_uint(&args[sva[0].wrap::<usize>()])?;
            {
                let mut d = parser.particles.borrow_mut();
                d.base.dword_23c = n;
                d.base.floats_220.clear();
            }
            let x = float_at(args, &sva, 1)?;
            parser.particles.borrow_mut().base.floats_220.push(x);
        }
        let rel = find_switch_argument_indices(&mut sva, args, "tractorRel", 2)?;
        if rel || find_switch_argument_indices(&mut sva, args, "tractor", 2)? {
            let ts = parser.tractor_time_scale();
            let p = parse_vector3(&args[sva[0].wrap::<usize>()])?;
            let mut pt = TractorPoint { position: p, ..Default::default() };
            if count_arguments(&args[sva[1].wrap::<usize>()])? == 1 {
                let speed = float_at(args, &sva, 1)?;
                let d = parser.particles.borrow();
                let from = match d.base.tractor_points.last() {
                    Some(last) => last.position,
                    None => Vector3 {
                        x: mulss(addss(d.base.float_68, d.base.float_5c), K_HALF),
                        y: mulss(addss(d.base.float_6c, d.base.float_60), K_HALF),
                        z: mulss(addss(d.base.float_64, d.base.float_70), K_HALF),
                    },
                };
                let v = Vector3 { x: subss(p.x, from.x), y: subss(p.y, from.y), z: subss(p.z, from.z) };
                pt.tangent = v;
                let len2 = addss(mulss(v.z, v.z), addss(mulss(v.y, v.y), mulss(v.x, v.x)));
                if len2 > 0.0 {
                    let f = divss(divss(speed, ts), len2.sqrt());
                    pt.tangent = Vector3 { x: mulss(v.x, f), y: mulss(v.y, f), z: mulss(v.z, f) };
                }
            } else {
                let v = parse_vector3(&args[sva[1].wrap::<usize>()])?;
                let inv = divss(K_ONE, ts);
                pt.tangent = Vector3 { x: mulss(v.x, inv), y: mulss(v.y, inv), z: mulss(inv, v.z) };
            }
            if rel && let Some(last) = parser.particles.borrow().base.tractor_points.last() {
                pt.position = Vector3 {
                    x: addss(last.position.x, pt.position.x),
                    y: addss(last.position.y, pt.position.y),
                    z: addss(last.position.z, pt.position.z),
                };
            }
            pt.unknown_f32_18 = parser.tractor_time();
            if sva.len() >= 3 {
                let t = float_at(args, &sva, 2)?;
                let n = addss(mulss(ts, t), parser.tractor_time());
                parser.set_tractor_time(n);
                pt.scale = n;
            }
            let mut d = parser.particles.borrow_mut();
            d.base.tractor_points.push(pt);
            d.base.qword_0 |= 0x10 << 24;
        }
        if find_switch_argument_indices(&mut sva, args, "tractorResetSpeed", 1)? {
            let x = float_at(args, &sva, 0)?;
            parser.particles.borrow_mut().base.float_258 = x;
        }
        if find_switch_argument_indices(&mut sva, args, "tractorTimeScale", 1)? {
            let s = float_at(args, &sva, 0)?;
            parser.set_tractor_time_scale(s);
            parser.set_tractor_time(mulss(parser.tractor_time(), s));
            let mut d = parser.particles.borrow_mut();
            d.base.float_18 = mulss(d.base.float_18, s);
            d.base.float_1c = mulss(d.base.float_1c, s);
            if !d.base.tractor_points.is_empty() {
                let inv = divss(K_ONE, s);
                for t in &mut d.base.tractor_points {
                    t.tangent.x = mulss(t.tangent.x, inv);
                    t.tangent.y = mulss(t.tangent.y, inv);
                    t.tangent.z = mulss(t.tangent.z, inv);
                    t.unknown_f32_18 = mulss(t.unknown_f32_18, s);
                    t.scale = mulss(t.scale, s);
                }
            }
        }
        if find_switch_argument_indices(&mut sva, args, "terrainRepel", 2)? {
            let a = float_at(args, &sva, 0)?;
            parser.particles.borrow_mut().base.floats_1a8[1] = a;
            let b = float_at(args, &sva, 1)?;
            {
                let mut d = parser.particles.borrow_mut();
                d.base.floats_1a8[2] = b;
                d.base.qword_0 |= 0x04 << 8;
            }
            if sva.len() >= 3 {
                let c = float_at(args, &sva, 2)?;
                parser.particles.borrow_mut().base.floats_1a8[3] = c;
            }
            if sva.len() >= 4 {
                let x = float_at(args, &sva, 3)?;
                parser.particles.borrow_mut().base.floats_1a8[4] = x;
            }
            if sva.len() >= 5 {
                let x = float_at(args, &sva, 4)?;
                parser.particles.borrow_mut().base.float_1bc = x;
            }
        }
        if find_switch_argument_indices(&mut sva, args, "explosion", 2)? {
            let a = float_at(args, &sva, 0)?;
            {
                let mut d = parser.particles.borrow_mut();
                d.base.float_298 = a;
                d.base.floats_2a0.clear();
            }
            for i in 1..sva.len() {
                let v = float_at(args, &sva, i)?;
                parser.particles.borrow_mut().base.floats_2a0.push(v);
            }
        }
        if find_switch_argument_indices(&mut sva, args, "explosionFront", 2)? {
            let a = float_at(args, &sva, 0)?;
            parser.particles.borrow_mut().base.float_2b8 = a;
            let b = float_at(args, &sva, 1)?;
            parser.particles.borrow_mut().base.float_29c = b;
        }
        Ok(())
    }
}

simple_command!(ParticleRandomWalkCommand);

impl SimpleCommandT for ParticleRandomWalkCommand {
    type Parser = EffectsParser;

    /// Sets flag `0x800000` first.
    /// `-delay a [d]` sets the delay range to a-d and a+d; `-strength a [d]` sets the strength range the same way (d defaults to 0).
    /// `-turn a [b]` sets two turn values, each in [0, 1] (b defaults to 0); a is stored before b is checked.
    /// `-wait` sets `0x01000000`; `-preferSea` sets `0x02000000`.
    /// `-preferDir v` sets the preferred direction vector.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        parser.particles.borrow_mut().base.qword_0 |= 0x80 << 16;
        let mut sva = Vec::new();
        let range = |args: &[EngineString], sva: &[i32]| -> Result<(f32, f32), ParseError> {
            let a = float_at(args, sva, 0)?;
            let d = if sva.len() >= 2 { float_at(args, sva, 1)? } else { 0.0 };
            Ok((subss(a, d), addss(a, d)))
        };
        if find_switch_argument_indices(&mut sva, args, "delay", 1)? {
            let (lo, hi) = range(args, &sva)?;
            let mut d = parser.particles.borrow_mut();
            d.base.float_1f0 = lo;
            d.base.float_1f4 = hi;
        }
        if find_switch_argument_indices(&mut sva, args, "strength", 1)? {
            let (lo, hi) = range(args, &sva)?;
            let mut d = parser.particles.borrow_mut();
            d.base.float_1f8 = lo;
            d.base.float_1fc = hi;
        }
        if find_switch_argument_indices(&mut sva, args, "turn", 1)? {
            let out_of_range =
                |v: f32| ParseError::new(format!("argument out of range: expecting [0..1], got {}", c_g(f64::from(v))));
            let a = float_at(args, &sva, 0)?;
            if a < 0.0 || a > 1.0 {
                return Err(out_of_range(a));
            }
            parser.particles.borrow_mut().base.float_200 = a;
            let b = if sva.len() >= 2 {
                let b = float_at(args, &sva, 1)?;
                if b < 0.0 || b > 1.0 {
                    return Err(out_of_range(b));
                }
                b
            } else {
                0.0
            };
            parser.particles.borrow_mut().base.float_204 = b;
        }
        if find_switch_argument_indices(&mut sva, args, "wait", 0)? {
            parser.particles.borrow_mut().base.qword_0 |= 0x01 << 24;
        }
        if find_switch_argument_indices(&mut sva, args, "preferSea", 0)? {
            parser.particles.borrow_mut().base.qword_0 |= 0x02 << 24;
        }
        if find_switch_argument_indices(&mut sva, args, "preferDir", 0)? {
            let v = parse_vector3(&args[first_index(&sva, "preferDir")?])?;
            let mut d = parser.particles.borrow_mut();
            d.base.float_208 = v.x;
            d.base.float_20c = v.y;
            d.base.float_210 = v.z;
        }
        Ok(())
    }
}

simple_command!(ParticleStretchCommand);

impl SimpleCommandT for ParticleStretchCommand {
    type Parser = EffectsParser;

    /// Sets the stretch value from args[1]; reports 'Not enough arguments' if it is missing.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        if args.len() <= 1 {
            return Err(ParseError::new("Not enough arguments"));
        }
        let v = parse_float(&args[1])?;
        parser.particles.borrow_mut().base.float_134 = v;
        Ok(())
    }
}

simple_command!(ParticleLifeCommand);

impl SimpleCommandT for ParticleLifeCommand {
    type Parser = EffectsParser;

    /// `life a [d]` sets the life range to a-d and a+d (d defaults to 0).
    /// `-preroll x` sets the preroll, or a if not given.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 1)?;
        let mut a = float_at(args, &sva, 0)?;
        let d = if sva.len() >= 2 { float_at(args, &sva, 1)? } else { 0.0 };
        {
            let mut p = parser.particles.borrow_mut();
            p.base.float_18 = subss(a, d);
            p.base.float_1c = addss(a, d);
        }
        if find_switch_argument_indices(&mut sva, args, "preroll", 1)? {
            a = float_at(args, &sva, 0)?;
        }
        parser.particles.borrow_mut().base.float_28 = a;
        Ok(())
    }
}

simple_command!(ParticleRateCommand);

impl ParticleRateCommand {
    /// Shared parse body; the rate-curve options are handled by the curve parser.
    pub fn parse_with(
        &self,
        args: &mut Vec<EngineString>,
        parser: &EffectsParser,
        curve: impl FnOnce(&mut Vec<EngineString>, &EffectsParser) -> Result<(), ParseError>,
    ) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        if find_switch_argument_indices(&mut sva, args, "inject", 1)? {
            parser.particles.borrow_mut().base.floats_98.resize(1, 0.0);
            let v = float_at(args, &sva, 0)?;
            let mut d = parser.particles.borrow_mut();
            d.base.floats_98[0] = v;
            d.base.qword_0 |= 2;
        } else if find_non_switch_indices(&mut sva, args, 1)? != 0 {
            parser.particles.borrow_mut().base.floats_98.clear();
            for &i in &sva {
                let v = parse_float(&args[i.wrap::<usize>()])?;
                parser.particles.borrow_mut().base.floats_98.push(v);
            }
        }
        curve(args, parser)
    }
}

impl SimpleCommandT for ParticleRateCommand {
    type Parser = EffectsParser;

    /// `-inject n` sets the rate vector to [n] and sets flag 2; otherwise the non-switch floats replace the rate vector.
    /// Then parses the rate-curve options.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        self.parse_with(args, parser, parse_rate_curve_commands)
    }
}

simple_command!(ParticleInjectCommand);

impl ParticleInjectCommand {
    /// Shared parse body; the rate-curve options are handled by the curve parser.
    pub fn parse_with(
        &self,
        args: &mut Vec<EngineString>,
        parser: &EffectsParser,
        curve: impl FnOnce(&mut Vec<EngineString>, &EffectsParser) -> Result<(), ParseError>,
    ) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 1)?;
        parser.particles.borrow_mut().base.floats_98.resize(1, 0.0);
        let v = float_at(args, &sva, 0)?;
        {
            let mut d = parser.particles.borrow_mut();
            d.base.floats_98[0] = v;
            d.base.qword_0 |= 2;
        }
        curve(args, parser)
    }
}

impl SimpleCommandT for ParticleInjectCommand {
    type Parser = EffectsParser;

    /// Sets the rate vector to [n] and sets flag 2, then parses the rate-curve options.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        self.parse_with(args, parser, parse_rate_curve_commands)
    }
}

simple_command!(ParticleMaintainCommand);

impl SimpleCommandT for ParticleMaintainCommand {
    type Parser = EffectsParser;

    /// Sets the rate vector to [n] and sets flag 4.
    /// `-delay a [b]` sets the delay to a and the second delay to b (b defaults to a).
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 1)?;
        parser.particles.borrow_mut().base.floats_98.resize(1, 0.0);
        let v = float_at(args, &sva, 0)?;
        {
            let mut d = parser.particles.borrow_mut();
            d.base.floats_98[0] = v;
            d.base.qword_0 |= 4;
        }
        if find_switch_argument_indices(&mut sva, args, "delay", 1)? {
            let a = float_at(args, &sva, 0)?;
            let b = if sva.len() >= 2 { float_at(args, &sva, 1)? } else { a };
            let mut d = parser.particles.borrow_mut();
            d.base.float_2c = a;
            d.base.float_30 = b;
        }
        Ok(())
    }
}

simple_command!(ParticleModelCommand);

impl ParticleModelCommand {
    /// Shared parse body; the draw options are handled by the draw parser.
    pub fn parse_with(
        &self,
        args: &mut Vec<EngineString>,
        parser: &EffectsParser,
        draw: impl FnOnce(&mut Vec<EngineString>, &EffectsParser) -> Result<(), ParseError>,
    ) -> Result<(), ParseError> {
        require_block(&parser.particles_name, "Not in particles block")?;
        {
            let mut d = parser.particles.borrow_mut();
            d.base.qword_10 |= 1;
            d.base.byte_12c = 3;
        }
        draw(args, parser)?;
        let mut sva = Vec::new();
        let flag =
            |a: &mut Vec<EngineString>, s: &mut Vec<i32>, name: &str| find_switch_argument_indices(s, a, name, 0);
        if flag(args, &mut sva, "fakePerspective")? {
            parser.particles.borrow_mut().base.qword_10 |= 2;
        }
        if flag(args, &mut sva, "moveEntireSlave")? {
            parser.particles.borrow_mut().base.qword_10 |= 8;
        }
        if flag(args, &mut sva, "slaveApplyAlpha")? || flag(args, &mut sva, "applyAlpha")? {
            parser.particles.borrow_mut().base.qword_10 |= 0x10;
        }
        if find_switch_argument_indices(&mut sva, args, "modelSpeed", 1)? {
            let x = float_at(args, &sva, 0)?;
            let mut d = parser.particles.borrow_mut();
            d.base.float_27c = x;
            d.base.qword_10 |= 0x40;
        }
        if find_switch_argument_indices(&mut sva, args, "modelSpeedStatic", 1)? {
            let x = float_at(args, &sva, 0)?;
            parser.particles.borrow_mut().base.float_27c = x;
        }
        if flag(args, &mut sva, "sustain")? {
            parser.particles.borrow_mut().base.qword_10 |= 0x20;
        }
        if flag(args, &mut sva, "applyLighting")? {
            parser.particles.borrow_mut().base.qword_10 |= 4;
        }
        if flag(args, &mut sva, "noCullFaces")? {
            parser.particles.borrow_mut().base.qword_10 |= 4 << 8;
        }
        if find_non_switch_indices(&mut sva, args, 0)? <= 0 {
            return Ok(());
        }
        let mut ids = Vec::new();
        for &i in &sva {
            let key = lower(&args[i.wrap::<usize>()]);
            let Some(&id) = parser.models.borrow().get(&key) else {
                return Err(ParseError::new(format!("No such model: '{}'", args[i.wrap::<usize>()].as_str())));
            };
            ids.push(id);
        }
        let mut d = parser.particles.borrow_mut();
        if ids.len() == 1 {
            d.base.dword_128 = ids[0];
            d.base.dwords_280.clear();
        } else {
            d.base.dwords_280 = ids;
        }
        Ok(())
    }
}

impl SimpleCommandT for ParticleModelCommand {
    type Parser = EffectsParser;

    /// In a particles block, sets flag 1 and the draw type to 3, then parses the draw options.
    /// Flags: `-fakePerspective` sets 2; `-moveEntireSlave` sets 8; `-slaveApplyAlpha` and `-applyAlpha` set `0x10`; `-modelSpeed x` sets the speed and `0x40`; `-modelSpeedStatic x` sets the speed; `-sustain` sets `0x20`; `-applyLighting` sets 4; `-noCullFaces` sets `0x400`.
    /// Non-switch names are lower-cased and looked up in the model map; a missing name reports 'No such model' with the name. One id sets the model and clears the model list; more replace the list.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        self.parse_with(args, parser, |a, p| parse_draw_options(a, &mut p.particles.borrow_mut()))
    }
}

block_command!(DynamicParticleEffectCommand);

/// `this->block.RegisterCommand(name, new T)`.
fn register<T: SimpleCommand>(block: &BlockCommand, name: &str, command: Rc<T>) {
    block.register_command(name, command);
}

impl SimpleCommandT for DynamicParticleEffectCommand {
    type Parser = EffectsParser;

    /// `name [: base]`. The name opens the block and resets the description. A third argument must be ':'. A fourth is copied from the collection's description with that name, when the collection has one.
    /// Then starts the block.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        if args.len() <= 1 {
            return Err(ParseError::new("No name specified!"));
        }
        *parser.dynamic_name.borrow_mut() = args[1].as_str().to_owned();
        parser.dynamic.borrow_mut().operator_assign(&DynamicParticleDescriptionData::new());
        if args.len() >= 3 {
            require_colon(&args[2])?;
        }
        if args.len() >= 4
            && let Some(c) = parser.collection()
        {
            let base = args[3].as_str();
            let mut d = parser.dynamic.borrow_mut();
            let out = &mut *d;
            if !c.get_dynamic_particle_description(base, Some(out)) {
                return Err(ParseError::new(format!("Unknown particle definition: {base}")));
            }
        }
        self.block.start_block(parser.as_command_parser());
        Ok(())
    }

    /// Registers the sub-commands effectBase, model, mass and friction.
    fn register_commands(&self) {
        register(&self.block, "effectBase", DynamicParticleEffectBaseCommand::new());
        register(&self.block, "model", DynamicParticleModelCommand::new());
        register(&self.block, "mass", DynamicParticleMassCommand::new());
        register(&self.block, "friction", DynamicParticleFrictionCommand::new());
    }

    fn block(&self) -> Option<&BlockCommand> {
        Some(&self.block)
    }

    /// On block end, if there is a collection, adds the description under its name to the collection. Then clears the name.
    fn end_block_t(&self, parser: &EffectsParser) -> Result<(), ParseError> {
        if let Some(c) = parser.collection() {
            let name = parser.dynamic_name.borrow().clone();
            let d = parser.dynamic.borrow();
            let desc = &*d;
            c.add_dynamic_particle_description(&name, desc);
        }
        parser.dynamic_name.borrow_mut().clear();
        Ok(())
    }
}

simple_command!(DynamicParticleEffectBaseCommand);

impl SimpleCommandT for DynamicParticleEffectBaseCommand {
    type Parser = EffectsParser;

    /// In a dynamic particle block, the first argument is stored as the description's string field.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        require_block(&parser.dynamic_name, "Not in dynamic particle block")?;
        parser.dynamic.borrow_mut().string_18 = first_argument(args)?;
        Ok(())
    }
}

simple_command!(DynamicParticleModelCommand);

impl SimpleCommandT for DynamicParticleModelCommand {
    type Parser = EffectsParser;

    /// In a dynamic particle block, each non-switch argument is lower-cased (ASCII only, C locale) and looked up in the model map; a missing name reports 'No such model' with the name.
    /// One id sets the model id and clears the id list; more replace the list. No arguments does nothing.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        require_block(&parser.dynamic_name, "Not in dynamic particle block")?;
        let mut sva = Vec::new();
        if find_non_switch_indices(&mut sva, args, 0)? <= 0 {
            return Ok(());
        }
        let mut ids: Vec<u32> = Vec::new();
        {
            let models = parser.models.borrow();
            for &i in &sva {
                let text = args[i.wrap::<usize>()].as_str();
                let key = text.to_ascii_lowercase();
                match models.get(&key) {
                    Some(&id) => ids.push(id),
                    None => return Err(ParseError::new(format!("No such model: '{text}'"))),
                }
            }
        }
        let mut d = parser.dynamic.borrow_mut();
        if ids.len() == 1 {
            d.field_48 = ids[0].cast_signed();
            d.vector_50.clear();
        } else {
            d.vector_50 = ids;
        }
        Ok(())
    }
}

simple_command!(DynamicParticleMassCommand);

impl SimpleCommandT for DynamicParticleMassCommand {
    type Parser = EffectsParser;

    /// In a dynamic particle block, the first argument is parsed as a float and stored in the particle's description.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        require_block(&parser.dynamic_name, "Not in dynamic particle block")?;
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 1)?;
        let v = parse_float(&args[sva[0].wrap::<usize>()])?;
        parser.dynamic.borrow_mut().scale = v.to_bits().cast_signed();
        Ok(())
    }
}

simple_command!(
    /// Destroying this command frees it; there is no extra cleanup.
    DynamicParticleFrictionCommand
);

impl SimpleCommandT for DynamicParticleFrictionCommand {
    type Parser = EffectsParser;

    /// In a dynamic particle block, two floats are stored as the friction values, and `-angular x` stores a third value.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        require_block(&parser.dynamic_name, "Not in dynamic particle block")?;
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 2)?;
        let a = parse_float(&args[sva[0].wrap::<usize>()])?;
        parser.dynamic.borrow_mut().field_38 = a.to_bits().cast_signed();
        let b = parse_float(&args[sva[1].wrap::<usize>()])?;
        parser.dynamic.borrow_mut().field_3c = b.to_bits().cast_signed();
        if find_switch_argument_indices(&mut sva, args, "angular", 1)? {
            let c = parse_float(&args[sva[0].wrap::<usize>()])?;
            parser.dynamic.borrow_mut().field_40 = c.to_bits().cast_signed();
        }
        Ok(())
    }
}

// ---- decal -----------------------------------------------------------------------------------

block_command!(
    /// Dropping this command drops its block-command base and frees it.
    DecalEffectCommand
);

impl SimpleCommandT for DecalEffectCommand {
    type Parser = EffectsParser;

    /// `name [: base]`: stores the name (args[1]) and resets the description to a new decal description. A ':' is checked, and the base is looked up from the collection with `GetDecalDescription`; the error message says "particle". Then starts a block.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        if args.len() <= 1 {
            return Err(ParseError::new("No name specified!"));
        }
        *parser.decal_name.borrow_mut() = args[1].as_str().to_owned();
        *parser.decal.borrow_mut() = DecalDescription::new();
        if args.len() >= 3 {
            require_colon(&args[2])?;
        }
        if args.len() >= 4
            && let Some(c) = parser.collection()
        {
            let base = args[3].as_str();
            let mut d = parser.decal.borrow_mut();
            let out = &mut *d;
            if !c.get_decal_description(base, Some(out)) {
                return Err(ParseError::new(format!("Unknown particle definition: {base}")));
            }
        }
        self.block.start_block(parser.as_command_parser());
        Ok(())
    }

    /// Registers sub-commands: color, color255, colour and colour255 become `DecalColorCommand`; alpha and alpha255 become `DecalAlphaCommand`; then size, aspect, rotate, life and texture.
    fn register_commands(&self) {
        register(&self.block, "color", DecalColorCommand::new());
        register(&self.block, "color255", DecalColorCommand::new());
        register(&self.block, "colour", DecalColorCommand::new());
        register(&self.block, "colour255", DecalColorCommand::new());
        register(&self.block, "alpha", DecalAlphaCommand::new());
        register(&self.block, "alpha255", DecalAlphaCommand::new());
        register(&self.block, "size", DecalSizeCommand::new());
        register(&self.block, "aspect", DecalAspectCommand::new());
        register(&self.block, "rotate", DecalRotateCommand::new());
        register(&self.block, "life", DecalLifeCommand::new());
        register(&self.block, "texture", DecalTextureCommand::new());
    }

    fn block(&self) -> Option<&BlockCommand> {
        Some(&self.block)
    }

    /// With a collection, adds the decal description to it under the name, then clears the name.
    fn end_block_t(&self, parser: &EffectsParser) -> Result<(), ParseError> {
        if let Some(c) = parser.collection() {
            let name = parser.decal_name.borrow().clone();
            let d = parser.decal.borrow();
            let desc = &*d;
            c.add_decal_description(&name, desc);
        }
        parser.decal_name.borrow_mut().clear();
        Ok(())
    }
}

/// The inlined `std::string(args[0], size - 3, npos) == "255"` of the color255/alpha255 commands
/// (the command name always has 3 or more bytes, so `size - 3` never throws).
fn ends_255(args: &[EngineString]) -> bool {
    let b = args[0].as_str().as_bytes();
    &b[b.len() - 3..] == b"255"
}

/// Multiplier for the 255 variants: 1/255 as f32 bits 0x3b808081.
const K_INV_255: f32 = f32::from_bits(0x3b80_8081);

/// The inlined "-vary x" of the decal commands: x outside [0, 1] (`!(x < 0) && !(x > 1)`, so NaN
/// passes) is "argument out of range: expecting [%g..%g], got %g" with 0, 1 and x.
fn parse_vary(args: &mut [EngineString]) -> Result<Option<f32>, ParseError> {
    parse_unit_switch(args, "vary")
}

/// printf "%g" (the `ParseError` text goes through vsnprintf in the original).
fn c_g(v: f64) -> String {
    let mut buf = [0 as std::ffi::c_char; 64];
    // SAFETY: the buffer is 64 bytes, "%g" of a double is at most 13 chars plus the NUL, and
    // snprintf NUL-terminates inside the buffer, so the `CStr` read stays within it.
    unsafe {
        framework::string::c_locale::snprintf_f64(buf.as_mut_ptr(), buf.len(), c"%g".as_ptr(), v);
        std::ffi::CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned()
    }
}

/// The non-switch arguments as floats (FindNonSwitchIndices(&sVa, args, 1) and a `push_back` of
/// `ParseFloat` each) into `out`, cleared first.
fn parse_float_list(args: &[EngineString], out: &mut Vec<f32>) -> Result<(), ParseError> {
    let mut sva = Vec::new();
    find_non_switch_indices(&mut sva, args, 1)?;
    out.clear();
    for &i in &sva {
        let v = parse_float(&args[i.wrap::<usize>()])?;
        out.push(v);
    }
    Ok(())
}

/// The inlined `std::string` copy + `__tolower` loop ("C" locale: ASCII only).
fn lower(token: &EngineString) -> String {
    token.as_str().to_ascii_lowercase()
}

simple_command!(
    /// Destroying this command frees it; there is no extra cleanup.
    DecalColorCommand
);

impl SimpleCommandT for DecalColorCommand {
    type Parser = EffectsParser;

    /// The colors replace the color values; color255 and colour255 scale each component by 1/255. No block check is made.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 1)?;
        parser.decal.borrow_mut().vectors_60.clear();
        for &i in &sva {
            let c = parse_color(&args[i.wrap::<usize>()])?;
            parser.decal.borrow_mut().vectors_60.push(Vector3 { x: c[0], y: c[1], z: c[2] });
        }
        if ends_255(args) {
            for v in &mut parser.decal.borrow_mut().vectors_60 {
                v.x *= K_INV_255;
                v.y *= K_INV_255;
                v.z *= K_INV_255;
            }
        }
        Ok(())
    }
}

simple_command!(
    /// Destroying this command frees it; there is no extra cleanup.
    DecalAlphaCommand
);

impl SimpleCommandT for DecalAlphaCommand {
    type Parser = EffectsParser;

    /// The floats replace the alpha values; `-vary` sets the alpha vary value; alpha255 scales by 1/255.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut v = std::mem::take(&mut parser.decal.borrow_mut().floats_48);
        let r = parse_float_list(args, &mut v);
        parser.decal.borrow_mut().floats_48 = v;
        r?;
        if let Some(x) = parse_vary(args)? {
            parser.decal.borrow_mut().rotation[0] = x;
        }
        if ends_255(args) {
            for a in &mut parser.decal.borrow_mut().floats_48 {
                *a *= K_INV_255;
            }
        }
        Ok(())
    }
}

simple_command!(
    /// Destroying this command frees it; there is no extra cleanup.
    DecalSizeCommand
);

impl SimpleCommandT for DecalSizeCommand {
    type Parser = EffectsParser;

    /// The floats replace the size values; `-vary` sets the size vary value; `-cityScale` sets flag bit 0x10.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut v = std::mem::take(&mut parser.decal.borrow_mut().floats_30);
        let r = parse_float_list(args, &mut v);
        parser.decal.borrow_mut().floats_30 = v;
        r?;
        if let Some(x) = parse_vary(args)? {
            parser.decal.borrow_mut().rotation[1] = x;
        }
        let mut sva = Vec::new();
        if find_switch_argument_indices(&mut sva, args, "cityScale", 0)? {
            parser.decal.borrow_mut().qword_0 |= 0x10;
        }
        Ok(())
    }
}

simple_command!(
    /// Destroying this command frees it; there is no extra cleanup.
    DecalAspectCommand
);

impl SimpleCommandT for DecalAspectCommand {
    type Parser = EffectsParser;

    /// The floats replace the aspect values.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut v = std::mem::take(&mut parser.decal.borrow_mut().floats_78);
        let r = parse_float_list(args, &mut v);
        parser.decal.borrow_mut().floats_78 = v;
        r
    }
}

simple_command!(
    /// Destroying this command frees it; there is no extra cleanup.
    DecalRotateCommand
);

impl SimpleCommandT for DecalRotateCommand {
    type Parser = EffectsParser;

    /// The floats replace the rotate values; `-vary` sets the rotate vary value.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut v = std::mem::take(&mut parser.decal.borrow_mut().floats_18);
        let r = parse_float_list(args, &mut v);
        parser.decal.borrow_mut().floats_18 = v;
        r?;
        if let Some(x) = parse_vary(args)? {
            parser.decal.borrow_mut().rotation[2] = x;
        }
        Ok(())
    }
}

simple_command!(
    /// Destroying this command frees it; there is no extra cleanup.
    DecalLifeCommand
);

impl SimpleCommandT for DecalLifeCommand {
    type Parser = EffectsParser;

    /// An optional first float sets the life value. `-static` sets flag bit 0x40 and the life type to 1; `-loop` sets the type to 1, `-single` to 2, and `-sustain` to 3. Later options win.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 0)?;
        if !sva.is_empty() {
            let v = parse_float(&args[sva[0].wrap::<usize>()])?;
            parser.decal.borrow_mut().float_10 = v;
        }
        if find_switch_argument_indices(&mut sva, args, "static", 0)? {
            let mut d = parser.decal.borrow_mut();
            d.qword_0 |= 0x40;
            d.byte_fd = 1;
        }
        if find_switch_argument_indices(&mut sva, args, "loop", 0)? {
            parser.decal.borrow_mut().byte_fd = 1;
        }
        if find_switch_argument_indices(&mut sva, args, "single", 0)? {
            parser.decal.borrow_mut().byte_fd = 2;
        }
        if find_switch_argument_indices(&mut sva, args, "sustain", 0)? {
            parser.decal.borrow_mut().byte_fd = 3;
        }
        Ok(())
    }
}

/// Decal draw types: decal 0, additive 1, modulate 2, decalInvertDepth 3, decalNoOverlap 4, then a NULL terminator.
pub const K_DECAL_DRAW_TYPES: &[EnumParseInfo] = &[
    EnumParseInfo { name: Some("decal"), value: 0 },
    EnumParseInfo { name: Some("additive"), value: 1 },
    EnumParseInfo { name: Some("modulate"), value: 2 },
    EnumParseInfo { name: Some("decalInvertDepth"), value: 3 },
    EnumParseInfo { name: Some("decalNoOverlap"), value: 4 },
    EnumParseInfo { name: None, value: 0 },
];

simple_command!(
    /// Destroying this command frees it; there is no extra cleanup.
    DecalTextureCommand
);

impl SimpleCommandT for DecalTextureCommand {
    type Parser = EffectsParser;

    /// Parses options: `-draw` takes a draw type from the draw-type table into the low byte of the draw-type field; `-light`, `-water` and `-ring` set flag bits 2, 4 and 0x20; `-repeat x` sets bit 8 and a repeat value; `-offset` parses a 2D vector into the offset.
    /// Then the texture name is required only while the texture id is 0. It is lower-cased, looked up in the texture map and stored as the texture id; if not found, the error is "No such texture: '%s'".
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        if find_switch_argument_indices(&mut sva, args, "draw", 1)? {
            let v = parse_enum(&args[sva[0].wrap::<usize>()], K_DECAL_DRAW_TYPES, None)?;
            parser.decal.borrow_mut().byte_fc = v.trunc::<u8>();
        }
        if find_switch_argument_indices(&mut sva, args, "light", 0)? {
            parser.decal.borrow_mut().qword_0 |= 2;
        }
        if find_switch_argument_indices(&mut sva, args, "water", 0)? {
            parser.decal.borrow_mut().qword_0 |= 4;
        }
        if find_switch_argument_indices(&mut sva, args, "ring", 0)? {
            parser.decal.borrow_mut().qword_0 |= 0x20;
        }
        if find_switch_argument_indices(&mut sva, args, "repeat", 1)? {
            parser.decal.borrow_mut().qword_0 |= 8;
            let v = parse_float(&args[sva[0].wrap::<usize>()])?;
            parser.decal.borrow_mut().rotation[3] = v;
        }
        if find_switch_argument_indices(&mut sva, args, "offset", 1)? {
            let v = parse_vector2(&args[sva[0].wrap::<usize>()])?;
            let mut d = parser.decal.borrow_mut();
            d.dword_a0 = v.x.to_bits();
            d.dword_a4 = v.y.to_bits();
        }
        let min = i32::from(parser.decal.borrow().dword_8 == 0);
        if find_non_switch_indices(&mut sva, args, min)? <= 0 {
            return Ok(());
        }
        let arg = &args[sva[0].wrap::<usize>()];
        let id = parser.textures.borrow().get(&lower(arg)).copied();
        match id {
            Some(id) => {
                parser.decal.borrow_mut().dword_8 = id;
                Ok(())
            }
            None => Err(ParseError::new(format!("No such texture: '{}'", arg.as_str()))),
        }
    }
}

// ---- R2-O2-02a: ids, camera, remap, resource, group decal/brush ------------------------------

simple_command!(
    /// Destroying this command frees it; there is no extra cleanup.
    BrushIDCommand
);

impl SimpleCommandT for BrushIDCommand {
    type Parser = EffectsParser;

    /// `brushID name id`: exactly 3 arguments. Stores the parsed uint id in the brushes map under the lower-cased name.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        if args.len() != 3 {
            return Err(ParseError::new("Wrong number of arguments"));
        }
        let key = lower(&args[1]);
        let id = parse_uint(&args[2])?;
        parser.brushes.borrow_mut().insert(key, id);
        Ok(())
    }
}

simple_command!(
    /// Destroying this command frees it; there is no extra cleanup.
    EffectIDCommand
);

impl SimpleCommandT for EffectIDCommand {
    type Parser = EffectsParser;

    /// `effectID group instance name`: exactly 4 arguments. With a collection, adds an effect binding for the lower-cased name, group and instance.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        if args.len() != 4 {
            return Err(ParseError::new("Wrong number of arguments"));
        }
        let group = parse_uint(&args[1])?;
        let instance = parse_uint(&args[2])?;
        let name = lower(&args[3]);
        if let Some(c) = parser.collection() {
            c.add_effect_binding(&name, group, instance);
        }
        Ok(())
    }
}

block_command!(
    /// Dropping this command drops its block-command base and frees it.
    EffectGroupIDCommand
);

impl SimpleCommandT for EffectGroupIDCommand {
    type Parser = EffectsParser;

    /// `effectGroupID id`: errors with "No ID specified!" if the id is missing. Otherwise parses the id as a uint into the group id, then starts a block.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        if args.len() <= 1 {
            return Err(ParseError::new("No ID specified!"));
        }
        parser.set_group_id(parse_uint(&args[1])?);
        self.block.start_block(parser.as_command_parser());
        Ok(())
    }

    /// Registers "instance" as a new `EffectGroupIDInstanceCommand`.
    fn register_commands(&self) {
        register(&self.block, "instance", EffectGroupIDInstanceCommand::new());
    }

    fn block(&self) -> Option<&BlockCommand> {
        Some(&self.block)
    }

    /// Empty: ending the block does nothing.
    fn end_block_t(&self, _parser: &EffectsParser) -> Result<(), ParseError> {
        Ok(())
    }
}

simple_command!(
    /// Destroying this command frees it; there is no extra cleanup.
    EffectGroupIDInstanceCommand
);

impl SimpleCommandT for EffectGroupIDInstanceCommand {
    type Parser = EffectsParser;

    /// `instance id name`: exactly 3 arguments. With a collection, adds an effect binding for the lower-cased name, the block's group id and the id.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        if args.len() != 3 {
            return Err(ParseError::new("Wrong number of arguments"));
        }
        let instance = parse_uint(&args[1])?;
        let name = lower(&args[2]);
        if let Some(c) = parser.collection() {
            c.add_effect_binding(&name, parser.group_id(), instance);
        }
        Ok(())
    }
}

use framework::x86::cvttss2si;

simple_command!(
    /// Destroying this command frees it; there is no extra cleanup.
    CameraParamsCommand
);

impl SimpleCommandT for CameraParamsCommand {
    type Parser = EffectsParser;

    /// Parses the zoom heights as floats. A single height is followed by four halvings of the last one.
    /// `-parallax a b` (defaults 100 and 101), `-size` (4) and `-sideSwipe` (7) are options.
    /// Stores the heights, a as the first parallax value, and the second value as (float) max((int)(b - a), 0), along with size and sideSwipe. With a collection, sets the camera parameters.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut zooms = Vec::new();
        parse_float_list(args, &mut zooms)?;
        if zooms.len() == 1 {
            for _ in 2..=5 {
                let v = zooms[zooms.len() - 1] * 0.5f32;
                zooms.push(v);
            }
        }
        let mut sva = Vec::new();
        let (a, b) = if find_switch_argument_indices(&mut sva, args, "parallax", 2)? {
            let a = parse_float(&args[sva[0].wrap::<usize>()])?;
            let b = parse_float(&args[sva[1].wrap::<usize>()])?;
            (a, b)
        } else {
            (100.0f32, 101.0f32)
        };
        let size = if find_switch_argument_indices(&mut sva, args, "size", 1)? {
            parse_float(&args[sva[0].wrap::<usize>()])?
        } else {
            4.0
        };
        let side = if find_switch_argument_indices(&mut sva, args, "sideSwipe", 1)? {
            parse_float(&args[sva[0].wrap::<usize>()])?
        } else {
            7.0
        };
        let d = cvttss2si(b - a);
        let f1c = (if d > 0 { d } else { 0 }).to_f32_lossy();
        let params = CameraParams {
            zoom_heights: zooms,
            raw_words: [a.to_bits(), f1c.to_bits(), size.to_bits(), side.to_bits()],
        };
        if let Some(c) = parser.collection() {
            c.set_camera_params(&params);
        }
        Ok(())
    }
}

simple_command!(
    /// Destroying this command frees it; there is no extra cleanup.
    EffectRemapCommand
);

impl SimpleCommandT for EffectRemapCommand {
    type Parser = EffectsParser;

    /// `remap name n [other]`: inserts an entry of the parsed int n, the optional other name (or empty), and 0, under the name as typed. Existing entries are not overwritten.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 2)?;
        let name = args[sva[0].wrap::<usize>()].as_str().to_owned();
        let n = parse_int(&args[sva[1].wrap::<usize>()])?;
        let mut other = String::new();
        if sva.len() >= 3 {
            other = args[sva[2].wrap::<usize>()].as_str().to_owned();
        }
        parser.remaps.borrow_mut().entry(name).or_insert(EffectRemapping { priority: n, new_name: other, used: 0 });
        Ok(())
    }
}

block_command!(
    /// Dropping this command drops its block-command base and frees it.
    EffectsResourceCommand
);

impl SimpleCommandT for EffectsResourceCommand {
    type Parser = EffectsParser;

    /// `effectsResource id name`: exactly three arguments, otherwise "Wrong number of arguments". Cannot be nested inside another resource block ("Can't nest resource blocks").
    /// When resource saving is on: parses the id as a uint and gets a new effects resource from the resource manager, storing it as the current resource and releasing any previous one. If there is one, sets its name, records its key, and takes its collection. Then starts a block.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        if args.len() != 3 {
            return Err(ParseError::new("Wrong number of arguments"));
        }
        if parser.resource.borrow().is_some() {
            return Err(ParseError::new("Can't nest resource blocks"));
        }
        if parser.resource_saving() {
            let id = parse_uint(&args[1])?;
            let key = PersistResourceKey { type_id: 0xea51_18b0, group_id: 0xea51_18b1, instance_id: id };
            let old = parser.resource.borrow_mut().take();
            drop(old);
            // Requests the effects resource for `key` from the resource manager, asking for the
            // IID_ISC4_EFFECTS_RESOURCE interface and storing the result in `out`.
            let mut out = None;
            let res = if sl_rm().get_new_resource(&key, IID_EFFECTS_RESOURCE, &mut out, 0, None) {
                out.and_then(|f| f.role::<dyn EffectsResourceInterface>())
            } else {
                None
            };
            if let Some(res) = res {
                *parser.resource.borrow_mut() = Some(res.clone());
                res.set_name(args[2].as_str().split('\0').next().unwrap_or(""));
                parser.set_resource_key([key.type_id, key.group_id, id]);
                let c = crate::effects_resource::EffectsResource::concrete(&res)
                    .map(|r| r as Rc<dyn EffectsCollectionInterface>);
                let old = std::mem::replace(&mut *parser.collection.borrow_mut(), c);
                drop(old);
            }
        }
        self.block.start_block(parser.as_command_parser());
        Ok(())
    }

    fn block(&self) -> Option<&BlockCommand> {
        Some(&self.block)
    }

    /// On end, with resource saving and a current resource: finds the DB segment for the group id, or reports "couldn't find segment for effect group 0x%08x\n". Saves the key to that segment, or reports "couldn't save effects resource key 0x%08x\n" with the instance id.
    /// Then sets the collection to the manager's collection (null without a manager), releases and clears the current resource, and releases the segment.
    fn end_block_t(&self, parser: &EffectsParser) -> Result<(), ParseError> {
        if !parser.resource_saving() || parser.resource.borrow().is_none() {
            return Ok(());
        }
        let rm = sl_rm();
        let [t, g, i] = parser.resource_key();
        // Looks up the persist DB segment for the given id.
        let Some(seg) = rm.find_db_segment_2(g) else {
            return Err(ParseError::new(format!("couldn't find segment for effect group 0x{g:08x}\n")));
        };
        let key = PersistResourceKey { type_id: t, group_id: g, instance_id: i };
        // Saves the segment under the given key.
        if !rm.save(&key, &seg) {
            return Err(ParseError::new(format!("couldn't save effects resource key 0x{i:08x}\n")));
        }
        let mgr = parser.manager.borrow().clone();
        let c = mgr.as_ref().and_then(manager_collection);
        let old = std::mem::replace(&mut *parser.collection.borrow_mut(), c);
        drop(old);
        let old = parser.resource.borrow_mut().take();
        drop(old);
        drop(seg);
        Ok(())
    }
}

/// `SL::spRM`, not null-tested by cEffectsResourceCommand.
fn sl_rm() -> Rc<dyn persist::iface::PersistResourceManagerInterface> {
    ctx().try_rm().expect("SL::spRM is null (the original crashes)")
}

simple_command!(GroupDynamicParticleCommand);

simple_command!(GroupDecalCommand);

impl GroupDecalCommand {
    /// Shared parse body, with `ParseDescRecOptions` passed as `options`.
    pub fn parse_with(
        &self,
        args: &mut Vec<EngineString>,
        parser: &EffectsParser,
        options: impl FnOnce(&mut Vec<EngineString>, &mut DescriptionRec) -> Result<bool, ParseError>,
    ) -> Result<(), ParseError> {
        require_block(&parser.effect_name, "Not in effects block")?;
        let name = first_argument(args)?;
        if let Some(c) = parser.collection()
            && !c.get_decal_description(&name, None)
        {
            return Err(ParseError::new(format!("Unknown decal definition: {name}")));
        }
        let mut rec = DescriptionRec { name, byte_18: 1, dword_20: 0, ..Default::default() };
        rec.transform.generation = 0;
        rec.transform.rot.rows = [
            Vector3 { x: 1.0, y: 0.0, z: 0.0 },
            Vector3 { x: 0.0, y: 1.0, z: 0.0 },
            Vector3 { x: 0.0, y: 0.0, z: 1.0 },
        ];
        rec.transform.trans_scale = [0.0, 0.0, 0.0, 1.0];
        rec.byte_60 = 0;
        rec.byte_61 = 0;
        rec.word_62 = 1;
        rec.word_64 = 16;
        rec.floats_68 = [1.0; 4];
        rec.last_tick = parser.select_group().trunc::<u16>();
        rec.word_7a = 0;
        rec.int_7c = -1;
        options(args, &mut rec)?;
        // The inlined copy constructor sets the transform's generation to 0 and copies the rest.
        rec.transform.generation = 0;
        parser.descriptions.borrow_mut().push(rec);
        Ok(())
    }
}

impl SimpleCommandT for GroupDecalCommand {
    type Parser = EffectsParser;

    /// In an effects block, the first argument must name a known decal (looked up without an output) when there is a collection. A type-1 description record with that name, an identity transform, flags 1 and 16, 1.0 scale values, the select group, and trailing zero and -1 fields goes through `ParseDescRecOptions` and is pushed onto the record list.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        self.parse_with(args, parser, |a, r| parser.parse_desc_rec_options(a, r))
    }
}

simple_command!(GroupBrushCommand);

impl GroupBrushCommand {
    /// Shared parse body, with `AddAnonDescription` passed as `add`.
    pub fn parse_with(
        &self,
        args: &mut Vec<EngineString>,
        parser: &EffectsParser,
        add: impl FnOnce(&mut Vec<EngineString>, Rc<BrushDescription>) -> Result<(), ParseError>,
    ) -> Result<(), ParseError> {
        require_block(&parser.effect_name, "Not in effects block")?;
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 0)?;
        let desc = BrushDescription::new();
        if !find_switch_argument_indices(&mut sva, args, "name", 1)? {
            return Err(ParseError::new("need at least -name for an anonymous brush effect"));
        }
        let key = lower(&args[sva[0].wrap::<usize>()]);
        let id = {
            let brushes = parser.brushes.borrow();
            match brushes.get(&key).or_else(|| brushes.get(&(key.clone() + "brush"))) {
                Some(&id) => id,
                None => {
                    return Err(ParseError::new(format!("No such brush: '{}'", args[sva[0].wrap::<usize>()].as_str())));
                }
            }
        };
        desc.brush_id.set(id);
        if find_switch_argument_indices(&mut sva, args, "rate", 1)? {
            desc.rate.set(parse_float(&args[sva[0].wrap::<usize>()])?);
        }
        if find_switch_argument_indices(&mut sva, args, "apply", 1)? {
            desc.rate.set(parse_float(&args[sva[0].wrap::<usize>()])?);
            desc.one_shot.set(1);
        }
        if find_switch_argument_indices(&mut sva, args, "length", 1)? {
            desc.life.set(parse_float(&args[sva[0].wrap::<usize>()])?);
        }
        if find_switch_argument_indices(&mut sva, args, "zoom", 1)? {
            let z = parse_int(&args[sva[0].wrap::<usize>()])?;
            let v = (z.cast_unsigned()).wrapping_sub(1);
            if v >= 5 {
                return Err(ParseError::new(format!("argument out of range: expecting [1..5], got {z}")));
            }
            desc.size.set(v);
        }
        if find_switch_argument_indices(&mut sva, args, "strength", 1)? {
            let a = parse_float(&args[sva[0].wrap::<usize>()])?;
            let b = if sva.len() >= 2 { parse_float(&args[sva[1].wrap::<usize>()])? } else { a };
            desc.scale_a_range.set(Vector2 { x: a, y: b });
        }
        if find_switch_argument_indices(&mut sva, args, "width", 1)? {
            let a = parse_float(&args[sva[0].wrap::<usize>()])?;
            let b = if sva.len() >= 2 { parse_float(&args[sva[1].wrap::<usize>()])? } else { a };
            desc.scale_b_range.set(Vector2 { x: a, y: b });
        }
        if find_switch_argument_indices(&mut sva, args, "level", 1)? {
            desc.altitude.set(parse_float(&args[sva[0].wrap::<usize>()])?);
        }
        add(args, desc)
    }
}

impl SimpleCommandT for GroupBrushCommand {
    type Parser = EffectsParser;

    /// In an effects block, creates a new brush description. `-name` is required and is looked up lower-cased in the brush map, retrying with 'brush' appended; otherwise it fails with 'No such brush: '%s''. Then handles `-rate`, `-apply` (sets rate and one-shot), `-length`, `-zoom` 1..5 (stored minus 1), `-strength a [b]`, `-width a [b]` and `-level`. Then calls `AddAnonDescription(args, desc, false)` and releases the description.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        self.parse_with(args, parser, |a, d| {
            parser.add_anon_description(a, &(d as Rc<dyn ComponentDescription>), false)
        })
    }
}
// ---- R2-O2-02b: the effects block and its group commands, message triggers, resources, light ----

/// Builds the description record the group commands construct inline: the given name and type `kind`, a zeroed field, an identity transform, values 1 and 16, four 1.0 scale values, a zero and a -1 in the trailing fields, then the select group.
fn group_rec(name: &str, kind: u8, parser: &EffectsParser) -> DescriptionRec {
    let mut rec = DescriptionRec { name: name.to_owned(), byte_18: kind, dword_20: 0, ..Default::default() };
    rec.transform.generation = 0;
    rec.transform.rot.rows =
        [Vector3 { x: 1.0, y: 0.0, z: 0.0 }, Vector3 { x: 0.0, y: 1.0, z: 0.0 }, Vector3 { x: 0.0, y: 0.0, z: 1.0 }];
    rec.transform.trans_scale = [0.0, 0.0, 0.0, 1.0];
    rec.byte_60 = 0;
    rec.byte_61 = 0;
    rec.word_62 = 1;
    rec.word_64 = 16;
    rec.floats_68 = [1.0; 4];
    rec.last_tick = parser.select_group().trunc::<u16>();
    rec.word_7a = 0;
    rec.int_7c = -1;
    rec
}

/// Sets bit 2 of the flags when the parser's systemSequence state is on, and clears it otherwise.
fn mark_system_sequence(rec: &mut DescriptionRec, parser: &EffectsParser) {
    rec.dword_20 = if parser.system_sequence() { rec.dword_20 | 2 } else { rec.dword_20 & !2 };
}

/// Pushes the record onto the parser's record list. The copy zeroes the transform's first byte and copies the rest.
fn push_group_rec(parser: &EffectsParser, mut rec: DescriptionRec) {
    rec.transform.generation = 0;
    parser.descriptions.borrow_mut().push(rec);
}

use framework::cast::*;
use framework::x86::cvttss2si64_low32 as cvttss2si64_low;

simple_command!(ModelIDCommand);

impl SimpleCommandT for ModelIDCommand {
    type Parser = EffectsParser;

    /// `modelID name id` takes exactly three arguments, otherwise it fails with 'Wrong number of arguments'. The name is lower-cased byte by byte and maps to the parsed id in the model ID map. The id is parsed before the map entry is created, so a bad id adds no key. There is no block check.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        if args.len() != 3 {
            return Err(ParseError::new("Wrong number of arguments"));
        }
        let key = lower(&args[1]);
        let id = parse_uint(&args[2])?;
        parser.models.borrow_mut().insert(key, id);
        Ok(())
    }
}

simple_command!(MessageTriggerCommand);

impl SimpleCommandT for MessageTriggerCommand {
    type Parser = EffectsParser;

    /// `messageTrigger id name` builds a message trigger description from the parsed id and name, and adds it to the collection when there is one.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 2)?;
        let f0 = parse_uint(&args[sva[0].wrap::<usize>()])?;
        let d = MessageTriggerDescription { trigger_id: f0, name: args[sva[1].wrap::<usize>()].as_str().to_owned() };
        if let Some(c) = parser.collection() {
            c.add_message_trigger(&d);
        }
        Ok(())
    }
}

simple_command!(LoadResourceCommand);

impl SimpleCommandT for LoadResourceCommand {
    type Parser = EffectsParser;

    /// `loadResource id`: when the resource manager is available, fetches the effects resource with key {0xea5118b0, 0xea5118b1, id}. If it is missing, fails with 'Effects resource 0x%08x not found'. If found, adds it to the collection and then drops the handle.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 1)?;
        let id = parse_uint(&args[sva[0].wrap::<usize>()])?;
        let Some(rm) = ctx().try_rm() else {
            return Ok(());
        };
        let key = PersistResourceKey { type_id: 0xea51_18b0, group_id: 0xea51_18b1, instance_id: id };
        match av_api::sl::rm_get::<dyn EffectsResourceInterface>(&*rm, &key) {
            Some(r) => {
                r.add_to_collection(parser.collection().as_ref());
                Ok(())
            }
            None => Err(ParseError::new(format!("Effects resource 0x{id:08x} not found\n"))),
        }
    }
}

block_command!(
    /// Dropping it also drops the base block command.
    GroupEffectCommand
);

/// The switches of the group effect command's parser, in the original game's order, with their bit
/// in `effect_flags`.
const EFFECT_SWITCHES: [(&str, u64); 8] = [
    ("viewRelative", effect_flags::VIEW_RELATIVE),
    ("noAutoStop", effect_flags::NO_AUTO_STOP),
    ("rigid", effect_flags::RIGID),
    ("ignoreOrientation", effect_flags::IGNORE_ORIENTATION),
    ("hardStop", effect_flags::HARD_STOP),
    ("noPropagate", effect_flags::NO_PROPAGATE),
    ("applyCursor", effect_flags::APPLY_CURSOR),
    ("noLODStop", effect_flags::NO_LOD_STOP),
];

impl SimpleCommandT for GroupEffectCommand {
    type Parser = EffectsParser;

    /// Only valid outside an effects block. The first argument names the effect, and its description is reset: flags 0, priority 1, empty records and events, start message zero, no chain. Switches set flag bits: `-startMessage` takes up to 3 parsed values, and `-manualRestart` sets flag 0x100. A remap of the name supplies the priority and possibly a new name, and is marked as used. Without a remap, `-priority n` is parsed as an integer from 1 to 5. The select and systemSequence state is cleared and the block starts.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        if !parser.effect_name.borrow().is_empty() {
            return Err(ParseError::new("Can't nest effects! (Perhaps you meant visualEffect?)"));
        }
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 1)?;
        *parser.effect_name.borrow_mut() = args[sva[0].wrap::<usize>()].as_str().to_owned();
        parser.set_effect_flags(0);
        parser.set_priority(1);
        parser.descriptions.borrow_mut().clear();
        parser.events.borrow_mut().clear();
        // The start message is zeroed. The trailing entries were copied from uninitialised memory in the source, so their value there was arbitrary; here they are zero.
        parser.set_start_message([0; 3]);
        parser.chain.borrow_mut().clear();
        for (switch, bit) in EFFECT_SWITCHES {
            if find_switch_argument_indices(&mut sva, args, switch, 0)? {
                parser.set_effect_flags(parser.effect_flags() | bit);
            }
        }
        if find_switch_argument_indices(&mut sva, args, "startMessage", 1)? {
            let mut i = 0;
            loop {
                if sva.len() <= i {
                    break;
                }
                let v = parse_uint(&args[sva[i].wrap::<usize>()])?;
                let mut m = parser.start_message();
                m[i] = v;
                parser.set_start_message(m);
                i += 1;
                if i >= 3 {
                    break;
                }
            }
        }
        if find_switch_argument_indices(&mut sva, args, "manualRestart", 0)? {
            parser.set_effect_flags(parser.effect_flags() | effect_flags::MANUAL_RESTART);
        }
        let name = parser.effect_name.borrow().clone();
        let remapped = {
            let mut remaps = parser.remaps.borrow_mut();
            match remaps.get_mut(&name) {
                Some(r) => {
                    parser.set_priority(r.priority.cast_unsigned());
                    if !r.new_name.is_empty() {
                        *parser.effect_name.borrow_mut() = r.new_name.clone();
                    }
                    r.used = 1;
                    true
                }
                None => false,
            }
        };
        if !remapped && find_switch_argument_indices(&mut sva, args, "priority", 1)? {
            let v = parse_int(&args[sva[0].wrap::<usize>()])?;
            if (v.cast_unsigned()).wrapping_sub(1) >= 5 {
                return Err(ParseError::new(format!("argument out of range: expecting [1..5], got {v}")));
            }
            parser.set_priority(v.cast_unsigned());
        }
        parser.set_select_group(0);
        parser.set_select_counter(0);
        parser.set_system_sequence(false);
        self.block.start_block(parser.as_command_parser());
        Ok(())
    }

    /// Registers the effect-block commands: particleEffect, dynamicParticleEffect, decalEffect, shakeEffect, flashEffect, tintEffect, soundEffect, chainEffect and brushEffect; scrubber commands for scrubberEffect, demolishEffect, gameEffect, mapEffect, sequenceEffect and cameraEffect; an attractor command for automataEffect; a group command for visualEffect; and block commands for select and particleSequence.
    fn register_commands(&self) {
        register(&self.block, "particleEffect", GroupParticlesCommand::new());
        register(&self.block, "dynamicParticleEffect", GroupDynamicParticleCommand::new());
        register(&self.block, "decalEffect", GroupDecalCommand::new());
        register(&self.block, "shakeEffect", GroupShakeCommand::new());
        register(&self.block, "flashEffect", GroupFlashCommand::new());
        register(&self.block, "tintEffect", GroupTintCommand::new());
        register(&self.block, "soundEffect", GroupSoundCommand::new());
        register(&self.block, "chainEffect", GroupChainCommand::new());
        register(&self.block, "brushEffect", GroupBrushCommand::new());
        register(&self.block, "scrubberEffect", GroupScrubberCommand::new());
        register(&self.block, "demolishEffect", GroupScrubberCommand::new());
        register(&self.block, "gameEffect", GroupScrubberCommand::new());
        register(&self.block, "mapEffect", GroupScrubberCommand::new());
        register(&self.block, "automataEffect", GroupAttractorCommand::new());
        register(&self.block, "sequenceEffect", GroupSequenceCommand::new());
        register(&self.block, "cameraEffect", GroupCameraCommand::new());
        register(&self.block, "visualEffect", GroupGroupCommand::new());
        register(&self.block, "select", GroupSelectCommand::new());
        register(&self.block, "particleSequence", GroupSystemSequenceCommand::new());
    }

    fn block(&self) -> Option<&BlockCommand> {
        Some(&self.block)
    }

    /// With a collection, adds the effect description to the collection under the name. Then the name is cleared to an empty string.
    fn end_block_t(&self, parser: &EffectsParser) -> Result<(), ParseError> {
        if let Some(c) = parser.collection() {
            let name = parser.effect_name.borrow().clone();
            let m = parser.start_message();
            let desc = EffectDescription {
                id: parser.effect_flags(),
                value: parser.priority(),
                dword_fc: parser.effect_fc(),
                descriptions: parser.descriptions.borrow().clone(),
                events: parser.events.borrow().clone(),
                int_40: m[0].cast_signed(),
                unused_44: [m[1], m[2], parser.effect_f4c()],
                name: parser.chain.borrow().clone(),
            };
            c.add_effect_description(&name, &desc);
        }
        parser.effect_name.borrow_mut().clear();
        Ok(())
    }
}

simple_command!(GroupParticlesCommand);

impl GroupParticlesCommand {
    /// Shared parse body, with `ParseDescRecOptions` passed as `options`.
    pub fn parse_with(
        &self,
        args: &mut Vec<EngineString>,
        parser: &EffectsParser,
        options: impl FnOnce(&mut Vec<EngineString>, &mut DescriptionRec) -> Result<bool, ParseError>,
    ) -> Result<(), ParseError> {
        require_block(&parser.effect_name, "Not in effects block")?;
        let name = first_argument(args)?;
        if let Some(c) = parser.collection()
            && !c.get_particle_description(&name, None)
        {
            return Err(ParseError::new(format!("Unknown particle definition: {name}")));
        }
        let mut rec = group_rec(&name, 0, parser);
        mark_system_sequence(&mut rec, parser);
        options(args, &mut rec)?;
        let mut sva = Vec::new();
        if find_switch_argument_indices(&mut sva, args, "shells", 1)? {
            rec.word_62 = parse_uint(&args[sva[0].wrap::<usize>()])?.trunc::<u16>();
            if sva.len() >= 2 {
                let x = parse_float(&args[sva[1].wrap::<usize>()])?;
                // Computes the bits of (0.5 + x) + 12582912.0, the usual rounding trick, then subtracts 0x4b400001 and reads the result as a float. If that equals x (ordered comparison), those bits are kept; otherwise the raw bits are used. Only the low word is used.
                let bits = ((0.5f32 + x) + 12_582_912.0f32).to_bits().cast_signed();
                let c = bits.wrapping_sub(0x4b40_0001);
                rec.word_64 = if x == c.to_f32_lossy() { c.trunc::<u16>() } else { bits.trunc::<u16>() };
            }
        }
        push_group_rec(parser, rec);
        Ok(())
    }
}

impl SimpleCommandT for GroupParticlesCommand {
    type Parser = EffectsParser;

    /// In an effects block, the first argument must name a known particle effect (looked up without an output) when there is a collection. A type-0 record goes through `ParseDescRecOptions`; the systemSequence state sets flag bit 2. `-shells n [x]` sets the shell count to n and the second field to x rounded. The record is then pushed onto the record list.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        self.parse_with(args, parser, |a, r| parser.parse_desc_rec_options(a, r))
    }
}

impl GroupDynamicParticleCommand {
    /// Shared parse body, with `ParseDescRecOptions` passed as `options`.
    pub fn parse_with(
        &self,
        args: &mut Vec<EngineString>,
        parser: &EffectsParser,
        options: impl FnOnce(&mut Vec<EngineString>, &mut DescriptionRec) -> Result<bool, ParseError>,
    ) -> Result<(), ParseError> {
        require_block(&parser.effect_name, "Not in effects block")?;
        let name = first_argument(args)?;
        let mut rec = group_rec(&name, 16, parser);
        mark_system_sequence(&mut rec, parser);
        options(args, &mut rec)?;
        push_group_rec(parser, rec);
        Ok(())
    }
}

impl SimpleCommandT for GroupDynamicParticleCommand {
    type Parser = EffectsParser;

    /// In an effects block (with no collection check), a type-16 record named by the first argument goes through `ParseDescRecOptions` and is pushed onto the record list. The systemSequence state sets flag bit 2.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        self.parse_with(args, parser, |a, r| parser.parse_desc_rec_options(a, r))
    }
}

simple_command!(GroupFlashCommand);

impl SimpleCommandT for GroupFlashCommand {
    type Parser = EffectsParser;

    /// In an effects block, the first argument must name a known light (looked up without an output, failing with 'unknown light definition: %s') when there is a collection. An event with flags 4 and that name is pushed onto the events list. `-epicentre` (or `-epicenter`) adds flag 2 and sets the epicentre value to the switch's first argument, or 1000.0 if there is none.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        require_block(&parser.effect_name, "Not in effects block")?;
        let name = first_argument(args)?;
        if let Some(c) = parser.collection()
            && !c.get_light_description(&name, None)
        {
            return Err(ParseError::new(format!("unknown light definition: {name}")));
        }
        push_event(parser, 4, &name);
        let mut sva = Vec::new();
        if !find_switch_argument_indices(&mut sva, args, "epicentre", 0)?
            && !find_switch_argument_indices(&mut sva, args, "epicenter", 0)?
        {
            return Ok(());
        }
        parser.events.borrow_mut().last_mut().expect("pushed above").id |= 2;
        let v = if sva.is_empty() { 1000.0 } else { parse_float(&args[sva[0].wrap::<usize>()])? };
        parser.events.borrow_mut().last_mut().expect("pushed above").float_20 = v;
        Ok(())
    }
}

simple_command!(GroupSoundCommand);

impl GroupSoundCommand {
    /// Shared parse body, with `AddAnonDescription` passed as `add`.
    pub fn parse_with(
        &self,
        args: &mut Vec<EngineString>,
        parser: &EffectsParser,
        add: impl FnOnce(&mut Vec<EngineString>, Rc<SoundDescription>, bool) -> Result<(), ParseError>,
    ) -> Result<(), ParseError> {
        require_block(&parser.effect_name, "Not in effects block")?;
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 0)?;
        if !sva.is_empty() {
            return Err(ParseError::new("sound description unimplemented"));
        }
        let desc = SoundDescription::new();
        if !find_switch_argument_indices(&mut sva, args, "name", 1)? {
            return Err(ParseError::new("Need at least -name for anonymous soundEffect"));
        }
        let key = lower(&args[sva[0].wrap::<usize>()]);
        let id = parser.sounds.borrow().get(&key).copied();
        let Some(id) = id else {
            return Err(ParseError::new(format!("Unknown sound {}", args[sva[0].wrap::<usize>()].as_str())));
        };
        desc.start_arg.set(id);
        if find_switch_argument_indices(&mut sva, args, "locationUpdateRate", 1)? {
            let x = parse_float(&args[sva[0].wrap::<usize>()])?;
            // Yields 1.0 / x when x is greater than zero, and 0.0 otherwise (including NaN).
            desc.update_interval.set(if 0.0 < x { 1.0f32 / x } else { 0.0 });
        }
        if find_switch_argument_indices(&mut sva, args, "length", 1)? {
            desc.stop_time.set(parse_float(&args[sva[0].wrap::<usize>()])?);
        }
        // True when the value equals 0.0, so -0.0 counts and NaN does not.
        let flag = desc.stop_time.get() == 0.0;
        add(args, desc, flag)
    }
}

impl SimpleCommandT for GroupSoundCommand {
    type Parser = EffectsParser;

    /// In an effects block, with no plain argument (which fails with 'sound description unimplemented'), creates a new sound description. `-name` is required and is looked up lower-cased in the sound map, failing with 'Unknown sound %s'; the result is stored in the description. `-locationUpdateRate r` sets the update interval to 1/r for r > 0, and to 0 otherwise. `-length` sets the length. Then calls `AddAnonDescription(args, desc, length == 0)` and releases the description.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        self.parse_with(args, parser, |a, d, flag| {
            parser.add_anon_description(a, &(d as Rc<dyn ComponentDescription>), flag)
        })
    }
}

simple_command!(GroupScrubberCommand);

impl GroupScrubberCommand {
    /// Shared parse body, with `AddAnonDescription` passed as `add`, always `true`.
    pub fn parse_with(
        &self,
        args: &mut Vec<EngineString>,
        parser: &EffectsParser,
        add: impl FnOnce(&mut Vec<EngineString>, Rc<ScrubberDescription>, bool) -> Result<(), ParseError>,
    ) -> Result<(), ParseError> {
        require_block(&parser.effect_name, "Not in effects block")?;
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 0)?;
        let d = ScrubberDescription::new();
        let mut any = false;
        let arg = |sva: &Vec<i32>, i: usize| sva[i].wrap::<usize>();
        if find_switch_argument_indices(&mut sva, args, "demolish", 1)? {
            d.set_demolish_radius(cvttss2si64_low(parse_float(&args[arg(&sva, 0)])?));
            any = true;
        }
        if find_switch_argument_indices(&mut sva, args, "burn", 1)? {
            d.set_burn(cvttss2si64_low(parse_float(&args[arg(&sva, 0)])?));
            any = true;
        }
        if find_switch_argument_indices(&mut sva, args, "toxic", 1)? {
            d.set_toxic(cvttss2si64_low(parse_float(&args[arg(&sva, 0)])?));
            any = true;
        }
        if find_switch_argument_indices(&mut sva, args, "extinguishFire", 1)? {
            d.set_extinguish(parse_uint(&args[arg(&sva, 0)])?);
            any = true;
        }
        for (switch, bit) in [("pauseSim", 0x10u32), ("pauseSimHidden", 0x20), ("pauseClock", 0x40)] {
            if find_switch_argument_indices(&mut sva, args, switch, 0)? {
                d.set_flags(d.flags() | bit);
                if !sva.is_empty() {
                    d.set_life(parse_float(&args[arg(&sva, 0)])?);
                }
                any = true;
            }
        }
        if find_switch_argument_indices(&mut sva, args, "message", 1)? {
            d.set_message(parse_uint(&args[arg(&sva, 0)])?);
            if sva.len() >= 2 {
                d.set_message_data(parse_uint(&args[arg(&sva, 1)])?);
            }
            any = true;
        }
        if find_switch_argument_indices(&mut sva, args, "blob", 3)? {
            let n = parse_int(&args[arg(&sva, 0)])?;
            if (n.cast_unsigned()).wrapping_sub(1) >= 8 {
                return Err(ParseError::new(format!("argument out of range: expecting [1..8], got {n}")));
            }
            d.set_map_index(n.cast_unsigned());
            d.set_blob_height(parse_float(&args[arg(&sva, 1)])?);
            let s = parse_float(&args[arg(&sva, 2)])?;
            d.set_blob_size(Vector2 { x: s, y: s });
            if sva.len() >= 4 {
                d.set_blob_radius(parse_float(&args[arg(&sva, 3)])?);
            }
            any = true;
        }
        if find_switch_argument_indices(&mut sva, args, "rect", 4)? {
            let n = parse_int(&args[arg(&sva, 0)])?;
            if (n.cast_unsigned()).wrapping_sub(1) >= 8 {
                return Err(ParseError::new(format!("argument out of range: expecting [1..8], got {n}")));
            }
            d.set_map_index(n.cast_unsigned());
            d.set_blob_height(parse_float(&args[arg(&sva, 1)])?);
            let x = parse_float(&args[arg(&sva, 2)])?;
            d.set_blob_size(Vector2 { x, y: d.blob_size().y });
            let y = parse_float(&args[arg(&sva, 3)])?;
            d.set_blob_size(Vector2 { x, y });
            if sva.len() >= 5 {
                d.set_blob_radius(parse_float(&args[arg(&sva, 4)])?);
            }
        } else if !any {
            return Err(ParseError::new("Need some options for anonymous scrubber effect"));
        }
        for (switch, bit) in [("noNetworks", 1u32), ("noFlora", 2), ("dezone", 4), ("single", 8)] {
            if find_switch_argument_indices(&mut sva, args, switch, 0)? {
                d.set_flags(d.flags() | bit);
            }
        }
        // Computes the demolition flags: explode or createRubble contributes 0x1300, createBurntRubble contributes 0x300, and the low byte is the demolish effect ID (parsed as a byte), or else explode + 1.
        let explode = find_switch_argument_indices(&mut sva, args, "explode", 0)?;
        let rubble = find_switch_argument_indices(&mut sva, args, "createRubble", 0)?;
        let mut bits = if rubble || explode { 0x1300u32 } else { 0 };
        if find_switch_argument_indices(&mut sva, args, "createBurntRubble", 0)? {
            bits |= 0x300;
        }
        // The original reads sva[0] even when "-demolishEffectID" has no argument (a stale index
        // of the static sVa); the port panics there.
        let low = if find_switch_argument_indices(&mut sva, args, "demolishEffectID", 0)? {
            u32::from(parse_uint(&args[arg(&sva, 0)])?.trunc::<u8>())
        } else {
            u32::from(explode) + 1
        };
        d.set_demolish_arg(low | bits);
        if find_switch_argument_indices(&mut sva, args, "minDemolishSize", 1)? {
            d.set_min_size(parse_float(&args[arg(&sva, 0)])?);
        }
        if find_switch_argument_indices(&mut sva, args, "maxDemolishSize", 1)? {
            d.set_max_size(parse_float(&args[arg(&sva, 0)])?);
        }
        add(args, d, true)
    }
}

impl SimpleCommandT for GroupScrubberCommand {
    type Parser = EffectsParser;

    /// In an effects block, creates a new scrubber description filled from switches: demolish, burn and toxic (floats truncated to integers); extinguishFire; pauseSim, pauseSimHidden and pauseClock (with life); a message id (with data); blob map h s [r]; and rect map h x z [r]. At least one of those options, or rect, is required, otherwise it fails with 'Need some options for anonymous scrubber effect'. Also handles noNetworks, noFlora, dezone, single, the demolition argument, and min/maxDemolishSize. Then calls `AddAnonDescription(args, desc, true)` and releases the description.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        self.parse_with(args, parser, |a, d, flag| {
            parser.add_anon_description(a, &(d as Rc<dyn ComponentDescription>), flag)
        })
    }
}

simple_command!(
    /// Drops the group attractor command, registered as `automataEffect`.
    GroupAttractorCommand
);

impl GroupAttractorCommand {
    /// Parse body, passing `AddAnonDescription` as the `add` callback (always `true`).
    pub fn parse_with(
        &self,
        args: &mut Vec<EngineString>,
        parser: &EffectsParser,
        add: impl FnOnce(&mut Vec<EngineString>, Rc<AttractorDescription>, bool) -> Result<(), ParseError>,
    ) -> Result<(), ParseError> {
        require_block(&parser.effect_name, "Not in effects block")?;
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 0)?;
        // Creates a new attractor description and takes a reference to it.
        let d = AttractorDescription::new();
        ComponentDescription::add_ref(&*d);
        // Takes the string held by the `EngineString` argument at index `sva[0]`.
        if find_switch_argument_indices(&mut sva, args, "name", 1)? {
            *d.name.borrow_mut() = args[sva[0].wrap::<usize>()].as_str().to_owned();
        } else if find_switch_argument_indices(&mut sva, args, "group", 1)? {
            *d.name.borrow_mut() = args[sva[0].wrap::<usize>()].as_str().to_owned();
            d.is_occupant_group.set(true);
        } else {
            // The original throws with the description AddRef'd and never released (a leak).
            return Err(ParseError::new("Need at least -name or -group for anonymous attractor effect"));
        }
        let r = add(args, d.clone(), true);
        // `jmpq *0x28(%rax)`: Release (slot 5) after AddAnonDescription.
        ComponentDescription::release(&*d);
        r
    }
}

impl SimpleCommandT for GroupAttractorCommand {
    type Parser = EffectsParser;

    /// In an effects block, creates a new attractor description named by `-name n`, or else by `-group g`, which also sets the group flag to true.
    /// If neither is given, fails with "Need at least -name or -group for anonymous attractor effect".
    /// Then calls `AddAnonDescription(args, desc, true)` and releases the description.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        self.parse_with(args, parser, |a, d, flag| {
            parser.add_anon_description(a, &(d as Rc<dyn ComponentDescription>), flag)
        })
    }
}

simple_command!(
    /// Drops the group sequence command.
    GroupSequenceCommand
);

impl GroupSequenceCommand {
    /// Parse body, passing `AddDescription` as the `add` callback.
    pub fn parse_with(
        &self,
        args: &mut Vec<EngineString>,
        parser: &EffectsParser,
        add: impl FnOnce(&mut Vec<EngineString>, Option<&str>, u32, bool) -> Result<(), ParseError>,
    ) -> Result<(), ParseError> {
        require_block(&parser.effect_name, "Not in effects block")?;
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 1)?;
        // Only the trailing `false` flag is meaningful here. The name is `None` because the leftover argument is not read as a name, and the minimum count is 1.
        add(args, None, 1, false)
    }
}

impl SimpleCommandT for GroupSequenceCommand {
    type Parser = EffectsParser;

    /// In an effects block with at least one argument, calls `AddDescription(args, None, 1, false)`: no name, a minimum of 1, and the `false` flag.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        self.parse_with(args, parser, |a, n, k, f| parser.add_description(a, n, k, f))
    }
}

simple_command!(
    /// Drops the group camera command, registered as `cameraEffect`.
    GroupCameraCommand
);

impl GroupCameraCommand {
    /// Parse body, passing `AddAnonDescription` as the `add` callback (always `true`).
    pub fn parse_with(
        &self,
        args: &mut Vec<EngineString>,
        parser: &EffectsParser,
        add: impl FnOnce(&mut Vec<EngineString>, Rc<CameraDescription>, bool) -> Result<(), ParseError>,
    ) -> Result<(), ParseError> {
        require_block(&parser.effect_name, "Not in effects block")?;
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 0)?;
        // Creates a new camera description and takes a reference to it.
        let d = CameraDescription::new();
        ComponentDescription::add_ref(&*d);
        // Ors an immediate mask into the low byte of the flags field, as the `or18` helper does.
        let or18 = |b: u64| d.flags.set(d.flags.get() | b);
        if find_switch_argument_indices(&mut sva, args, "slave", 0)? {
            or18(8);
        }
        if find_switch_argument_indices(&mut sva, args, "target", 0)? {
            or18(4);
        }
        if find_switch_argument_indices(&mut sva, args, "attachRadius", 1)? {
            d.follow_radius.set(parse_float(&args[sva[0].wrap::<usize>()])?);
        }
        if find_switch_argument_indices(&mut sva, args, "zoom", 1)? {
            let v = parse_int(&args[sva[0].wrap::<usize>()])?;
            // Accepts only 1..=5: `v - 1` is compared as unsigned against 5, so anything outside that range fails.
            // Stores `v - 1` truncated to a byte in the zoom field.
            if (v.wrapping_sub(1).cast_unsigned()) >= 5 {
                return Err(ParseError::new(format!("argument out of range: expecting [1..5], got {v}")));
            }
            d.zoom.set(v.wrapping_add(0xff).trunc::<u8>());
            or18(1);
        }
        if find_switch_argument_indices(&mut sva, args, "rotation", 1)? {
            let v = parse_int(&args[sva[0].wrap::<usize>()])?;
            if (v.cast_unsigned()) >= 4 {
                return Err(ParseError::new(format!("argument out of range: expecting [0..3], got {v}")));
            }
            // Known quirk: the rotation is stored in the zoom byte rather than the rotation byte that the camera effect reads. This is kept as-is.
            d.zoom.set(v.trunc::<u8>());
            or18(2);
        }
        let r = add(args, d.clone(), true);
        ComponentDescription::release(&*d);
        r
    }
}

impl SimpleCommandT for GroupCameraCommand {
    type Parser = EffectsParser;

    /// In an effects block, creates a new camera description. `-slave` sets flag 8, `-target` sets flag 4, and `-attachRadius r` sets the attach radius.
    /// `-zoom 1..5` stores zoom minus 1 (flag 1). `-rotation 0..3` sets the rotation (flag 2) and throws if out of range.
    /// Then calls `AddAnonDescription(args, desc, true)` and releases the description.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        self.parse_with(args, parser, |a, d, flag| {
            parser.add_anon_description(a, &(d as Rc<dyn ComponentDescription>), flag)
        })
    }
}

simple_command!(
    /// Drops the group group command.
    GroupGroupCommand
);

impl GroupGroupCommand {
    /// Parse body, passing `ParseDescRecOptions` as the `options` callback.
    pub fn parse_with(
        &self,
        args: &mut Vec<EngineString>,
        parser: &EffectsParser,
        options: impl FnOnce(&mut Vec<EngineString>, &mut DescriptionRec) -> Result<bool, ParseError>,
    ) -> Result<(), ParseError> {
        require_block(&parser.effect_name, "Not in effects block")?;
        let name = first_argument(args)?;
        if let Some(c) = parser.collection()
            && !c.get_effect_description(&name, None)
        {
            return Err(ParseError::new(format!("Unknown visual effect: {name}")));
        }
        let mut rec = group_rec(&name, 2, parser);
        options(args, &mut rec)?;
        push_group_rec(parser, rec);
        Ok(())
    }
}

impl SimpleCommandT for GroupGroupCommand {
    type Parser = EffectsParser;

    /// In an effects block with a collection, the first argument must be a known effect, looked up with `GetEffectDescription` and no out-parameter.
    /// A type 2 record without the systemSequence bit is parsed with `ParseDescRecOptions` and pushed onto the list.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        self.parse_with(args, parser, |a, r| parser.parse_desc_rec_options(a, r))
    }
}

simple_command!(
    /// Drops the light strength command.
    LightStrengthCommand
);

impl SimpleCommandT for LightStrengthCommand {
    type Parser = EffectsParser;

    /// Parses the arguments with `ParseFloat` and replaces the light description's value. No block check is made.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        parse_float_list(args, &mut parser.light.borrow_mut().floats)
    }
}

simple_command!(
    /// Drops the light length command.
    LightLengthCommand
);

impl SimpleCommandT for LightLengthCommand {
    type Parser = EffectsParser;

    /// The first argument is stored as the light's length.
    /// `-fade x` writes to a shake-description field rather than the light's, and the clamp compares it against another shake field. This mismatch is kept as a known quirk.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 1)?;
        parser.light.borrow_mut().float_30 = parse_float(&args[sva[0].wrap::<usize>()])?;
        if find_switch_argument_indices(&mut sva, args, "fade", 1)? {
            parser.shake.borrow_mut().float_4 = parse_float(&args[sva[0].wrap::<usize>()])?;
        }
        let mut s = parser.shake.borrow_mut();
        if s.float_4 > s.float_0 {
            s.float_4 = s.float_0;
        }
        Ok(())
    }
}

simple_command!(
    /// Drops the light color command.
    LightColorCommand
);

impl SimpleCommandT for LightColorCommand {
    type Parser = EffectsParser;

    /// The colors (`ParseColor`) replace the light's color. `color255` and `colour255` scale each component by 1/255. No block check is made.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 1)?;
        parser.light.borrow_mut().vectors.clear();
        for &i in &sva {
            let c = parse_color(&args[i.wrap::<usize>()])?;
            parser.light.borrow_mut().vectors.push(Vector3 { x: c[0], y: c[1], z: c[2] });
        }
        if !ends_255(args) {
            return Ok(());
        }
        for v in &mut parser.light.borrow_mut().vectors {
            v.x *= K_INV_255;
            v.y *= K_INV_255;
            v.z *= K_INV_255;
        }
        Ok(())
    }
}

simple_command!(
    /// Drops the shake length command.
    ShakeLengthCommand
);

impl SimpleCommandT for ShakeLengthCommand {
    type Parser = EffectsParser;

    /// With more than one argument, the shake length is `ParseFloat(args[1])`. `-fade x` sets the fade, which is then clamped to the shake length.
    /// Otherwise fails with "Not enough arguments".
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        if args.len() <= 1 {
            return Err(ParseError::new("Not enough arguments"));
        }
        parser.shake.borrow_mut().float_0 = parse_float(&args[1])?;
        let mut sva = Vec::new();
        if find_switch_argument_indices(&mut sva, args, "fade", 1)? {
            parser.shake.borrow_mut().float_4 = parse_float(&args[sva[0].wrap::<usize>()])?;
        }
        let mut s = parser.shake.borrow_mut();
        if s.float_4 > s.float_0 {
            s.float_4 = s.float_0;
        }
        Ok(())
    }
}

simple_command!(
    /// Drops the shake amplitude command.
    ShakeAmplitudeCommand
);

impl SimpleCommandT for ShakeAmplitudeCommand {
    type Parser = EffectsParser;

    /// The non-switch arguments are parsed with `ParseFloat` and replace the shake amplitude.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        parse_float_list(args, &mut parser.shake.borrow_mut().floats_8)
    }
}

simple_command!(
    /// Drops the shake frequency command.
    ShakeFrequencyCommand
);

impl SimpleCommandT for ShakeFrequencyCommand {
    type Parser = EffectsParser;

    /// The non-switch arguments are parsed with `ParseFloat` and replace the shake frequency.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        parse_float_list(args, &mut parser.shake.borrow_mut().floats_20)
    }
}

simple_command!(
    /// Drops the shake aspect command.
    ShakeAspectCommand
);

impl SimpleCommandT for ShakeAspectCommand {
    type Parser = EffectsParser;

    /// With more than one argument, the shake aspect is `ParseFloat(args[1])`. Otherwise fails with "Not enough arguments".
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        if args.len() <= 1 {
            return Err(ParseError::new("Not enough arguments"));
        }
        parser.shake.borrow_mut().float_38 = parse_float(&args[1])?;
        Ok(())
    }
}

/// Appends to the items of the open sequence description, held in `sequence`. Unlike the original
/// game, which crashes when `sequence` is null, this port panics.
fn push_sequence_item(parser: &EffectsParser, item: ItemRec) {
    let seq = parser.sequence.borrow().clone().expect("cSC4EffectsParser +0x740: no sequence description");
    seq.items.borrow_mut().push(item);
}

simple_command!(
    /// Drops the sequence wait command.
    SequenceWaitCommand
);

impl SimpleCommandT for SequenceWaitCommand {
    type Parser = EffectsParser;

    /// An item with no name and the range (a, b), where b = a when only one argument is given.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 1)?;
        let a = parse_float(&args[sva[0].wrap::<usize>()])?;
        let b = if sva.len() >= 2 { parse_float(&args[sva[1].wrap::<usize>()])? } else { a };
        push_sequence_item(parser, ItemRec { range: Vector2 { x: a, y: b }, name: Vec::new() });
        Ok(())
    }
}

simple_command!(
    /// Drops the sequence play command.
    SequencePlayCommand
);

impl SimpleCommandT for SequencePlayCommand {
    type Parser = EffectsParser;

    /// Uses the first two non-switch arguments. The item is named after the first, with range (a, b), where b = a with two arguments.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 2)?;
        let name = args[sva[0].wrap::<usize>()].as_str().as_bytes().to_vec();
        let a = parse_float(&args[sva[1].wrap::<usize>()])?;
        let b = if sva.len() >= 3 { parse_float(&args[sva[2].wrap::<usize>()])? } else { a };
        push_sequence_item(parser, ItemRec { range: Vector2 { x: a, y: b }, name });
        Ok(())
    }
}

// ---- resource ids and render properties -------------------------------------------------------

simple_command!(
    /// Drops the texture ID command.
    TextureIDCommand
);

impl SimpleCommandT for TextureIDCommand {
    type Parser = EffectsParser;

    /// Requires exactly three arguments, otherwise fails with "Wrong number of arguments".
    /// Then stores `textures[lower(args[1])] = ParseUint(args[2])`.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        if args.len() != 3 {
            return Err(ParseError::new("Wrong number of arguments"));
        }
        let name = lower(&args[1]);
        let id = parse_uint(&args[2])?;
        parser.textures.borrow_mut().insert(name, id);
        Ok(())
    }
}

simple_command!(
    /// Drops the sound ID command.
    SoundIDCommand
);

impl SimpleCommandT for SoundIDCommand {
    type Parser = EffectsParser;

    /// Same as the texture ID command, but stores into the sound map.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        if args.len() != 3 {
            return Err(ParseError::new("Wrong number of arguments"));
        }
        let name = lower(&args[1]);
        let id = parse_uint(&args[2])?;
        parser.sounds.borrow_mut().insert(name, id);
        Ok(())
    }
}

simple_command!(
    /// Drops the render prop command.
    RenderPropCommand
);

impl SimpleCommandT for RenderPropCommand {
    type Parser = EffectsParser;

    /// Requires exactly three arguments, otherwise fails with "Wrong number of arguments".
    /// `args[1]` is looked up as a render property: first as a bool (`SetBoolValue` with `ParseBool`), then as an int (`SetIntValue` with `ParseInt`), then as a float (`SetFloatValue` with `ParseFloat`).
    /// If none match, fails with "Unknown render property". If the property table is missing, this panics.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        if args.len() != 3 {
            return Err(ParseError::new("Wrong number of arguments"));
        }
        let rp = parser.render_properties.borrow().clone().expect("cSC4EffectsParser +0x110: no render properties");
        let name = args[1].as_str();
        let id = rp.bool_property_id_from_name(name);
        if id >= 0 {
            let v = parse_bool(&args[2])?;
            rp.set_bool_value(id.cast_unsigned(), v);
            return Ok(());
        }
        let id = rp.int_property_id_from_name(name);
        if id >= 0 {
            let v = parse_int(&args[2])?;
            rp.set_int_value(id.cast_unsigned(), v);
            return Ok(());
        }
        let id = rp.float_property_id_from_name(name);
        if id < 0 {
            return Err(ParseError::new("Unknown render property"));
        }
        let v = parse_float(&args[2])?;
        rp.set_float_value(id.cast_unsigned(), v);
        Ok(())
    }
}

simple_command!(
    /// Default drop of the test-effect command; nothing extra to release.
    TestEffectCommand
);

/// Identity transform used for the test effect's local transform: flag bytes zeroed, zero rotation with diagonal 1.0, zero translation and scale 1.0.
fn test_effect_identity() -> Transform {
    let mut t = Transform { generation: 0, flags: 0, ..Default::default() };
    t.rot.rows.fill(Vector3 {
        x: ::av_scene3d::utilities::SCENE_K_ZERO,
        y: ::av_scene3d::utilities::SCENE_K_ZERO,
        z: ::av_scene3d::utilities::SCENE_K_ZERO,
    });
    t.rot.rows[0].x = 1.0;
    t.rot.rows[1].y = 1.0;
    t.rot.rows[2].z = 1.0;
    t.trans_scale = [0.0, 0.0, 0.0, 1.0];
    t
}

impl SimpleCommandT for TestEffectCommand {
    type Parser = EffectsParser;

    /// Parses `testEffect name [pos] [-sourceScale s] [-scale s] [-trans v] [-speed f] [-target v] [-hard]`.
    /// Position defaults to (512, 100, 512) with no second word; three numbers give that vector, and two
    /// (x, z) take y as the terrain altitude at (x, z) plus 4.0.
    /// The visual-effect manager must already have the effect, otherwise it fails with 'No such effect'.
    /// The effect is then created and, on success, pushed onto the list `test_effects`.
    /// Source transform: identity rotation, translation at pos, scale sourceScale, flags 2 and 1 (3 when
    /// the scale is not 1.0).
    /// The local transform is reset to identity (always, since its second byte is never zero at this
    /// point) and its first counter is incremented by 1. Then translation `trans` (zero by default) and
    /// scale `scale` are set, the second byte is updated the same way, and the first counter is
    /// incremented by 2.
    /// `-speed` sets float param 0; `-target` sets vector param 5. The transition is 1 with `-hard` (no
    /// argument), otherwise 0, stored as the transition value.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut sva: Vec<i32> = Vec::new();
        find_non_switch_indices(&mut sva, args, 1)?;
        let name = args[sva[0].wrap::<usize>()].as_str().to_owned();
        let (px, py, pz);
        if sva.len() >= 2 {
            let pos = &args[sva[1].wrap::<usize>()];
            if count_arguments(pos)? == 3 {
                let v = parse_vector3(pos)?;
                (px, py, pz) = (v.x, v.y, v.z);
            } else {
                let v = parse_vector2(pos)?;
                let terrain = ctx().try_terrain().expect("SL::spTerrain is null");
                let alt = terrain.get_altitude(v.x, v.y);
                (px, py, pz) = (v.x, alt + 4.0f32, v.y);
            }
        } else {
            (px, py, pz) = (512.0, 100.0, 512.0);
        }
        let source_scale = if find_switch_argument_indices(&mut sva, args, "sourceScale", 1)? {
            parse_float(&args[sva[0].wrap::<usize>()])?
        } else {
            1.0
        };
        let scale = if find_switch_argument_indices(&mut sva, args, "scale", 1)? {
            parse_float(&args[sva[0].wrap::<usize>()])?
        } else {
            1.0
        };
        let k = ::av_scene3d::utilities::SCENE_K_ZERO;
        let (tx, ty, tz) = if find_switch_argument_indices(&mut sva, args, "trans", 1)? {
            let v = parse_vector3(&args[sva[0].wrap::<usize>()])?;
            (v.x, v.y, v.z)
        } else {
            (k, k, k)
        };
        let mgr = parser.manager.borrow().clone().expect("cSC4EffectsParser +0xe8 (manager) is null");
        let name = name.split('\0').next().unwrap_or("").to_owned();
        if !mgr.has_visual_effect(&name) {
            return Err(ParseError::new("No such effect"));
        }
        let mut effect: Option<Rc<dyn VisualEffectInterface>> = None;
        if !mgr.create_visual_effect_by_name(&name, &mut effect) {
            return Ok(());
        }
        let effect = effect.expect("CreateVisualEffect succeeded without an effect");
        parser.test_effects.borrow_mut().push(effect.clone());
        let mut t = test_effect_identity();
        t.trans_scale = [px, py, pz, source_scale];
        // `ucomiss 1.0; setnp; sete`: 1 when the scale is exactly 1.0 (ordered), else 3.
        t.flags = if source_scale == 1.0 { 1 } else { 3 };
        t.generation = 2;
        effect.set_source_transform(&t);
        if t.flags != 0 {
            let f0 = t.generation;
            t = test_effect_identity();
            t.generation = f0.wrapping_add(1);
        }
        t.trans_scale = [tx, ty, tz, scale];
        t.flags = if scale == 1.0 { 1 } else { 3 };
        t.generation = t.generation.wrapping_add(2);
        effect.set_effect_transform(&t);
        if find_switch_argument_indices(&mut sva, args, "speed", 1)? {
            let v = parse_float(&args[sva[0].wrap::<usize>()])?;
            effect.set_float_params(VisualEffectParamType::SPEED, &[v]);
        }
        if find_switch_argument_indices(&mut sva, args, "target", 1)? {
            let v = parse_vector3(&args[sva[0].wrap::<usize>()])?;
            effect.set_vector_params(VisualEffectParamType::TARGET, &[v]);
        }
        let hard = find_switch_argument_indices(&mut sva, args, "hard", 0)?;
        parser.test_effect_transitions.borrow_mut().push(u32::from(hard));
        Ok(())
    }
}

// ---- shake -----------------------------------------------------------------------------------

block_command!(
    /// Drop; releases the block-command base too.
    ShakeEffectCommand
);

impl SimpleCommandT for ShakeEffectCommand {
    type Parser = EffectsParser;

    /// Parses `name [: base]`. Stores the name in `shake_name` and clears `shake`, then sets defaults:
    /// the first value is (5.0, 1.0), one field is 1.0, another is 0, and 1.0 is pushed onto one list
    /// and 60.0 onto another.
    /// A ':' is checked next; the base is looked up from the shake-description collection.
    /// Then starts the block.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        if args.len() <= 1 {
            return Err(ParseError::new("No name specified!"));
        }
        *parser.shake_name.borrow_mut() = args[1].as_str().to_owned();
        {
            let mut s = parser.shake.borrow_mut();
            *s = ShakeDescription::default();
            s.float_0 = 5.0;
            s.float_4 = 1.0;
            s.float_38 = 1.0;
            s.base_table = 0;
            s.floats_8.push(1.0);
            s.floats_20.push(60.0);
        }
        if args.len() >= 3 {
            require_colon(&args[2])?;
        }
        if args.len() >= 4
            && let Some(c) = parser.collection()
        {
            let base = args[3].as_str();
            let mut d = parser.shake.borrow_mut();
            let out = &mut *d;
            if !c.get_shake_description(base, Some(out)) {
                return Err(ParseError::new(format!("Unknown shake definition: {base}")));
            }
        }
        self.block.start_block(parser.as_command_parser());
        Ok(())
    }

    /// Registers the block's sub-commands: length, amplitude, frequency, shakeAspect and table.
    fn register_commands(&self) {
        register(&self.block, "length", ShakeLengthCommand::new());
        register(&self.block, "amplitude", ShakeAmplitudeCommand::new());
        register(&self.block, "frequency", ShakeFrequencyCommand::new());
        register(&self.block, "shakeAspect", ShakeAspectCommand::new());
        register(&self.block, "table", ShakeBaseTableCommand::new());
    }

    fn block(&self) -> Option<&BlockCommand> {
        Some(&self.block)
    }

    /// On end of block, if a collection is present, adds the name and description (`shake`) to it.
    /// Then clears the name.
    fn end_block_t(&self, parser: &EffectsParser) -> Result<(), ParseError> {
        if let Some(c) = parser.collection() {
            let name = parser.shake_name.borrow().clone();
            let d = parser.shake.borrow();
            let desc = &*d;
            c.add_shake_description(&name, desc);
        }
        parser.shake_name.borrow_mut().clear();
        Ok(())
    }
}

simple_command!(
    /// Drop of the shake-base-table command.
    ShakeBaseTableCommand
);

impl SimpleCommandT for ShakeBaseTableCommand {
    type Parser = EffectsParser;

    /// Parses the second argument as a shake base-table type enum, stored in the shake description.
    /// Errors with 'Not enough arguments' when it is missing.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        if args.len() <= 1 {
            return Err(ParseError::new("Not enough arguments"));
        }
        let v = parse_enum(&args[1], K_SHAKE_BASE_TABLE_TYPES, None)?;
        parser.shake.borrow_mut().base_table = v;
        Ok(())
    }
}

// ---- light -----------------------------------------------------------------------------------

block_command!(
    /// Drop; releases the block-command base too.
    LightEffectCommand
);

impl SimpleCommandT for LightEffectCommand {
    type Parser = EffectsParser;

    /// Parses the light-effect header from the non-switch arguments (at least one required). The name is
    /// stored on the parser, and the description (`light`) is reset to empty with one of its fields set
    /// to 2.0.
    /// A second argument must be ':'; a third copies the light description from the collection.
    /// Then starts the block.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        let mut sva = Vec::new();
        find_non_switch_indices(&mut sva, args, 1)?;
        *parser.light_name.borrow_mut() = args[sva[0].wrap::<usize>()].as_str().to_owned();
        *parser.light.borrow_mut() = LightDescription { vectors: Vec::new(), floats: Vec::new(), float_30: 2.0 };
        if sva.len() >= 2 {
            require_colon(&args[sva[1].wrap::<usize>()])?;
        }
        if sva.len() >= 3
            && let Some(c) = parser.collection()
        {
            let base = args[sva[2].wrap::<usize>()].as_str();
            let mut d = parser.light.borrow_mut();
            let out = &mut *d;
            if !c.get_light_description(base, Some(out)) {
                return Err(ParseError::new(format!("Unknown light definition: {base}")));
            }
        }
        self.block.start_block(parser.as_command_parser());
        Ok(())
    }

    /// Registers the block's sub-commands: strength, length, and color, color255, colour and colour255 (each a light-color command).
    fn register_commands(&self) {
        register(&self.block, "strength", LightStrengthCommand::new());
        register(&self.block, "length", LightLengthCommand::new());
        register(&self.block, "color", LightColorCommand::new());
        register(&self.block, "color255", LightColorCommand::new());
        register(&self.block, "colour", LightColorCommand::new());
        register(&self.block, "colour255", LightColorCommand::new());
    }

    fn block(&self) -> Option<&BlockCommand> {
        Some(&self.block)
    }

    /// On end of block, an empty later entry gets 1.0 and an empty first entry gets the default blue
    /// colour. If a collection is present, the name and `light` are added to it. The name is then cleared.
    fn end_block_t(&self, parser: &EffectsParser) -> Result<(), ParseError> {
        {
            let mut l = parser.light.borrow_mut();
            if l.floats.is_empty() {
                l.floats.push(1.0);
            }
            if l.vectors.is_empty() {
                l.vectors.push(K_COLOR_BLUE);
            }
        }
        if let Some(c) = parser.collection() {
            let name = parser.light_name.borrow().clone();
            let d = parser.light.borrow();
            let desc = &*d;
            c.add_light_description(&name, desc);
        }
        parser.light_name.borrow_mut().clear();
        Ok(())
    }
}

// ---- sequence --------------------------------------------------------------------------------

block_command!(
    /// Drop; releases the block-command base too.
    SequenceEffectCommand
);

impl SimpleCommandT for SequenceEffectCommand {
    type Parser = EffectsParser;

    /// The first argument names the block, stored in `sequence_name`. A new sequence description
    /// replaces the one in `sequence` (reference-counted).
    /// Switches: -loop sets flag 1, -noOverlap sets 2, -hardStart sets 4 (in the description's flags).
    /// Then starts the block.
    fn parse_t(&self, args: &mut Vec<EngineString>, parser: &EffectsParser) -> Result<(), ParseError> {
        *parser.sequence_name.borrow_mut() = first_argument(args)?;
        let desc = SequenceDescription::new();
        *parser.sequence.borrow_mut() = Some(desc.clone());
        let mut sva = Vec::new();
        for (switch, bit) in [("loop", 1u32), ("noOverlap", 2), ("hardStart", 4)] {
            if find_switch_argument_indices(&mut sva, args, switch, 0)? {
                desc.flags.set(desc.flags.get() | bit);
            }
        }
        self.block.start_block(parser.as_command_parser());
        Ok(())
    }

    /// Registers the block's sub-commands: wait and play.
    fn register_commands(&self) {
        register(&self.block, "wait", SequenceWaitCommand::new());
        register(&self.block, "play", SequencePlayCommand::new());
    }

    fn block(&self) -> Option<&BlockCommand> {
        Some(&self.block)
    }

    /// On end of block, if a collection is present, adds the name and the sequence description
    /// (`sequence`) to it. Then clears the name and releases the sequence description (set to none first).
    fn end_block_t(&self, parser: &EffectsParser) -> Result<(), ParseError> {
        if let Some(c) = parser.collection() {
            let name = parser.sequence_name.borrow().clone();
            let desc: Option<Rc<dyn ComponentDescription>> =
                parser.sequence.borrow().clone().map(|d| d as Rc<dyn ComponentDescription>);
            c.add_component_description(Some(&name), desc.as_ref());
        }
        parser.sequence_name.borrow_mut().clear();
        let old = parser.sequence.borrow_mut().take();
        drop(old);
        Ok(())
    }
}

#[cfg(test)]
mod tests_script_commands;

#[cfg(test)]
mod effects_resource_command_tests;

#[cfg(test)]
mod test_effect_command_tests;

#[cfg(test)]
mod state_tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn state_record_is_send_and_sync() {
        assert_send_sync::<EffectsParserState>();
    }

    #[test]
    fn defaults_match_constructor() {
        let p = EffectsParser::new();
        assert!(!p.resource_saving());
        assert_eq!(p.resource_key(), [0; 3]);
        assert_eq!(p.effect_flags(), 0);
        assert_eq!(p.start_message(), [0; 3]);
        assert_eq!(p.select_counter(), 0);
        assert!(!p.system_sequence());
    }

    #[test]
    fn accessors_round_trip_without_borrow_conflicts() {
        let p = EffectsParser::new();
        p.set_priority(p.priority() + 5);
        p.set_effect_flags(p.effect_flags() | 0x10);
        p.set_start_message(p.start_message().map(|v| v + 1));
        p.set_tractor_time_scale(p.tractor_time_scale() + 0.5);
        // The constructor starts at priority 1, so adding 5 gives 6.
        assert_eq!(p.priority(), 6);
        assert_eq!(p.effect_flags(), 0x10);
        assert_eq!(p.start_message(), [1; 3]);
    }
}
