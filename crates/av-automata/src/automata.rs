//! Static initialisation of the tuning parameters for these states is still pending.

use av_iface::msg::{self, MessageId, Subscriptions, subscriptions};
use av_iface::prelude::RoleLookup;
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use av_iface::types::tAutomataState;
use av_iface::{
    AEMSEvents_AEMSEventType, AutomataControllerInterface, AutomataControllerManagerInterface,
    AutomataManager_PopulateLayer, AutomataManagerExemplarData, AutomataManagerInterface,
    AutomataScriptSystemInterface, ModelInstanceInterface, OccupantFilterInterface, OccupantGroupTemplate,
    PersistResourceKey, PropertyHolderInterface, PropertyInterface, ResExemplarInterface, TrafficNetworkMapInterface,
    ViewFilterInformation,
};
use framework::DynObj;
use framework::message2::{MessageServer2Interface, TargetRef};

use ::av_lib::load_save_help::{read_s3d_vector3, write_s3d_vector3};
use ::av_lib::response_curve::{CurveControlPoint, ResponseCurve};
use av_iface::types::{AutomataState, AutomataStateBase, Vector3};
use av_iface::types::{GridRect, tDispatchLocation};
use av_iface::{
    AutomataManagerAutomatonPtrHash, BuildingOccupantInterface, NetworkOccupantInterface, OccupantInterface,
};
use av_iface::{
    AutomatonInterface, IStream, ModelInstanceAnimatedInterface, OStream, Object, VisualEffectInterface,
    VisualEffectTransitionType,
};
use av_iface::{BoundingBox, EngineString, Matrix3, Render3DInterface, Transform, tBehaviorTemplate};
use framework::libcxx::UnorderedMap;
use framework::libcxx::{ByAddress, UnorderedSet};
use std::collections::BTreeSet;

/// The value type stored in the spawn-recall map.
#[derive(Clone)]
pub struct SpawnRecallParams {
    /// Four floats, defaulting to 0.2, 0.5, 0.2, 0.5.
    pub spawn_recall_floats: [f32; 4],
    /// The response curve, defaulting to the line from (0, 0) to (1, 1).
    pub curve: av_iface::types::ResponseCurve,
}

impl Default for SpawnRecallParams {
    fn default() -> Self {
        Self::new()
    }
}

impl SpawnRecallParams {
    /// Defaults inserted for a network that has no entry yet.
    pub fn new() -> Self {
        let mut curve = av_iface::types::ResponseCurve::default();
        curve.set_response_curve_data(&[
            av_iface::types::GridPoint { x: 0.0, y: 0.0 },
            av_iface::types::GridPoint { x: 1.0, y: 1.0 },
        ]);
        Self { spawn_recall_floats: [0.2, 0.5, 0.2, 0.5], curve }
    }
}

/// Dropping this struct releases the two maps, the vector and the six curves' vectors, in reverse order.
pub struct AutomataTuningParams {
    /// Eleven ints.
    pub int_params: [u32; 11],
    pub curve_30: ResponseCurve,
    pub float_50: f32,
    pub curve_58: ResponseCurve,
    pub float_78: f32,
    pub curve_80: ResponseCurve,
    pub float_a0: f32,
    pub curve_a8: ResponseCurve,
    pub float_c8: f32,
    pub curve_d0: ResponseCurve,
    pub float_f0: f32,
    /// Loaded with the other tuning parameters; the constructor leaves these at 0.
    pub float_f4: f32,
    pub float_f8: f32,
    pub curve_100: ResponseCurve,
    /// Floats.
    pub floats_120: [f32; 10],
    pub byte_148: u8,
    pub layer_masks: [i32; 2],
    /// Two bytes. One 2-byte store in the constructor; two single-byte property reads in `ReadTuningParameters`.
    pub bytes_154: [u8; 2],
    /// A list of floats, zeroed by the constructor and resized in `ReadTuningParameters`.
    pub floats_158: Vec<f32>,
    pub float_170: f32,
    /// One 2-byte store in the constructor.
    pub bytes_174: [u8; 2],
    pub value_178: u32,
    /// One 2-byte store in the constructor.
    pub bytes_17c: [u8; 2],
    pub float_180: f32,
    /// Six floats. `ReadTuningParameters` fills them in order; the constructor zeroes the fifth.
    pub floats_184: [f32; 6],
    /// Range minimum and maximum, set by `ReadTuningParameters`; zero from the constructor.
    pub range_min_19c: f32,
    pub range_max_1a0: f32,
    /// Floats.
    pub floats_1a4: [f32; 7],
    /// Bytes: a byte, an unaligned 4-byte store, and a byte.
    pub bytes_1c0: [u8; 6],
    pub ints_1c8: [u32; 3],
    /// Floats; the constructor sets the first three.
    pub sim_speed_modifiers: [f32; 4],
    pub byte_1e4: u8,
    pub float_1e8: f32,
    pub float_1ec: f32,
    pub byte_1f0: u8,
    pub float_1f4: f32,
    pub player_drive_max_count: u32,
    /// Set in `ReadTuningParameters` to one divided by the tick count.
    pub inverse_tick_count: f32,
    /// A map from unsigned ints to `ResponseCurve`s, with a maximum load factor of 1.0.
    pub clock_curves: UnorderedMap<u32, ResponseCurve>,
    pub clock_enabled: u8,
    pub mask_22c: i32,
    /// Spawn-recall parameters keyed by network type, with a max load factor of 1.0.
    pub spawn_recall_params: UnorderedMap<u32, SpawnRecallParams>,
}

impl AutomataTuningParams {
    /// Sets the defaults. Each of the six curves gets the same two points, (0, 0.5) twice, set via `SetResponseCurveData`, each followed by its float.
    pub fn new() -> Self {
        let l72 = [CurveControlPoint { x: 0.0, y: 0.5 }, CurveControlPoint { x: 0.0, y: 0.5 }];
        let curve = || {
            let mut c = ResponseCurve::new();
            c.set_data(&l72);
            c
        };
        Self {
            int_params: [300, 100, 120, 10, 30, 300, 5, 10, 5, 10, 100],
            curve_30: curve(),
            float_50: 3.0,
            curve_58: curve(),
            float_78: 0.5,
            curve_80: curve(),
            float_a0: f32::from_bits(0x3dcccccd),
            curve_a8: curve(),
            float_c8: f32::from_bits(0x3dcccccd),
            curve_d0: curve(),
            float_f0: 3.0,
            float_f4: 0.0,
            float_f8: 0.0,
            curve_100: curve(),
            // Ends with the pair 0.5, 0.7; the 0.5 must not be dropped.
            floats_120: [10.0, 1.0, 5.0, 5.0, 5.0, 1.0, 0.7, 150.0, 0.5, 0.7],
            byte_148: 2,
            layer_masks: [-1, -1],
            bytes_154: [2, 3],
            floats_158: Vec::new(),
            float_170: 1.0,
            bytes_174: [3, 3],
            value_178: 150,
            bytes_17c: [4, 1],
            // The third and fourth entries of `floats_184` are first zeroed, then set.
            float_180: 1.0,
            floats_184: [7.0, 6.0, 1.0, f32::from_bits(0x3f19999a), 0.0, f32::from_bits(0x42960000)],
            range_min_19c: 0.0,
            range_max_1a0: 0.0,
            floats_1a4: [
                -0.5,
                0.5,
                0.0,
                0.0,
                f32::from_bits(0x3f490fdb),
                f32::from_bits(0x3e99999a),
                f32::from_bits(0x3c23d70a),
            ],
            // 3, then 50857226 (0x0308050a) starting one byte into `bytes_1c0`, then 8.
            bytes_1c0: [3, 0x0a, 0x05, 0x08, 0x03, 8],
            // 644245094540 at the start of `ints_1c8` (140, 150), then 40.
            ints_1c8: [140, 150, 40],
            sim_speed_modifiers: [f32::from_bits(0x3e800000), 1.0, 2.0, 0.0],
            byte_1e4: 0,
            float_1e8: 0.0,
            float_1ec: 0.0,
            byte_1f0: 5,
            float_1f4: f32::from_bits(0x3dcccccd),
            player_drive_max_count: 100,
            inverse_tick_count: 0.0,
            clock_curves: UnorderedMap::new(),
            clock_enabled: 1,
            mask_22c: -1,
            spawn_recall_params: UnorderedMap::new(),
        }
    }
}

impl Default for AutomataTuningParams {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------------------------
// The tAutomataState subclasses (sheet R3-O1-06). Each one embeds the base (`AutomataStateBase`,
// av_iface) and overrides the slots of the vtable; the base methods are called non-virtually, as
// `tAutomataState::Write`/`Read` in the original. Field names are the offsets.
// ---------------------------------------------------------------------------------------------

macro_rules! state_base {
    () => {
        fn base(&self) -> &AutomataStateBase {
            &self.base
        }
        fn base_mut(&mut self) -> &mut AutomataStateBase {
            &mut self.base
        }
    };
}

// Writes a bool to the output stream as one uint8.
pub(crate) fn write_bool(os: &dyn OStream, b: bool) {
    os.set_uint8(u8::from(b));
}

// Reads one uint8 and sets the bool to whether it is nonzero. If the read fails, the bool is set to false.
pub(crate) fn read_bool(is: &dyn IStream, b: &mut bool) {
    let mut t = 0u8;
    is.get_uint8(&mut t);
    *b = t != 0;
}

// WriteSerializable(OStream&, Object const*) is av_lib's
// `load_save::sc4_write_gz_serializable`; the stream goes up to its Object.
pub(crate) fn write_gz_serializable<U: Object + ?Sized>(os: &dyn OStream, obj: Option<&Rc<U>>) -> bool {
    ::av_lib::load_save::write_serializable_rc(os, obj)
}

/// Interface ID requested when reading the attach-animation state; it identifies the animated model instance interface.
pub const IID_ATTACH_ANIM_MODEL: u32 = 0xa818edd8;
/// Interface ID requested when reading the chase state. It resolves to the base automaton interface.
pub const IID_CHASE_AUTOMATON: u32 = 0xa9b40f05;

/// Default creation routine for automata states; no subclass overrides it.
pub fn create_automata_state(id: u32) -> Rc<RefCell<tAutomataState>> {
    fn rc<T: AutomataState>(mut s: T, id: u32) -> Rc<RefCell<tAutomataState>> {
        s.base_mut().qword_8 = u64::from(id);
        Rc::new(RefCell::new(s))
    }
    match id {
        // Sets `value_38` and `value_3c` to -1.
        8 => rc(AutomataStateRiotLeader { value_38: -1, value_3c: -1, ..Default::default() }, id),
        52 => rc(AutomataStateChase::default(), id),
        11 => rc(AutomataStateRandomWalk::default(), id),
        14 => rc(AutomataStatePlummet::default(), id),
        15 => rc(AutomataStatePlopJump::default(), id),
        16 => rc(AutomataStatePlayerDrive::default(), id),
        17 => rc(AutomataStateBumped::default(), id),
        19 => rc(AutomataStateAttachAnim::default(), id),
        20 => rc(AutomataStateCollide::default(), id),
        // Sets `float_38` to 0.0 and the next float to 1.0, zeroes the next two 64-bit fields,
        // then sets the field after them to 1.0.
        21 => rc(
            AutomataStatePullOver {
                float_38: 0.0,
                heading: [1.0, 0.0, 0.0],
                side_vector: [0.0, 0.0, 1.0],
                ..Default::default()
            },
            id,
        ),
        _ => rc(AutomataStateBase::default(), id),
    }
}

/// tAutomataStateRandomWalk (Shutdown is the base's).
#[derive(Default)]
pub struct AutomataStateRandomWalk {
    pub base: AutomataStateBase,
    pub heading: Vector3,
    pub turn_timer: f32,
    pub pause_timer: f32,
    /// Cleared when the automaton enters a state.
    pub idle_flag: u8,
}

impl AutomataState for AutomataStateRandomWalk {
    state_base!();

    /// Writes the base state, then the three float values, and returns true if the stream reports no error.
    fn write(&self, os: &dyn OStream) -> bool {
        if !self.base.write(os) {
            return false;
        }
        write_s3d_vector3(os, &self.heading);
        os.set_float32(self.turn_timer);
        os.set_float32(self.pause_timer);
        !os.get_error()
    }

    /// Mirror of write: reads the same fields in the same order.
    fn read(&mut self, is: &dyn IStream) -> bool {
        if !self.base.read(is) {
            return false;
        }
        read_s3d_vector3(is, &mut self.heading);
        is.get_float32(&mut self.turn_timer);
        is.get_float32(&mut self.pause_timer);
        !is.get_error()
    }
}

/// tAutomataStateRiotLeader.
#[derive(Default)]
pub struct AutomataStateRiotLeader {
    pub base: AutomataStateBase,
    pub value_38: i32,
    pub value_3c: i32,
    pub byte_40: u8,
}

impl AutomataState for AutomataStateRiotLeader {
    state_base!();

    /// Writes the base state, then two signed 32-bit values and one byte; returns true if the stream reports no error.
    fn write(&self, os: &dyn OStream) -> bool {
        if !self.base.write(os) {
            return false;
        }
        os.set_sint32(self.value_38);
        os.set_sint32(self.value_3c);
        os.set_uint8(self.byte_40);
        !os.get_error()
    }

    fn read(&mut self, is: &dyn IStream) -> bool {
        if !self.base.read(is) {
            return false;
        }
        is.get_sint32(&mut self.value_38);
        is.get_sint32(&mut self.value_3c);
        is.get_uint8(&mut self.byte_40);
        !is.get_error()
    }
}

/// tAutomataStatePlopJump.
#[derive(Default)]
pub struct AutomataStatePlopJump {
    pub base: AutomataStateBase,
    pub floor_height: f32,
    pub vertical_speed: f32,
}

impl AutomataState for AutomataStatePlopJump {
    state_base!();

    fn write(&self, os: &dyn OStream) -> bool {
        if !self.base.write(os) {
            return false;
        }
        os.set_float32(self.floor_height);
        os.set_float32(self.vertical_speed);
        !os.get_error()
    }

    fn read(&mut self, is: &dyn IStream) -> bool {
        if !self.base.read(is) {
            return false;
        }
        is.get_float32(&mut self.floor_height);
        is.get_float32(&mut self.vertical_speed);
        !is.get_error()
    }
}

/// tAutomataStatePlummet.
#[derive(Default)]
pub struct AutomataStatePlummet {
    pub base: AutomataStateBase,
    pub float_38: f32,
    pub float_3c: f32,
    pub start_height: f32,
    pub float_44: f32,
    pub float_48: f32,
    /// The splash visual effect, if any; cleared when read.
    pub splash_effect: Option<Rc<dyn av_iface::VisualEffectInterface>>,
}

impl AutomataState for AutomataStatePlummet {
    state_base!();

    /// Writes five float32 fields in a fixed order, and returns true if the stream reports no error.
    fn write(&self, os: &dyn OStream) -> bool {
        if !self.base.write(os) {
            return false;
        }
        os.set_float32(self.float_38);
        os.set_float32(self.float_44);
        os.set_float32(self.start_height);
        os.set_float32(self.float_3c);
        os.set_float32(self.float_48);
        !os.get_error()
    }

    /// Reads the five floats in the same order, then clears the splash effect.
    fn read(&mut self, is: &dyn IStream) -> bool {
        if !self.base.read(is) {
            return false;
        }
        is.get_float32(&mut self.float_38);
        is.get_float32(&mut self.float_44);
        is.get_float32(&mut self.start_height);
        is.get_float32(&mut self.float_3c);
        is.get_float32(&mut self.float_48);
        self.splash_effect = None;
        !is.get_error()
    }
}

/// tAutomataStatePullOver.
#[derive(Default)]
pub struct AutomataStatePullOver {
    pub base: AutomataStateBase,
    pub float_38: f32,
    /// The heading used by the pull-over; not serialized.
    pub heading: [f32; 3],
    pub side_vector: [f32; 3],
}

impl AutomataState for AutomataStatePullOver {
    state_base!();

    fn write(&self, os: &dyn OStream) -> bool {
        if !self.base.write(os) {
            return false;
        }
        os.set_float32(self.float_38);
        !os.get_error()
    }

    fn read(&mut self, is: &dyn IStream) -> bool {
        if !self.base.read(is) {
            return false;
        }
        is.get_float32(&mut self.float_38);
        !is.get_error()
    }
}

/// The state for the player-driven automaton. The fields between the base state and the command
/// press times are not touched by these methods; the automaton's player-drive code owns them.
#[derive(Default)]
pub struct AutomataStatePlayerDrive {
    pub base: AutomataStateBase,
    pub speed_38: f32,
    /// The current speed, as updated during player driving.
    pub speed: f32,
    /// Set to 0 on entering state 16, along with a second value taken from the nearest group's player-drive parameters, or 1.0 when no group up the parent chain has them.
    pub value_40: f32,
    pub value_44: f32,
    /// Set on entering the state: the orientation, then the position minus the orientation scaled by a length value times 0.5, then the orientation again, then 0.
    pub orientation_48: [f32; 3],
    pub position_54: [f32; 3],
    pub orientation_60: [f32; 3],
    pub value_6c: u32,
    /// The damage, updated when a collision is resolved and after damage is applied.
    pub damage: u32,
    /// The traffic effect (type 5), created on entering the state from the manager's effect manager and stopped on exit.
    pub traffic_effect: Option<Rc<RefCell<crate::traffic_automata::TrafficEffect>>>,
    /// The accident returned by the traffic manager when damage is applied.
    pub accident: Option<Rc<RefCell<crate::traffic_automata::TrafficEffect>>>,
    /// The dynamic particle system, initialised on entering the state.
    pub particle_system: Option<Rc<::av_effects::dynamic_particle_effect::DynamicParticleSystem>>,
    /// The particle handle returned when a particle is added on entering the state; the player-drive tick moves it.
    pub particle: Option<::av_effects::dynamic_particle_effect::ParticleRef>,
    /// The visual effect for damage, used by `UpdateAfterDamage`.
    pub damage_effect: Option<Rc<dyn av_iface::VisualEffectInterface>>,
    /// The network the car is on; holds a reference to it.
    pub network: Option<Rc<dyn av_iface::NetworkOccupantInterface>>,
    /// Thirteen floats, set to -1.0 by Read.
    pub command_press_times: [f32; 13],
    /// One byte per command. Exiting the state clears entries 0 and 4, entries 5 to 8 (as a single 32-bit value), and entry 9.
    pub command_flags: [u8; 13],
    /// Mouse position recorded while driving.
    pub mouse_x: i32,
    pub mouse_y: i32,
    /// The helicopter's spotlight target. Translating player-drive commands copies the point picked under the mouse into it, and updating the spotlight writes it.
    pub spotlight_target: [f32; 3],
    /// Read as a bool by the player-drive speed update.
    pub speed_flag: u8,
    /// Toggled between 0 and 1 by the player-drive key handler when key 9 is pressed.
    pub toggle_255: u8,
    /// The command block in slot 128, which `TranslatePlayerDriveCommands` works on. Unlike the
    /// original game, which passes the whole state, `DoPlayerDriveTick` copies `fa8` into
    /// `cmds.fa8` before the call and back after it, so `fa8` remains the one the rest of the code
    /// reads.
    pub cmds: PlayerDriveCommands,
    /// Occupant-manager cell containing the position, set by the player-drive tick.
    pub cell_x: i32,
    pub cell_z: i32,
    /// Thirteen ints zeroed when entering this state.
    pub ints_120: [i32; 13],
    /// The 8 bytes `HandleEnterState` sets to -1.
    pub value_258: u64,
    /// Helicopter angle in radians, converted from the helicopter type's stored value. The gauge at index 0 receives this value times yaw × 0.01.
    pub angle_260: f32,
    /// Thirteen floats for the drive UI's (min, max, value) gauges. The tank state entry writes indices 4 through 12; the drive view update reads all thirteen into its knobs.
    pub gauges: [f32; 13],
}

impl AutomataState for AutomataStatePlayerDrive {
    state_base!();

    /// Shuts down like the base state: releases the stored reference (cleared), then stops the sound effect if its handle is not 0.
    fn shutdown(&mut self, automaton: &dyn AutomatonInterface) {
        self.base.controller = None;
        if self.base.sfx_handle == 0 {
            return;
        }
        automaton.stop_sfx(self.base.sfx_handle);
    }

    fn write(&self, os: &dyn OStream) -> bool {
        if !self.base.write(os) {
            return false;
        }
        os.set_float32(self.speed_38);
        !os.get_error()
    }

    /// Reads one field, then sets the thirteen floats to -1.0.
    fn read(&mut self, is: &dyn IStream) -> bool {
        if !self.base.read(is) {
            return false;
        }
        is.get_float32(&mut self.speed_38);
        for v in &mut self.command_press_times {
            *v = f32::from_bits(0xbf800000);
        }
        !is.get_error()
    }
}

/// tAutomataStateBumped.
#[derive(Default)]
pub struct AutomataStateBumped {
    pub base: AutomataStateBase,
    pub vector_38: Vector3,
    pub vector_44: Vector3,
    pub vector_50: Vector3,
    pub vector_5c: Vector3,
}

impl AutomataState for AutomataStateBumped {
    state_base!();

    /// Writes the bumped state's four vectors in order.
    fn write(&self, os: &dyn OStream) -> bool {
        if !self.base.write(os) {
            return false;
        }
        write_s3d_vector3(os, &self.vector_38);
        write_s3d_vector3(os, &self.vector_44);
        write_s3d_vector3(os, &self.vector_50);
        write_s3d_vector3(os, &self.vector_5c);
        !os.get_error()
    }

    fn read(&mut self, is: &dyn IStream) -> bool {
        if !self.base.read(is) {
            return false;
        }
        read_s3d_vector3(is, &mut self.vector_38);
        read_s3d_vector3(is, &mut self.vector_44);
        read_s3d_vector3(is, &mut self.vector_50);
        read_s3d_vector3(is, &mut self.vector_5c);
        !is.get_error()
    }
}

/// Holds the visual effect created when the automaton joins the collision system, via the effects manager.
#[derive(Default)]
pub struct AutomataStateCollide {
    pub base: AutomataStateBase,
    pub collide_effect: Option<Rc<dyn VisualEffectInterface>>,
}

impl AutomataState for AutomataStateCollide {
    state_base!();

    /// Stops the effect with `Stop(1, hard)` and releases it (cleared), then does the base shutdown.
    fn shutdown(&mut self, automaton: &dyn AutomatonInterface) {
        if let Some(e) = self.collide_effect.take() {
            e.stop(VisualEffectTransitionType::HARD);
            drop(e);
        }
        self.base.controller = None;
        if self.base.sfx_handle == 0 {
            return;
        }
        automaton.stop_sfx(self.base.sfx_handle);
    }

    /// Writes the base state; returns true when the stream reports no error.
    fn write(&self, os: &dyn OStream) -> bool {
        if !self.base.write(os) {
            return false;
        }
        !os.get_error()
    }

    fn read(&mut self, is: &dyn IStream) -> bool {
        if !self.base.read(is) {
            return false;
        }
        !is.get_error()
    }
}

/// tAutomataStateAttachAnim.
#[derive(Default)]
pub struct AutomataStateAttachAnim {
    pub base: AutomataStateBase,
    /// An animated 3D model instance. Write passes the whole object to the serializer; a trait object
    /// is already the whole object.
    pub model: Option<Rc<dyn ModelInstanceAnimatedInterface>>,
    pub flag: bool,
    pub play_mode: u16,
}

impl AutomataState for AutomataStateAttachAnim {
    state_base!();

    /// Writes the base state, the serializable value, a 16-bit value and a bool; returns true when the stream reports no error.
    fn write(&self, os: &dyn OStream) -> bool {
        if !self.base.write(os) {
            return false;
        }
        write_gz_serializable(os, self.model.as_ref());
        os.set_uint16(self.play_mode);
        write_bool(os, self.flag);
        !os.get_error()
    }

    /// Clears and releases the old serializable value, then reads a new one into it. Stores a 16-bit value read into a local (0 if the read fails), then reads a bool; returns true when the stream reports no error.
    fn read(&mut self, is: &dyn IStream) -> bool {
        if !self.base.read(is) {
            return false;
        }
        self.model = None;
        self.model = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
        let mut l34 = 0u16;
        is.get_uint16(&mut l34);
        self.play_mode = l34;
        read_bool(is, &mut self.flag);
        !is.get_error()
    }
}

/// The state for chasing another automaton. It holds the automaton being chased.
#[derive(Default)]
pub struct AutomataStateChase {
    pub base: AutomataStateBase,
    pub target: Option<Rc<dyn AutomatonInterface>>,
}

impl AutomataState for AutomataStateChase {
    state_base!();

    /// Writes the base state and the serializable value; returns true when the stream reports no error.
    fn write(&self, os: &dyn OStream) -> bool {
        if !self.base.write(os) {
            return false;
        }
        write_gz_serializable(os, self.target.as_ref());
        !os.get_error()
    }

    /// Clears and releases the old serializable value, then reads a new one of the expected type into it; returns true when the stream reports no error.
    fn read(&mut self, is: &dyn IStream) -> bool {
        if !self.base.read(is) {
            return false;
        }
        self.target = None;
        self.target = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
        !is.get_error()
    }
}

// The base of every automata manager (traffic, aircraft, watercraft...). Derived managers embed `AutomataManager` and implement `AutomataManagerInterface`; base bodies take `this: &dyn AutomataManagerInterface` wherever they make a virtual call on this.

thread_local! {
    /// Initialised with the default tuning parameters. Held in an `Rc` so a manager can share it and hand out a borrow tied to itself via [`tuning_params_handle`].
    static TUNING_PARAMS: Rc<RefCell<AutomataTuningParams>> = Rc::new(RefCell::new(AutomataTuningParams::new()));
    static SIM_SPEED_PAUSED: Cell<bool> = const { Cell::new(false) };
    static PLAYER_DRIVE_VIEW: RefCell<Option<Rc<dyn PlayerDriveView>>> = const { RefCell::new(None) };
}

pub fn with_tuning_params<R>(f: impl FnOnce(&mut AutomataTuningParams) -> R) -> R {
    TUNING_PARAMS.with(|p| f(&mut p.borrow_mut()))
}

/// The manager keeps this handle, and `traffic_automata::AutomataManagerBase::tuning_params` borrows it for as long as `&self` lives.
pub fn tuning_params_handle() -> Rc<RefCell<AutomataTuningParams>> {
    TUNING_PARAMS.with(Rc::clone)
}

pub fn sim_speed_paused() -> bool {
    SIM_SPEED_PAUSED.with(std::cell::Cell::get)
}

pub fn set_sim_speed_paused(v: bool) {
    SIM_SPEED_PAUSED.with(|c| c.set(v));
}

/// What the managers read of ViewInputControlPlayerDrive (no struct in the port yet).
pub trait PlayerDriveView {
    /// The automaton being driven.
    fn driven_automaton(&self) -> Option<Rc<dyn AutomatonInterface>>;
}

pub fn player_drive_view() -> Option<Rc<dyn PlayerDriveView>> {
    PLAYER_DRIVE_VIEW.with(|c| c.borrow().clone())
}

pub fn set_sp_player_drive_view(v: Option<Rc<dyn PlayerDriveView>>) {
    PLAYER_DRIVE_VIEW.with(|c| *c.borrow_mut() = v);
}

/// The message types Init registers with the message service and Shutdown removes, in the same order.
pub const AUTOMATA_MANAGER_MESSAGES: Subscriptions = subscriptions![
    msg::ViewChanged,
    msg::ViewRotated,
    msg::PreViewFilterChange,
    msg::CityPostInit,
    msg::CityPreShutdown,
    msg::OccupantInserted,
    msg::OccupantRemoved,
    msg::BuildingCompletion,
    msg::EmergencyPause,
    msg::AutomataControllerRemoved,
    msg::EffectsParsed,
    msg::ScrollBegin,
    msg::ScrollEnd,
    msg::OccupantGroupAdded,
];

/// The tuning exemplar that `ReadTuningParameters` loads: type 0x6534284a, group 0xa998d30b, instance 1 (-6225994438943692726).
pub const TUNING_EXEMPLAR_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534284a, group_id: 0xa998d30b, instance_id: 1 };
/// IID `ReadTuningParameters` asks spRM->GetResource for (`-1524539147`).
pub const IID_TUNING_EXEMPLAR: u32 = 0xa52160f5;
/// The resource type `ScanExemplars` lists (`1697917002`).
pub const AUTOMATA_EXEMPLAR_TYPE: u32 = 0x6534284a;

use av_iface::get_property_value as prop_f32;

use av_iface::get_property_value as prop_u32;

use av_iface::get_property_value as prop_u8;

fn prop_bool(h: &dyn PropertyHolderInterface, id: u32, out: &mut u8) -> bool {
    match h.get_property(id) {
        Some(p) => {
            let mut b = *out != 0;
            let r = p.get_property_value().get_val_bool(&mut b) & 0xff != 0;
            *out = u8::from(b);
            r
        }
        None => false,
    }
}

fn set_response_curve_data_from_property(c: &mut ResponseCurve, p: &Rc<dyn PropertyInterface>) -> bool {
    c.set_response_curve_data_from_property(Some(&**p))
}

pub fn read_tuning_clock(h: &dyn PropertyHolderInterface, id: u32, layer: AutomataManager_PopulateLayer) {
    with_tuning_params(|tp| read_tuning_clock_into(tp, h, id, layer));
}

/// Reads spawn/recall parameters for one network. Finds the network's entry in the tuning parameters' per-network table (keyed by the network type's hash), inserting defaults when it is missing. With the property `id`, reads its four floats without checking the count; with `id + 0x100`, reads the response curve.
pub fn read_spawn_recall_parameters(h: &dyn PropertyHolderInterface, id: u32, network: u32) {
    with_tuning_params(|tp| {
        if tp.spawn_recall_params.get(&network).is_none() {
            tp.spawn_recall_params.insert(network, SpawnRecallParams::new());
        }
        let p = tp.spawn_recall_params.get_mut(&network).expect("sTuningParams+0x230");
        if let Some(prop) = h.get_property(id) {
            let v = prop.get_property_value();
            let d = v.float32_values();
            // A short array reads as 0.
            for i in 0..4 {
                p.spawn_recall_floats[i] = d.get(i).copied().unwrap_or_default();
            }
        }
        if let Some(prop) = h.get_property(id.wrapping_add(0x100)) {
            p.curve.set_response_curve_data_from_property(Some(&*prop));
        }
    });
}

pub fn calculate_sim_speed_modifier() -> bool {
    calculate_sim_speed_modifier_impl()
}

/// Returns the first of the city's vehicle, pedestrian, aircraft and watercraft managers whose `CanCreateGroup` accepts the group. If none does, the last one asked (the watercraft manager, possibly absent) is returned anyway; this fallback is kept as-is. A warning is built for that case but never shown.
pub fn get_automata_manager_for_group(group: u32) -> Option<Rc<dyn AutomataManagerInterface>> {
    let city = ctx().city();
    let m = city.get_vehicle_manager();
    if m.as_ref().is_some_and(|m| m.can_create_group(group)) {
        return m;
    }
    let m = city.get_pedestrian_manager();
    if m.as_ref().is_some_and(|m| m.can_create_group(group)) {
        return m;
    }
    let m = city.get_aircraft_manager();
    if m.as_ref().is_some_and(|m| m.can_create_group(group)) {
        return m;
    }
    city.get_watercraft_manager()
}

/// Callback for each exemplar key in the scan; the `void*` argument is the manager. Fetches the exemplar from the resource manager and returns false if it is missing. When its 'Exemplar Type' (property 0x10) matches the manager's exemplar type, a zeroed tExemplarData is appended to the exemplar list, its object field is set to the exemplar with an added reference, `InitExemplarData` fills it in, and its index is recorded under each of its groups. Returns true, since the resource manager keeps a reference to the exemplar.
/// The object field is a raw u64 holding the exemplar's address; the added reference is the registry's, see [`register_exemplar_object`], which `CreateAutomatonInternal` reads back.
pub fn enum_automaton_exemplar(
    key: &PersistResourceKey,
    m: &AutomataManager,
    this: &dyn AutomataManagerInterface,
) -> bool {
    let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM");
    let Some(res) = rm.get_resource(key, IID_TUNING_EXEMPLAR) else { return false };
    let Some(ex) = res.role::<dyn ResExemplarInterface>() else { return false };
    let h = ex.as_isc_property_holder().expect("cISCResExemplar slot 6");
    let mut ty = 0u32;
    if !prop_u32(&*h, 0x10, &mut ty) || ty != m.rd(|s| s.exemplar_type) {
        return true;
    }
    let mut e = AutomataManagerExemplarData {
        filter_a: 0,
        filter_b: 0,
        filter_c: 0,
        layer_mask: 0,
        model_key: PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 },
        name: EngineString::default(),
        automaton_param_48: register_exemplar_object(&ex),
        sets_automaton_flag: 0,
        zeroed_54: 0,
        a58: [0; 10],
        occupant_count: 0,
        default_group: 0,
    };
    let index = m.exemplar_data.borrow().len().trunc::<u32>();
    this.init_exemplar_data(&mut e, Some(&ex));
    let groups: Vec<u32> = e.a58.iter().take(e.occupant_count as usize).copied().collect();
    m.exemplar_data.borrow_mut().push(Rc::new(e));
    for g in groups {
        m.exemplar_data_map.borrow_mut().entry(g).or_default().push(index);
    }
    true
}

/// One of the `GetProperty` + `GetPropertyValue` + `RefUint8` pairs of `ReadTuningParameters`:
/// the two first bytes of the property, when it exists.
fn prop_u8_pair(h: &dyn PropertyHolderInterface, id: u32) -> Option<[u8; 2]> {
    let p = h.get_property(id)?;
    let v = p.get_property_value();
    let d = v.uint8_values();
    // A short array reads as 0.
    let first = d.first().copied().unwrap_or_default();
    let second = d.get(1).copied().unwrap_or_default();
    Some([first, second])
}

/// `RefUint32` of the property: the two first values.
fn prop_u32_pair(h: &dyn PropertyHolderInterface, id: u32) -> Option<[u32; 2]> {
    let p = h.get_property(id)?;
    let v = p.get_property_value();
    let d = v.uint32_values();
    // A short array reads as 0.
    let first = d.first().copied().unwrap_or_default();
    let second = d.get(1).copied().unwrap_or_default();
    Some([first, second])
}

/// The bitmask loops of `ReadTuningParameters`: -1 without the property; else the OR of
/// `1 << (b - 1)` over the bytes, and -1 as soon as a byte is 0.
fn prop_layer_mask(h: &dyn PropertyHolderInterface, id: u32) -> i32 {
    let Some(p) = h.get_property(id) else { return -1 };
    let v = p.get_property_value();
    let d = v.uint8_values();
    let mut mask = 0i32;
    if v.get_count() != 0 {
        let mut i = 0u32;
        loop {
            let b = d[i as usize];
            if b == 0 {
                return -1;
            }
            mask |= 1i32.wrapping_shl(u32::from(b).wrapping_sub(1));
            i += 1;
            if i >= v.get_count() {
                break;
            }
        }
    }
    mask
}

/// The two-float range properties of `ReadTuningParameters` (such as `range_min_19c` and
/// `range_max_1a0`): the first value or `lo`, the second or `hi` (when there are at least two
/// values).
fn prop_range(h: &dyn PropertyHolderInterface, id: u32, lo: f32, hi: f32) -> Option<(f32, f32)> {
    let p = h.get_property(id)?;
    let v = p.get_property_value();
    let d = v.float32_values();
    let a = if v.get_count() == 0 { lo } else { d[0] };
    let b = if v.get_count() >= 2 { d[1] } else { hi };
    Some((a, b))
}

/// Loads the tuning exemplar (`TUNING_EXEMPLAR_KEY`) from the resource manager into the tuning parameters. Does nothing without the resource manager or the exemplar. The exemplar's reference is released before the properties are read from property 0x89aec88b onward, since the resource manager keeps the exemplar in use.
pub fn read_tuning_parameters() {
    let Some(rm) = ::av_res::exemplar_cache::sp_rm_slots() else { return };
    let Some(res) = rm.get_resource(&TUNING_EXEMPLAR_KEY, IID_TUNING_EXEMPLAR) else { return };
    let Some(ex) = res.role::<dyn ResExemplarInterface>() else { return };
    let Some(h) = ex.as_isc_property_holder() else { return };
    let h: &dyn PropertyHolderInterface = &*h;
    with_tuning_params(|tp| {
        let curve = |c: &mut ResponseCurve, id: u32| {
            if let Some(p) = h.get_property(id) {
                set_response_curve_data_from_property(c, &p);
            }
        };
        curve(&mut tp.curve_30, 0x4998c89c);
        prop_f32(h, 0x4998c89e, &mut tp.float_50);
        curve(&mut tp.curve_100, 0x4998c901);
        prop_f32(h, 0x4998c903, &mut tp.floats_120[0]);
        curve(&mut tp.curve_58, 0x4a511873);
        // The same id as the earlier lookup (0x4998c89e), as in the original.
        prop_f32(h, 0x4998c89e, &mut tp.float_78);
        curve(&mut tp.curve_80, 0x0a51188a);
        prop_f32(h, 0xea511de0, &mut tp.float_a0);
        curve(&mut tp.curve_a8, 0x2a511893);
        prop_f32(h, 0xca511de6, &mut tp.float_c8);
        curve(&mut tp.curve_d0, 0xca51189a);
        prop_f32(h, 0xca511df2, &mut tp.float_f0);
        prop_u32(h, 0x4998c89f, &mut tp.int_params[0]);
        prop_u32(h, 0x4998c90b, &mut tp.int_params[10]);
        if let Some([a, b]) = prop_u32_pair(h, 0x4998c900) {
            tp.int_params[1] = a;
            tp.int_params[2] = b;
        }
        if let Some([a, b]) = prop_u8_pair(h, 0x4998c902) {
            tp.int_params[3] = u32::from(a);
            tp.int_params[4] = u32::from(b);
        }
        prop_f32(h, 0x2a511cbc, &mut tp.floats_120[6]);
        prop_u32(h, 0x4998c904, &mut tp.int_params[5]);
        if let Some([a, b]) = prop_u32_pair(h, 0x4998c905) {
            tp.int_params[6] = a;
            tp.int_params[7] = b;
        }
        if let Some([a, b]) = prop_u8_pair(h, 0x4998c909) {
            tp.int_params[8] = u32::from(a);
            tp.int_params[9] = u32::from(b);
        }
        prop_f32(h, 0x4998c912, &mut tp.floats_120[1]);
        prop_f32(h, 0x4998c913, &mut tp.floats_120[2]);
        prop_f32(h, 0x4998c914, &mut tp.floats_120[3]);
        prop_f32(h, 0x4998c915, &mut tp.floats_120[4]);
        prop_f32(h, 0x4998c916, &mut tp.floats_120[5]);
        if let Some(p) = h.get_property(0x4998c90a) {
            let v = p.get_property_value();
            let d = v.float32_values();
            // A short array reads as 0.
            tp.floats_120[8] = d.first().copied().unwrap_or_default();
            tp.floats_120[9] = d.get(1).copied().unwrap_or_default();
        }
        prop_u8(h, 0x4998c91d, &mut tp.byte_148);
        tp.layer_masks[0] = prop_layer_mask(h, 0xa9af1e54);
        tp.layer_masks[1] = prop_layer_mask(h, 0xa9af1e55);
        prop_u8(h, 0x4998c918, &mut tp.bytes_154[0]);
        prop_u8(h, 0x4998c919, &mut tp.bytes_154[1]);
        tp.bytes_154[0] = tp.bytes_154[0].wrapping_sub(1);
        tp.bytes_154[1] = tp.bytes_154[1].wrapping_sub(1);
        read_tuning_clock_into(tp, h, 0x4998c90c, AutomataManager_PopulateLayer(1));
        read_tuning_clock_into(tp, h, 0x4998c90d, AutomataManager_PopulateLayer(2));
        read_tuning_clock_into(tp, h, 0x4998c90e, AutomataManager_PopulateLayer(5));
        read_tuning_clock_into(tp, h, 0x4998c90f, AutomataManager_PopulateLayer(4));
        read_tuning_clock_into(tp, h, 0x4998c911, AutomataManager_PopulateLayer(3));
        read_tuning_clock_into(tp, h, 0x4998c910, AutomataManager_PopulateLayer(7));
        read_tuning_clock_into(tp, h, 0x6a09f631, AutomataManager_PopulateLayer(8));
        read_tuning_clock_into(tp, h, 0xec06e7cf, AutomataManager_PopulateLayer(11));
        prop_bool(h, 0x4998c91c, &mut tp.clock_enabled);
        match h.get_property(0x4998c89d) {
            None => tp.mask_22c = -1,
            Some(p) => {
                let v = p.get_property_value();
                let d = v.uint8_values();
                tp.mask_22c = 0;
                if v.get_count() != 0 {
                    let mut i = 0u64;
                    loop {
                        let b = d[i.wrap::<usize>()];
                        tp.mask_22c |= 1i32.wrapping_shl(u32::from(b));
                        i += 1;
                        if u64::from(v.get_count()) <= i {
                            break;
                        }
                    }
                }
            }
        }
        // The exemplar is released at this point, before this property is read.
        prop_f32(h, 0x89aec88b, &mut tp.float_170);
        prop_u8(h, 0x89aec88c, &mut tp.bytes_174[0]);
        prop_u8(h, 0x89aec88d, &mut tp.bytes_174[1]);
        prop_u32(h, 0x89aec88e, &mut tp.value_178);
        prop_u8(h, 0xc9ee640d, &mut tp.bytes_17c[0]);
        prop_bool(h, 0x49be9565, &mut tp.bytes_17c[1]);
        prop_f32(h, 0xc9c18eae, &mut tp.float_180);
        // Two raw-copy loops into `floats_184`: at most 2 values, then at most 3 into its third
        // entry (the `break` sits after the copy, as in the original).
        if let Some(p) = h.get_property(0xa9d6cc17) {
            let v = p.get_property_value();
            let d = v.float32_values();
            if v.get_count() != 0 {
                let mut i = 0usize;
                loop {
                    tp.floats_184[i] = d[i];
                    let n = v.get_count() as usize;
                    if i != 0 {
                        break;
                    }
                    i += 1;
                    if i >= n {
                        break;
                    }
                }
            }
        }
        if let Some(p) = h.get_property(0xa9d6cc18) {
            let v = p.get_property_value();
            let d = v.float32_values();
            if v.get_count() != 0 {
                let mut i = 0usize;
                loop {
                    tp.floats_184[i + 2] = d[i];
                    let n = v.get_count() as usize;
                    if i > 1 {
                        break;
                    }
                    i += 1;
                    if i >= n {
                        break;
                    }
                }
            }
        }
        prop_f32(h, 0xc9ee640c, &mut tp.floats_184[5]);
        if let Some((a, b)) = prop_range(h, 0xc9da95d4, -90.0, 90.0) {
            tp.range_min_19c = a;
            tp.range_max_1a0 = b;
        }
        if let Some((a, b)) = prop_range(h, 0x29dd40c1, -1.0, 1.0) {
            tp.floats_1a4[0] = a;
            tp.floats_1a4[1] = b;
        }
        if let Some((a, b)) = prop_range(h, 0x29dd40c2, -1.0, 1.0) {
            tp.floats_1a4[2] = a;
            tp.floats_1a4[3] = b;
        }
        // Entries 4 and 5 of `floats_1a4` are zeroed by one 8-byte store; entry 4 is degrees, kept
        // in radians.
        tp.floats_1a4[4] = 0.0;
        tp.floats_1a4[5] = 0.0;
        prop_f32(h, 0xc9ee640a, &mut tp.floats_1a4[4]);
        tp.floats_1a4[4] *= f32::from_bits(0x3c8efa35);
        prop_f32(h, 0xc9ee640b, &mut tp.floats_1a4[5]);
        tp.floats_1a4[6] = 0.0;
        prop_f32(h, 0x6a09f62f, &mut tp.floats_1a4[6]);
        if let Some([a, b]) = prop_u8_pair(h, 0x6a09f630) {
            tp.bytes_1c0[0] = a;
            tp.bytes_1c0[1] = b;
        }
        if let Some([a, b]) = prop_u8_pair(h, 0xea441c97) {
            tp.bytes_1c0[2] = a;
            tp.bytes_1c0[3] = b;
        }
        if let Some([a, b]) = prop_u8_pair(h, 0x8a441c9c) {
            tp.bytes_1c0[4] = a;
            tp.bytes_1c0[5] = b;
        }
        tp.ints_1c8[2] = 20;
        prop_u32(h, 0x0a53fd32, &mut tp.ints_1c8[2]);
        if let Some([a, b]) = prop_u32_pair(h, 0x6a440d40) {
            tp.ints_1c8[0] = a;
            tp.ints_1c8[1] = b;
        }
        let mut l64 = 100u32;
        prop_u32(h, 0xca5545ea, &mut l64);
        // cvtsi2ss of the 64-bit zero-extended value, times 1/3600.
        tp.floats_120[7] = (u64::from(l64).to_f32_lossy()) * f32::from_bits(0x39b60b61);
        if let Some(p) = h.get_property(0x6b42922c) {
            let v = p.get_property_value();
            let d = v.float32_values();
            // A short array reads as 0.
            for i in 0..4 {
                tp.sim_speed_modifiers[i] = d.get(i).copied().unwrap_or_default();
            }
        }
        prop_u8(h, 0x6bac0b3e, &mut tp.byte_1e4);
        tp.floats_158.clear();
        if let Some(p) = h.get_property(0x4bae8fe0) {
            let v = p.get_property_value();
            let d = v.float32_values();
            tp.floats_158.resize(v.get_count() as usize, 0.0);
            let mut i = 0u32;
            if v.get_count() != 0 {
                loop {
                    tp.floats_158[i as usize] = d[i as usize];
                    i += 1;
                    if i >= v.get_count() {
                        break;
                    }
                }
            }
        }
        prop_f32(h, 0x4bae8fe1, &mut tp.float_1e8);
        prop_f32(h, 0x4bae8fe2, &mut tp.float_1ec);
        prop_f32(h, 0xec0700c0, &mut tp.float_f4);
        prop_f32(h, 0x6c0700c4, &mut tp.float_f8);
    });
    // ReadSpawnRecallParameters writes sTuningParams itself: outside the borrow.
    read_spawn_recall_parameters(h, 0xcba5895b, 3);
    read_spawn_recall_parameters(h, 0xcba5895c, 0);
    read_spawn_recall_parameters(h, 0xcba5895d, 6);
    read_spawn_recall_parameters(h, 0xcba5895e, 2);
    read_spawn_recall_parameters(h, 0xcba5895f, 1);
    with_tuning_params(|tp| {
        let mut l60 = 50u32;
        prop_u32(h, 0x8c3e8185, &mut l60);
        tp.inverse_tick_count = 1.0 / (u64::from(l60).to_f32_lossy());
        prop_u8(h, 0xebfb4a0a, &mut tp.byte_1f0);
        prop_f32(h, 0xcc101142, &mut tp.float_1f4);
        prop_u32(h, 0x6c200139, &mut tp.player_drive_max_count);
    });
}

/// The manager's state. Each field name gives its offset.
/// Drop releases the two hash tables, the map, the vector and the list along with the fields; the Rc list also releases the automata.
pub struct AutomataManager {
    pub(crate) st: RefCell<AutomataManagerState>,
    /// A list of the automaton instances, held as shared references.
    pub automata: RefCell<Vec<Rc<dyn AutomatonInterface>>>,
    /// The random number generator.
    pub random: RefCell<framework::random::RandomSuper>,
    /// A list of the per-exemplar data records.
    pub exemplar_data: RefCell<Vec<Rc<AutomataManagerExemplarData>>>,
    /// A sorted map from an unsigned integer key to a list of unsigned integers.
    pub exemplar_data_map: RefCell<BTreeMap<u32, Vec<u32>>>,
    /// Instances of the tracked groups: a hash map from an unsigned integer group id to a set of automaton
    /// instances.
    pub tracked_groups: RefCell<UnorderedMap<u32, AutomatonSet>>,
    /// A hash map from an unsigned integer group id to an unsigned integer: the source building
    /// count per group.
    pub source_building_counts: RefCell<UnorderedMap<u32, u32>>,
    /// Number of entries in [`Self::source_building_counts`] whose count is currently nonzero; lets
    /// `handle_remove_occupant` skip the scan in O(1) when no tracked building group has live buildings.
    nonzero_source_buildings: Cell<usize>,
    /// The traffic network from `spCity->GetTrafficNetwork()`, with a reference taken by Init.
    pub traffic_network: RefCell<Option<Rc<dyn TrafficNetworkMapInterface>>>,
    /// The script system from `spCity->GetAutomataScriptSystem()`.
    pub script_system: RefCell<Option<Rc<dyn AutomataScriptSystemInterface>>>,
    /// The controller manager from `spCity->GetAutomataControllerManager()`.
    pub controller_manager: RefCell<Option<Rc<dyn AutomataControllerManagerInterface>>>,
}

/// Plain-data state of [`AutomataManager`], kept in one `RefCell` so it is `Send + Sync`.
#[derive(Clone, Copy)]
pub(crate) struct AutomataManagerState {
    pub read_flag: u8,
    /// Updated in `HandleViewChanged`.
    pub visible_area: [f32; 4],
    /// Updated in `HandleViewChanged`.
    pub previous_visible_area: [u64; 2],
    /// Whether `Init` has run.
    pub initialized: bool,
    /// The reference count.
    pub ref_count: i32,
    pub max_count: i32,
    pub max_count_limit: u32,
    /// Set by the vehicle manager, this flag applies the live-play vehicle cap ([`crate::no_fade::vehicle_cap`]) to this manager. The stored maximum and limit keep their values so saved files are unchanged. Runtime comparisons go through [`Self::effective_max_count`] and [`Self::effective_max_count_limit`].
    pub no_fade_cap: bool,
    pub automata_count: i32,
    /// Whether the manager is currently running.
    pub active: bool,
    /// Whether the manager's updates are suspended.
    pub paused: bool,
    /// A 3D vector: the camera point of the last scroll (`DoMessage` 0xa6b79612).
    pub last_scroll_camera_point: [f32; 3],
    /// One byte, compared with the view's zoom level.
    pub min_zoom: u8,
    pub emergency_paused: u8,
    /// The 'Exemplar Type' of the manager's automata. Exemplar enumeration compares property 0x10 against it.
    pub exemplar_type: u32,
    /// The fallback group used by `ChooseRandomExemplar` & co. when the group is 0.
    pub default_group: u32,
    /// The CLSID of the automaton made when the group template names none. The derived constructors set it.
    pub default_clsid: u32,
    /// Set from the scroll messages (`DoMessage` 0xcad61e00 / 0xead61e16).
    pub scrolling: u8,
    /// Whether to recount the source buildings in `HandlePostCityInit`.
    pub recount_buildings: u8,
}

impl AutomataManager {
    /// Reads a value out of the state; the borrow ends before this returns.
    #[inline]
    pub(crate) fn rd<R>(&self, f: impl FnOnce(&AutomataManagerState) -> R) -> R {
        f(&self.st.borrow())
    }
    /// Stores `read_flag` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_read_flag(&self, v: u8) {
        self.st.borrow_mut().read_flag = v;
    }
    /// Stores `visible_area` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_visible_area(&self, v: [f32; 4]) {
        self.st.borrow_mut().visible_area = v;
    }
    /// Stores `previous_visible_area` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_previous_visible_area(&self, v: [u64; 2]) {
        self.st.borrow_mut().previous_visible_area = v;
    }
    /// Stores `initialized` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_initialized(&self, v: bool) {
        self.st.borrow_mut().initialized = v;
    }
    /// Stores `ref_count` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_ref_count(&self, v: i32) {
        self.st.borrow_mut().ref_count = v;
    }
    /// Stores `max_count` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_max_count(&self, v: i32) {
        self.st.borrow_mut().max_count = v;
    }
    /// Stores `max_count_limit` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_max_count_limit(&self, v: u32) {
        self.st.borrow_mut().max_count_limit = v;
    }
    /// Stores `no_fade_cap` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_no_fade_cap(&self, v: bool) {
        self.st.borrow_mut().no_fade_cap = v;
    }
    /// Stores `automata_count` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_automata_count(&self, v: i32) {
        self.st.borrow_mut().automata_count = v;
    }
    /// Stores `active` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_active(&self, v: bool) {
        self.st.borrow_mut().active = v;
    }
    /// Stores `paused` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_paused(&self, v: bool) {
        self.st.borrow_mut().paused = v;
    }
    /// Stores `last_scroll_camera_point` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_last_scroll_camera_point(&self, v: [f32; 3]) {
        self.st.borrow_mut().last_scroll_camera_point = v;
    }
    /// Stores `min_zoom` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_min_zoom(&self, v: u8) {
        self.st.borrow_mut().min_zoom = v;
    }
    /// Stores `emergency_paused` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_emergency_paused(&self, v: u8) {
        self.st.borrow_mut().emergency_paused = v;
    }
    /// Stores `exemplar_type` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_exemplar_type(&self, v: u32) {
        self.st.borrow_mut().exemplar_type = v;
    }
    /// Stores `default_group` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_default_group(&self, v: u32) {
        self.st.borrow_mut().default_group = v;
    }
    /// Stores `default_clsid` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_default_clsid(&self, v: u32) {
        self.st.borrow_mut().default_clsid = v;
    }
    /// Stores `scrolling` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_scrolling(&self, v: u8) {
        self.st.borrow_mut().scrolling = v;
    }
    /// Stores `recount_buildings` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_recount_buildings(&self, v: u8) {
        self.st.borrow_mut().recount_buildings = v;
    }
}

impl AutomataManager {
    /// A manager with every field at 0. Normal construction happens elsewhere.
    pub fn zeroed() -> Self {
        Self {
            st: RefCell::new(AutomataManagerState {
                read_flag: 0,
                visible_area: [0.0; 4],
                previous_visible_area: [0; 2],
                initialized: false,
                ref_count: 0,
                max_count: 0,
                max_count_limit: 0,
                no_fade_cap: false,
                automata_count: 0,
                active: false,
                paused: false,
                last_scroll_camera_point: [0.0; 3],
                min_zoom: 0,
                emergency_paused: 0,
                exemplar_type: 0,
                default_group: 0,
                default_clsid: 0,
                scrolling: 0,
                recount_buildings: 0,
            }),
            automata: RefCell::new(Vec::new()),
            // Seeded with 0 by the constructor.
            random: RefCell::new(framework::random::RandomSuper::new(0)),
            exemplar_data: RefCell::new(Vec::new()),
            exemplar_data_map: RefCell::new(BTreeMap::new()),
            tracked_groups: RefCell::new(UnorderedMap::new()),
            source_building_counts: RefCell::new(UnorderedMap::new()),
            nonzero_source_buildings: Cell::new(0),
            traffic_network: RefCell::new(None),
            script_system: RefCell::new(None),
            controller_manager: RefCell::new(None),
        }
    }

    /// The count is stored in its own field. The stored maximum is what the runtime compares it against: the stored value, or in live play on the vehicle manager ([`Self::no_fade_cap`]) the scaled [`crate::no_fade::vehicle_cap`]
    /// of it.
    pub fn effective_max_count(&self) -> i32 {
        let n = self.rd(|s| s.max_count);
        if self.rd(|s| s.no_fade_cap) { crate::no_fade::vehicle_cap(n) } else { n }
    }

    /// The limit (`(int)(max * 1.25)`) the runtime compares against: the stored one, or
    /// the one of [`Self::effective_max_count`] when that is scaled.
    pub fn effective_max_count_limit(&self) -> u32 {
        let n = self.effective_max_count();
        if n == self.rd(|s| s.max_count) {
            self.rd(|s| s.max_count_limit)
        } else {
            ((f64::from(n) * 1.25).trunc_sat::<i32>()).cast_unsigned()
        }
    }

    pub fn get_automata_count(&self) -> i32 {
        self.rd(|s| s.automata_count)
    }

    /// Initialises the manager once. It calls `StaticInit`, registers the 14 messages with spMS2 for the message target (`target`),
    /// registers the tick manager (ATM, priority 255) and the cheat code manager (spCCM) with the manager's own message target,
    /// and takes a reference on each of the three spCity services. It then calls `SeedTrackedBuildingsMap` and `ScanExemplars`. Returns true.
    pub fn init(&self, this: &dyn AutomataManagerInterface, target: &TargetRef) -> bool {
        if self.rd(|s| s.initialized) {
            return true;
        }
        self.put_initialized(true);
        this.static_init();
        if let Some(ms) = ms2() {
            AUTOMATA_MANAGER_MESSAGES.add(&*ms, target);
        }
        if let Some(atm) = ::av_lib::sl_accessor::atm_typed()
            && let Some(atm) = Some(&atm)
        {
            atm.add_tickable_object(Some(target), 255);
        }
        if let Some(ccm) = ctx().try_ccm() {
            // Registers this manager's message target with the cheat code manager, so every cheat
            // code reaches DoMessage.
            ccm.add_notification(&manager_message_target(this), 0);
        }
        let city = ctx().try_city();
        if self.traffic_network.borrow().is_none() {
            *self.traffic_network.borrow_mut() = city.as_ref().expect("SL::spCity").get_traffic_network();
        }
        if self.script_system.borrow().is_none() {
            *self.script_system.borrow_mut() = city.as_ref().expect("SL::spCity").get_automata_script_system();
        }
        if self.controller_manager.borrow().is_none() {
            *self.controller_manager.borrow_mut() =
                city.as_ref().expect("SL::spCity").get_automata_controller_manager();
        }
        this.seed_tracked_buildings_map();
        this.scan_exemplars();
        true
    }

    /// Mirrors initialisation. It calls `DestroyAutomata`, releases the three services (`controller_manager`, `script_system`, `traffic_network`),
    /// unregisters spCCM, ATM and spMS2, clears `exemplar_data_map`, releases and zeroes every exemplar's interface pointer,
    /// calls `StaticShutdown`, and clears `initialized`. Returns true.
    pub fn shutdown(&self, this: &dyn AutomataManagerInterface, target: &TargetRef) -> bool {
        if !self.rd(|s| s.initialized) {
            return true;
        }
        this.destroy_automata();
        self.controller_manager.borrow_mut().take();
        self.script_system.borrow_mut().take();
        self.traffic_network.borrow_mut().take();
        if let Some(ccm) = ctx().try_ccm() {
            // Removes the notification added above, for this manager's message target.
            ccm.remove_notification(&manager_message_target(this), 0);
        }
        if let Some(atm) = ::av_lib::sl_accessor::atm_typed()
            && let Some(atm) = Some(&atm)
        {
            atm.remove_tickable_object(Some(target), 255);
        }
        if let Some(ms) = ms2() {
            AUTOMATA_MANAGER_MESSAGES.remove(&*ms, target);
        }
        self.exemplar_data_map.borrow_mut().clear();
        // Each exemplar's interface pointer is kept by the av_iface as a raw u64:
        // the registry's reference is released and the slot is zeroed.
        for e in self.exemplar_data.borrow_mut().iter_mut() {
            if e.automaton_param_48 != 0 {
                release_exemplar_object(e.automaton_param_48);
                if let Some(m) = Rc::get_mut(e) {
                    m.automaton_param_48 = 0;
                }
            }
        }
        this.static_shutdown();
        self.put_initialized(false);
        true
    }

    /// Below the minimum zoom (`min_zoom`), the manager stays active only while the driven automaton's group can be created (`can_create_group`).
    /// At or above it, the manager is activated. While active, every automaton has its zoom and rotation set. Returns true.
    pub fn update_zoom_and_rotation(&self, this: &dyn AutomataManagerInterface) -> bool {
        // l40/l36 are uninitialized in the original; GetZoomAndRotation writes both.
        let (mut zoom, mut rotation) = (0i32, 0i32);
        ctx().view_utility_statics().get_zoom_and_rotation(&mut zoom, &mut rotation);
        if zoom < i32::from(self.rd(|s| s.min_zoom)) {
            let driven = player_drive_view().and_then(|v| v.driven_automaton());
            if let Some(a) = driven {
                // `get_automata_group` returns the occupant group template, and this reads one of
                // its fields; the av_iface already gives that as a u32.
                let can = this.can_create_group(a.get_automata_group());
                if !can {
                    if !self.rd(|s| s.active) {
                        return true;
                    }
                    this.activate(false);
                    if !self.rd(|s| s.active) {
                        return true;
                    }
                } else if !self.rd(|s| s.active) {
                    this.activate(true);
                    if !self.rd(|s| s.active) {
                        return true;
                    }
                }
            } else {
                if !self.rd(|s| s.active) {
                    return true;
                }
                this.activate(false);
                if !self.rd(|s| s.active) {
                    return true;
                }
            }
        } else if !self.rd(|s| s.active) {
            this.activate(true);
            if !self.rd(|s| s.active) {
                return true;
            }
        }
        let list: Vec<_> = self.automata.borrow().clone();
        for a in list {
            automaton_class(&a).set_zoom_and_rotation(zoom, rotation);
        }
        true
    }

    /// Sets `active` to whether the zoom is at or above `min_zoom`. Every automaton's visibility is set: visible per `active`,
    /// or false when the new filter (the information's first member) leaves its occupant out (`as_occupant`). Returns true.
    pub fn handle_view_filter_changed(
        &self,
        info: Option<&ViewFilterInformation>,
        _old: Option<&ViewFilterInformation>,
    ) -> bool {
        let (mut zoom, mut rotation) = (0i32, 0i32);
        ctx().view_utility_statics().get_zoom_and_rotation(&mut zoom, &mut rotation);
        self.put_active(i32::from(self.rd(|s| s.min_zoom)) <= zoom);
        let list: Vec<_> = self.automata.borrow().clone();
        for a in list {
            // The information's first member is the occupant filter: the av_iface record is that
            // filter.
            let visible = match info {
                Some(f) => {
                    let occ = a.as_occupant();
                    if f.is_occupant_included(occ.as_ref()) { self.rd(|s| s.active) } else { false }
                }
                None => self.rd(|s| s.active),
            };
            a.set_visible(visible);
        }
        true
    }

    /// Walks the automata list. Each next node is taken before the body runs, so the current automaton can be removed along the way.
    /// Unlike the original game, the port does not take and release a reference on the 3D view (`SL::spView3D`), since the av_iface has no such accessor and the pair changes no state. Returns the sim speed modifier's result; no leftover value from the call chain is
    /// reproduced, as nothing reads it.
    pub fn do_animation_tick(&self, this: &dyn AutomataManagerInterface, ticks: u32, dt: f32) -> bool {
        let r = calculate_sim_speed_modifier();
        if self.rd(|s| s.automata_count) == 0 || self.rd(|s| s.paused) {
            return r;
        }
        let mut next = self.automata.borrow().first().cloned();
        // Where the current automaton is expected in the list: one past the previous one, or one
        // before that when the previous one left the list. A full search only when the list
        // changed otherwise; without the hint, the walk is quadratic in the automata count.
        let mut hint = 0usize;
        while let Some(a) = next {
            next = {
                let l = self.automata.borrow();
                let i = find_from_hint(&l, &a, hint);
                if let Some(i) = i {
                    hint = i + 1;
                }
                i.and_then(|i| l.get(i + 1).cloned())
            };
            let class = automaton_class(&a);
            let occ = a.as_occupant().expect("cSC4Automaton +0x8");
            let mut tick = occ.get_flags() & 4 != 0;
            if !tick {
                if class.get_marked_for_remove() {
                    this.remove_automaton(Some(&a), true);
                    continue;
                }
                if sim_speed_paused() {
                    continue;
                }
                if !a.check_automata_flag(0x210040) {
                    continue;
                }
                tick = true;
            }
            debug_assert!(tick);
            if !a.check_automata_flag(0x4000000) {
                a.set_automata_flag(0x4000000, true);
                if !class.post_init() {
                    this.remove_automaton(Some(&a), false);
                }
            }
            if occ.is_initialized() && !class.do_animation_tick(ticks, dt) {
                this.remove_automaton(Some(&a), false);
            }
            if class.get_marked_for_remove() && f32::from_bits(0x3dcccccd) > a.get_opacity() {
                this.remove_automaton(Some(&a), true);
                continue;
            }
            if a.check_automata_flag(0x1_0000) {
                continue;
            }
            if this.is_automaton_onscreen(Some(&a)) {
                continue;
            }
            // port-only (live play, crate::no_fade): an automaton already fading out is not
            // soft-removed again on every tick (callback 2, the opacity target, the effects and the
            // traffic manager's `RecalculateLeaders` once per tick per fading car); it is removed
            // when its opacity drops under 0.1, above. The original repeats the call.
            if class.get_marked_for_remove() && crate::no_fade::port_no_fade_enabled() {
                continue;
            }
            // port-only mod site (no mod: one relaxed load, false): VehicleKeepAlive, Offscreen.
            let (count, max) = (self.rd(|s| s.automata_count), self.effective_max_count());
            if crate::mod_hooks::offscreen_kept(&a, class.get_marked_for_remove(), count, max) {
                continue;
            }
            // port-only (live play, crate::no_fade): a car near the view drives on below 3/4 of max.
            if crate::no_fade::offscreen_kept(&a, class.get_marked_for_remove(), count, max) {
                continue;
            }
            this.remove_automaton(Some(&a), false);
        }
        r
    }

    /// Takes the automaton's position into a zero vector, then checks that point against the view frustum.
    pub fn is_automaton_onscreen(&self, a: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        let mut p = [0.0f32; 3];
        a.expect("cISC4Automaton*").get_position(&mut p);
        ctx().view_utility_statics().is_point_in_view_frustum(&p)
    }

    /// Empties `exemplar_data`, then enumerates spRM's keys of type 0x6534284a and collects the exemplars. Always returns false.
    pub fn scan_exemplars(&self, this: &dyn AutomataManagerInterface) -> bool {
        self.exemplar_data.borrow_mut().clear();
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM");
        let Some(keys) = rm.get_available_resource_list_for_type(AUTOMATA_EXEMPLAR_TYPE) else {
            return false;
        };
        for k in &keys {
            enum_automaton_exemplar(k, self, this);
        }
        false
    }

    /// Reads the version (`GetUint16`), then calls `ReadInternal`. The version is undefined if the read fails.
    pub fn read(&self, this: &dyn AutomataManagerInterface, is: &dyn IStream) -> bool {
        let mut version = 0u16;
        is.get_uint16(&mut version);
        self.read_internal(this, is, version)
    }

    /// Returns false for versions above 6. Sets an internal flag to 1. Reads the maximum (`GetSint32`), `active` and a bool flag, and the count. Rebuilds the automata list from serialized objects (interface id 0xa9b40f05, no reference taken). From version 5 on, `source_building_counts` is cleared and refilled with (group, count) pairs; a repeated key keeps its first value. `recount_buildings` is version < 6, except
    /// before version 5, where it is 1. Returns true.
    /// Unlike the original game, null reads are not pushed. The list keeps only automata that exist, while the stored count still holds the value read.
    pub fn read_internal(&self, _this: &dyn AutomataManagerInterface, is: &dyn IStream, version: u16) -> bool {
        if version > 6 {
            return false;
        }
        self.put_read_flag(1);
        let mut v = self.rd(|s| s.max_count);
        is.get_sint32(&mut v);
        self.put_max_count(v);
        let mut b = self.rd(|s| s.active);
        read_bool(is, &mut b);
        self.put_active(b);
        let mut b = self.rd(|s| s.emergency_paused) != 0;
        read_bool(is, &mut b);
        self.put_emergency_paused(u8::from(b));
        let mut n = self.rd(|s| s.automata_count).cast_unsigned();
        is.get_uint32(&mut n);
        self.put_automata_count(n.cast_signed());
        self.automata.borrow_mut().clear();
        if n > ::av_lib::load_save_help::MAX_VECTOR_COUNT {
            return false;
        }
        for _ in 0..n {
            let a: Option<Rc<dyn AutomatonInterface>> =
                ::av_lib::load_save::read_serializable(is, false).ok().flatten();
            if is.get_error() {
                return false;
            }
            if let Some(a) = a {
                self.automata.borrow_mut().push(a);
            }
        }
        if version > 4 {
            let mut count = 0u32;
            is.get_uint32(&mut count);
            let mut m = self.source_building_counts.borrow_mut();
            m.clear();
            if count > ::av_lib::load_save_help::MAX_VECTOR_COUNT {
                return false;
            }
            let mut nonzero = 0usize;
            for _ in 0..count {
                let (mut k, mut v) = (0u32, 0u32);
                is.get_uint32(&mut k);
                is.get_uint32(&mut v);
                if is.get_error() {
                    return false;
                }
                if !m.contains(&k) && v != 0 {
                    nonzero += 1;
                }
                m.insert(k, v);
            }
            self.nonzero_source_buildings.set(nonzero);
            self.put_recount_buildings(u8::from(version < 6));
            return true;
        }
        self.put_recount_buildings(1);
        true
    }

    /// Creates an automaton through the group's manager (`CreateAutomaton`, slot 15), passing a null last argument.
    pub fn static_create_automaton(
        group: u32,
        pos: &Vector3,
        flags: u32,
        key: &PersistResourceKey,
        target: Option<&Rc<dyn av_iface::MessageTarget2Interface>>,
        sfx_key: u8,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        let m = get_automata_manager_for_group(group)?;
        m.create_automaton(group, pos, flags, key, target, sfx_key, None)
    }
}

// =============================================================================================
// AutomataManager, sheet R7-O0-10b: exemplars (choice, lookup), tracked groups and buildings,
// COM, the message and Write.
// =============================================================================================

/// Reads the three masks of a traffic network tile. `ChooseRandomExemplar` tests the exemplars' first three masks against them.
fn tile_info_exemplar_masks(t: &av_iface::TrafficNetworkMap_TileInfo) -> (u32, u32, u32) {
    t.occupancy_masks()
}

impl AutomataManager {
    /// Returns true.
    pub fn handle_tuning_parameters_changed(&self) -> bool {
        true
    }

    /// Increments the reference count and returns the new count.
    pub fn add_ref(&self) -> u32 {
        let v = self.rd(|s| s.ref_count).wrapping_add(1);
        self.put_ref_count(v);
        v.cast_unsigned()
    }

    /// While the count is 2 or more (unsigned compare), decrements the reference count and returns the new count.
    /// Otherwise shuts the manager down and deletes the object (the owner's Rc drops it), returning 0.
    pub fn release(&self, this: &dyn AutomataManagerInterface) -> u32 {
        if self.rd(|s| s.ref_count).cast_unsigned() >= 2 {
            let v = self.rd(|s| s.ref_count).wrapping_sub(1);
            self.put_ref_count(v);
            return v.cast_unsigned();
        }
        this.shutdown();
        0
    }

    /// Returns the subobject offset for the requested interface id, adding a reference: 1 gives the message target, 0x098f9bf4 gives the manager interface,
    /// 0xe4fda3d4 gives the serializable interface, and 0x452294aa gives the second message target. Any other id gives None.
    pub fn query_interface(&self, iid: u32) -> Option<usize> {
        let off = match iid {
            1 => 0x8,
            0x098f9bf4 => 0x0,
            0xe4fda3d4 => 0x10,
            0x452294aa => 0x18,
            _ => return None,
        };
        self.add_ref();
        Some(off)
    }

    /// Every group from the script system's `GetTrackBuildingGroups`, in list order, is added to `source_building_counts` with count 0 unless it is already present.
    pub fn seed_tracked_buildings_map(&self) {
        let ss = self.script_system.borrow().clone().expect("cSC4AutomataManager+0xaf8");
        let groups: Vec<u32> = ss.get_track_building_groups().clone();
        let mut m = self.source_building_counts.borrow_mut();
        for g in groups {
            if m.get(&g).is_none() {
                m.insert(g, 0);
            }
        }
    }

    /// Fills the exemplar's data holder. Zeroes the leading bytes, the flag byte, the next value, the groups and their count. Sets the exemplar's default group to the manager's `default_group`, and takes the name from property 0x20.
    /// With the groups property (0xaa1dd396), its first 10 ids are listed, followed by every ancestor (walking up from the parent) of the groups of its first 10 entries that is not yet listed, while there is room. Entries are looked up with `GetOccupantGroupById` on the script system using a u8 counter. The group is property 0x2c23a3a1, or else the last listed group that is no listed group's ancestor. The first source building group and its chain up go into `source_building_counts` with count 0 unless already present.
    /// Masks: the first three come from the byte lists 0x696e88db/0x296e88e9/0x496e88f1 (`1 << (b - 1)`; -1 without the property or at a 0 byte). The fourth comes from 0xc973c9aa (`1 << b` for nonzero bytes; 0 without it). The model key comes from 0x09c80416, only when it has exactly 3 values. The flag is the bool at property 0xaa5a9633, and the next value is property 0x2a62d9f3. The return value is the result of the property read for that value.
    pub fn init_exemplar_data(
        &self,
        e: &mut AutomataManagerExemplarData,
        ex: Option<&Rc<dyn ResExemplarInterface>>,
    ) -> bool {
        let h = ex.expect("cISCResExemplar").as_isc_property_holder().expect("cISCResExemplar slot 6");
        let h: &dyn PropertyHolderInterface = &*h;
        e.sets_automaton_flag = 0;
        e.zeroed_54 = 0;
        e.filter_a = 0;
        e.filter_b = 0;
        e.filter_c = 0;
        e.layer_mask = 0;
        e.model_key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        e.default_group = self.rd(|s| s.default_group);
        e.occupant_count = 0;
        e.a58 = [0; 10];
        if let Some(p) = h.get_property(0x20) {
            p.get_property_value().get_val_string(&mut e.name);
        }
        let ss = || self.script_system.borrow().clone().expect("cSC4AutomataManager+0xaf8");
        if let Some(p) = h.get_property(0xaa1dd396) {
            let v = p.get_property_value();
            let ids = v.uint32_values();
            let id_at = |i: usize| ids[i];
            let mut i = 0usize;
            while i < 10 {
                if v.get_count() <= i.trunc::<u32>() {
                    break;
                }
                let n = e.occupant_count;
                e.occupant_count = n.wrapping_add(1);
                e.a58[n as usize] = id_at(i);
                i += 1;
            }
            e.occupant_count = i.trunc::<u8>();
            if v.get_count() != 0 {
                let mut k: u8 = 0;
                loop {
                    let g = ss().get_occupant_group_by_id(id_at(k as usize));
                    if let Some(g) = g.filter(|_| k <= 9) {
                        let mut cur = g.parent.borrow().clone();
                        while let Some(a) = cur {
                            let n = e.occupant_count;
                            let id = a.group_id.get();
                            let listed = e.a58[..n as usize].contains(&id);
                            if n <= 9 && !listed {
                                e.a58[n as usize] = id;
                                e.occupant_count = n + 1;
                            }
                            cur = a.parent.borrow().clone();
                        }
                    }
                    k = k.wrapping_add(1);
                    if v.get_count() <= u32::from(k) {
                        break;
                    }
                }
            }
            let mut found: Option<Rc<OccupantGroupTemplate>> = None;
            if prop_u32(h, 0x2c23a3a1, &mut e.default_group) {
                found = ss().get_occupant_group_by_id(e.default_group);
            } else if e.occupant_count != 0 {
                let mut i: u8 = 0;
                loop {
                    if let Some(g) = ss().get_occupant_group_by_id(e.a58[i as usize]) {
                        let mut ancestor = false;
                        let mut j = 0u32;
                        while j < u32::from(e.occupant_count) {
                            if j != u32::from(i)
                                && let Some(o) = ss().get_occupant_group_by_id(e.a58[j as usize])
                                && o.is_occupant_group(g.group_id.get())
                            {
                                ancestor = true;
                                break;
                            }
                            j += 1;
                        }
                        if !ancestor {
                            e.default_group = g.group_id.get();
                            found = Some(g);
                        }
                    }
                    i = i.wrapping_add(1);
                    if i >= e.occupant_count {
                        break;
                    }
                }
            }
            let mut cur = found;
            while let Some(g) = cur {
                // The high 32 bits of the av_iface's 64-bit value.
                let source = (g.value_f0.get() >> 32) as u32;
                if source != 0 {
                    let mut m = self.source_building_counts.borrow_mut();
                    if m.get(&source).is_none() {
                        m.insert(source, 0);
                    }
                    break;
                }
                cur = g.parent.borrow().clone();
            }
        }
        e.filter_a = prop_layer_mask(h, 0x696e88db).cast_unsigned();
        e.filter_b = prop_layer_mask(h, 0x296e88e9).cast_unsigned();
        e.filter_c = prop_layer_mask(h, 0x496e88f1).cast_unsigned();
        e.layer_mask = match h.get_property(0xc973c9aa) {
            None => 0,
            Some(p) => {
                let v = p.get_property_value();
                let d = v.uint8_values();
                let mut m = 0u32;
                let mut i = 0u32;
                while i < v.get_count() {
                    let b = d[i as usize];
                    if b != 0 {
                        m |= 1u32.wrapping_shl(u32::from(b));
                    }
                    i += 1;
                }
                m
            }
        };
        if let Some(p) = h.get_property(0x09c80416) {
            let v = p.get_property_value();
            let d = v.uint32_values();
            if v.get_count() == 3 {
                let (t, g, i) = (d[0], d[1], d[2]);
                e.model_key = PersistResourceKey { type_id: t, group_id: g, instance_id: i };
            }
        }
        let mut b = e.sets_automaton_flag.trunc::<u8>();
        prop_bool(h, 0xaa5a9633, &mut b);
        e.sets_automaton_flag = u32::from(b);
        prop_u32(h, 0x2a62d9f3, &mut e.zeroed_54)
    }

    /// Groups 0x1402 and 0x1406 (`id | 4 == 0x1406`) ask the landfill developer for the count, 0 without it.
    /// Other groups read their count from the manager's table, or 0 when missing.
    pub fn get_source_building_count(&self, group: u32) -> i32 {
        if group | 4 == 0x1406 {
            return match ctx().try_landfill_developer() {
                Some(l) => l.get_landfill_tile_count(),
                None => 0,
            };
        }
        self.source_building_counts.borrow().get(&group).map_or(0, |&n| n.cast_signed())
    }

    /// Returns 0 without the script system (`script_system`) or the group.
    /// Otherwise climbs from the first source building group through the parents, returning 0 if none,
    /// and passes the result to `get_source_building_count`.
    pub fn get_source_building_count_for_automata_group(&self, group: u32) -> i32 {
        let Some(ss) = self.script_system.borrow().clone() else { return 0 };
        let Some(mut t) = ss.get_automata_group_by_id(group) else { return 0 };
        let mut id;
        loop {
            // The high half of the word stored in `ff0`.
            id = (t.value_f0.get() >> 32) as u32;
            if id != 0 {
                break;
            }
            let parent = t.parent.borrow().clone();
            match parent {
                Some(p) => t = p,
                None => break,
            }
        }
        self.get_source_building_count(id)
    }

    /// The `lower_bound` + !(key < k) lookup of the exemplar table (`can_create_group` and the three
    /// choosers).
    fn exemplar_indices(&self, group: u32) -> Option<Vec<u32>> {
        self.exemplar_data_map.borrow().get(&group).cloned()
    }

    /// Picks one candidate uniformly at random (`RandomUint32Uniform`) and returns the chosen exemplar.
    fn pick_exemplar(&self, ids: &[u32]) -> Option<Rc<AutomataManagerExemplarData>> {
        if ids.is_empty() {
            return None;
        }
        let i = self.random.borrow_mut().random_uint32_uniform(ids.len().trunc::<u32>());
        Some(self.exemplar_data.borrow()[ids[i as usize] as usize].clone())
    }

    /// Group 0 means the manager's default group (`default_group`).
    /// Returns None if the group is not in the table.
    /// With a cell (`x > -2 && z > -2`), looks up the traffic network's tile (`traffic_network`).
    /// With no tile, the masks are -1. When the tile's three masks are nonzero, the candidates are
    /// the exemplars matching them (each mask is compared with its own exemplar field), and the layer
    /// filter then removes in place those without the layer bit. Otherwise the layer filter copies
    /// from the group's list. Layer 0 means no filter. One random uniform pick is made over the
    /// candidates; None when empty.
    pub fn choose_random_exemplar(
        &self,
        group: u32,
        layer: AutomataManager_PopulateLayer,
        x: i32,
        z: i32,
    ) -> Option<Rc<AutomataManagerExemplarData>> {
        let group = if group == 0 { self.rd(|s| s.default_group) } else { group };
        let ids = self.exemplar_indices(group)?;
        let mut l88: Option<Vec<u32>> = None;
        if x > -2 && z > -2 {
            let net = self.traffic_network.borrow().clone().expect("cSC4AutomataManager+0xaf0");
            let (m50, m54, m58) = match net.safe_get_tile_info_at_cell(x, z) {
                Some(t) => tile_info_exemplar_masks(&*t),
                None => (u32::MAX, u32::MAX, u32::MAX),
            };
            if m58 != 0 && m54 != 0 && m50 != 0 {
                let data = self.exemplar_data.borrow();
                l88 = Some(
                    ids.iter()
                        .copied()
                        .filter(|&i| {
                            let e = &data[i as usize];
                            e.filter_c & m58 != 0 && e.filter_a & m50 != 0 && e.filter_b & m54 != 0
                        })
                        .collect(),
                );
            }
        }
        let chosen: Vec<u32> = if layer.0 == 0 {
            l88.unwrap_or(ids)
        } else {
            let bit = 1u32.wrapping_shl(layer.0);
            let data = self.exemplar_data.borrow();
            match l88 {
                Some(mut v) => {
                    v.retain(|&i| data[i as usize].layer_mask & bit != 0);
                    v
                }
                None => ids.iter().copied().filter(|&i| data[i as usize].layer_mask & bit != 0).collect(),
            }
        };
        self.pick_exemplar(&chosen)
    }

    /// Group 0 means the default group (`default_group`).
    /// Candidates are the group's exemplars where the layer field & layers, the second field & m3,
    /// the first field & m1 and the third field & m2 are all nonzero. One random uniform pick is made over them.
    pub fn choose_random_exemplar_by_filter(
        &self,
        group: u32,
        layers: u32,
        m1: u32,
        m2: u32,
        m3: u32,
    ) -> Option<Rc<AutomataManagerExemplarData>> {
        let group = if group == 0 { self.rd(|s| s.default_group) } else { group };
        let ids = self.exemplar_indices(group)?;
        let chosen: Vec<u32> = {
            let data = self.exemplar_data.borrow();
            ids.iter()
                .copied()
                .filter(|&i| {
                    let e = &data[i as usize];
                    e.layer_mask & layers != 0 && e.filter_c & m3 != 0 && e.filter_a & m1 != 0 && e.filter_b & m2 != 0
                })
                .collect()
        };
        self.pick_exemplar(&chosen)
    }

    /// Group 0 means the default group (`default_group`).
    /// Candidates are the group's exemplars with the layer bit set and, unless `crime` is 0, the crime
    /// field equal to `crime`. One random uniform pick is made over them.
    pub fn choose_exemplar_by_crime_type(
        &self,
        group: u32,
        crime: u32,
        layer: AutomataManager_PopulateLayer,
    ) -> Option<Rc<AutomataManagerExemplarData>> {
        let group = if group == 0 { self.rd(|s| s.default_group) } else { group };
        let ids = self.exemplar_indices(group)?;
        let bit = 1u32.wrapping_shl(layer.0);
        let chosen: Vec<u32> = {
            let data = self.exemplar_data.borrow();
            ids.iter()
                .copied()
                .filter(|&i| {
                    let e = &data[i as usize];
                    e.layer_mask & bit != 0 && (crime == 0 || e.zeroed_54 == crime)
                })
                .collect()
        };
        self.pick_exemplar(&chosen)
    }

    /// Returns the first exemplar in `exemplar_data` whose model key equals `key`.
    pub fn find_exemplar_from_model_key(&self, key: &PersistResourceKey) -> Option<Rc<AutomataManagerExemplarData>> {
        self.exemplar_data
            .borrow()
            .iter()
            .find(|e| {
                e.model_key.type_id == key.type_id
                    && e.model_key.group_id == key.group_id
                    && e.model_key.instance_id == key.instance_id
            })
            .cloned()
    }

    /// Posts a notification message. It creates a standard message (taking a reference), sets its type, and stores the automaton's address as its void pointer (`SetVoid1`, slot 12, data 1). It then sets data 2 and data 3, posts the message through spMS2 (flag false), and releases it.
    pub fn post_notification_message(&self, msg_type: u32, a: Option<&Rc<dyn AutomatonInterface>>, d2: u32, d3: u32) {
        use framework::message2::Message2 as _;
        let ms = ms2().expect("SL::spMS2");
        let m = framework::message2::StandardMessage::with_type(msg_type);
        m.set_data(1, a.map_or(0, |a| Rc::as_ptr(a).cast::<()>() as u64));
        m.set_data(2, u64::from(d2));
        m.set_data(3, u64::from(d3));
        let mr: framework::message2::MessageRef = m;
        ms.message_post(&mr, false);
    }

    /// Serialises the manager: version 6 (`set_uint16`), then `active`, a bool, and one more field.
    /// Each automaton in the list is written as a serializable object.
    /// Then the size of the group table and its (group, count) pairs are written in table order. Returns true.
    pub fn write(&self, os: &dyn OStream) -> bool {
        os.set_uint16(6);
        os.set_sint32(self.rd(|s| s.max_count));
        write_bool(os, self.rd(|s| s.active));
        write_bool(os, self.rd(|s| s.emergency_paused) != 0);
        os.set_uint32(self.rd(|s| s.automata_count).cast_unsigned());
        let list: Vec<_> = self.automata.borrow().clone();
        for a in &list {
            write_gz_serializable(os, Some(a));
        }
        let m = self.source_building_counts.borrow();
        os.set_uint32(m.len().trunc::<u32>());
        for (k, v) in m.iter() {
            os.set_uint32(*k);
            os.set_uint32(*v);
        }
        true
    }

    /// Returns whether the group is present in the exemplar table.
    pub fn can_create_group(&self, group: u32) -> bool {
        self.exemplar_data_map.borrow().contains_key(&group)
    }

    /// Returns true and does nothing for a group that `can_create_group` refuses.
    /// Untracking a tracked group releases its automaton set, then erases its entry in the tracked-group map.
    /// Tracking a new group adds an empty set to the tracked-group map, then inserts every automaton in the list
    /// (in order) whose occupant is in the group (`is_occupant_group`).
    /// Inserted automata are Rc clones (the reference count is increased). Returns true.
    pub fn track_automata_group_instances(&self, this: &dyn AutomataManagerInterface, group: u32, track: bool) -> bool {
        if !self.can_create_group(group) {
            return true;
        }
        let found = self.tracked_groups.borrow().contains(&group);
        if !track {
            if !found {
                return true;
            }
            let mut set = std::mem::take(self.tracked_groups.borrow_mut().get_mut(&group).expect("tracked group"));
            this.release_automaton_set(&mut set);
            self.tracked_groups.borrow_mut().remove(&group);
            return true;
        }
        if found {
            return true;
        }
        self.tracked_groups.borrow_mut().insert(group, AutomatonSet::new());
        let list: Vec<_> = self.automata.borrow().clone();
        for a in list {
            let occ = a.as_occupant().expect("cISC4Automaton::AsOccupant");
            if !occ.is_occupant_group(group) {
                continue;
            }
            let mut m = self.tracked_groups.borrow_mut();
            let set = m.get_mut(&group).expect("tracked group");
            let key = ByAddress(a.clone());
            if !set.contains(&key) {
                set.insert(key);
            }
        }
        true
    }
}

// =============================================================================================
// AutomataManager, sheet R7-O0-10a: constructor, the message handlers, the automata list,
// dispatch locations, chase, sim speed and the tuning clock.
// =============================================================================================

thread_local! {
    /// Count of live static instances. StaticInit increments it and StaticShutdown decrements it.
    static STATIC_INSTANCE_COUNT: Cell<i32> = const { Cell::new(0) };
    /// The automaton the camera follows.
    static CAM_FOLLOW: RefCell<Option<Rc<dyn AutomatonInterface>>> = const { RefCell::new(None) };
    /// Flag set while the camera is changing.
    static CAMERA_CHANGING: Cell<bool> = const { Cell::new(false) };
    /// Simulation speed modifier value.
    static SIM_SPEED_MODIFIER: Cell<f32> = const { Cell::new(0.0) };
    /// Debug view handle. StaticShutdown calls slot 4, then releases it. Nothing sets it, so it stays null. Only StaticShutdown and RemoveAutomaton read it.
    static DEBUG_VIEW: RefCell<Option<Rc<dyn AutomataDebugView>>> = const { RefCell::new(None) };
    /// The path info view used by the road path cheat; `None` when it is not shown.
    static ROAD_PATH_VIEW: RefCell<Option<Rc<crate::path_info_view::PathInfoView>>> = const { RefCell::new(None) };
}

/// Static instance count of the automata manager.
pub fn static_instance_count() -> i32 {
    STATIC_INSTANCE_COUNT.with(std::cell::Cell::get)
}
/// Sets the static instance count during static initialisation.
pub fn set_static_instance_count(v: i32) {
    STATIC_INSTANCE_COUNT.with(|c| c.set(v));
}
/// The camera-follow target automaton, if any.
pub fn cam_follow() -> Option<Rc<dyn AutomatonInterface>> {
    CAM_FOLLOW.with(|c| c.borrow().clone())
}
/// Sets the camera-follow target automaton, or clears it with `None`.
pub fn set_sp_cam_follow(v: Option<Rc<dyn AutomatonInterface>>) {
    CAM_FOLLOW.with(|c| *c.borrow_mut() = v);
}
/// Whether the camera is currently changing.
pub fn camera_changing() -> bool {
    CAMERA_CHANGING.with(std::cell::Cell::get)
}
/// Sets whether the camera is currently changing.
pub fn set_camera_changing(v: bool) {
    CAMERA_CHANGING.with(|c| c.set(v));
}
/// The simulation speed modifier.
pub fn sim_speed_modifier() -> f32 {
    SIM_SPEED_MODIFIER.with(std::cell::Cell::get)
}
/// Interface for the automata debug view, which the manager invokes at static shutdown.
pub trait AutomataDebugView {
    fn shutdown(&self);
    /// Notified when an automaton is removed from the manager.
    fn automaton_removed(&self, a: &Rc<dyn AutomatonInterface>);
}
/// spRoadPathView.
pub fn road_path_view() -> Option<Rc<crate::path_info_view::PathInfoView>> {
    ROAD_PATH_VIEW.with(|c| c.borrow().clone())
}
/// Sets spRoadPathView (DoMessage(Message&), another sheet).
pub fn set_sp_road_path_view(v: Option<Rc<crate::path_info_view::PathInfoView>>) {
    ROAD_PATH_VIEW.with(|c| *c.borrow_mut() = v);
}

thread_local! {
    /// Whether ghost models are drawn; enabled by default.
    static GHOST_MODELS_ENABLED: Cell<bool> = const { Cell::new(true) };
}
/// Minimum orientation change required before lighting is recomputed, three values per zoom level, stored as raw f32 bit patterns.
const LIGHTING_MIN_ORIENTATION_CHANGE: [[u32; 3]; 5] = [
    [0x3e99_999a, 0x3ecc_cccd, 0x3e99_999a],
    [0x3e99_999a, 0x3ecc_cccd, 0x3e99_999a],
    [0x3e99_999a, 0x3ecc_cccd, 0x3e99_999a],
    [0x3e4c_cccd, 0x3ecc_cccd, 0x3e4c_cccd],
    [0x3e4c_cccd, 0x3ecc_cccd, 0x3e4c_cccd],
];
/// Minimum squared position change required before lighting is recomputed, one per zoom level, stored as raw f32 bit patterns.
const LIGHTING_MIN_POSITION_CHANGE_SQUARE: [u32; 5] = [0x4610_0000, 0x4610_0000, 0x4610_0000, 0x4580_0000, 0x4510_0000];

/// Whether ghost models are drawn; read by automaton ghost-model updates and by tank turret and barrel ghosts.
pub fn sb_ghost_models_enabled() -> bool {
    GHOST_MODELS_ENABLED.with(std::cell::Cell::get)
}
/// Sets whether ghost models are drawn. The ghost-models cheat calls this: the argument "off" disables ghost models, anything else enables them.
pub fn set_sb_ghost_models_enabled(v: bool) {
    GHOST_MODELS_ENABLED.with(|c| c.set(v));
}

/// The cheat message the cheat code manager sends to its message target:
/// p1 the cheat id, p2 a pointer to the typed text as a string (`Message::obj` in the
/// port, a string).
pub const MSG_CHEAT_CODE_V1: u32 = <msg::Cheat as MessageId>::ID;
/// The automata cheat codes: ghost models, road path view on and off, dispatch indicators, and player drive.
pub const CHEAT_GHOST_MODELS: u64 = 0xcc47_8b79;
pub const CHEAT_ROAD_PATH_ON: u64 = 0xe97f_cbc8;
pub const CHEAT_ROAD_PATH_OFF: u64 = 0xe97f_cbc9;
pub const CHEAT_DISPATCH_INDICATORS: u64 = 0x6bb3_54c7;
pub const CHEAT_PLAYER_DRIVE: u64 = 0x0b70_c96d;

/// `atoi` of the libc (`DoMessage`'s road path argument).
fn libc_atoi(s: &str) -> i32 {
    unsafe extern "C" {
        fn atoi(p: *const std::ffi::c_char) -> std::ffi::c_int;
    }
    let c = std::ffi::CString::new(s.split('\0').next().unwrap_or("")).expect("no NUL");
    // SAFETY: `c` is a NUL-terminated string alive across the call.
    unsafe { atoi(c.as_ptr()) }
}

/// The StringInterface* at p2 as text (slot 7 `ToChar`). The original does not test it.
fn cheat_text(m: &av_iface::Message) -> String {
    m.text().expect("cGZMessage p2: the cheat's cIGZString* (the original does not test)").to_string()
}

/// Enters the player drive view with no automaton and no message target.
fn enter_player_drive_view_none() {
    AutomataManager::enter_player_drive_view(None, None);
}

impl AutomataManager {
    /// Handles the automata cheat codes. Returns false for any id that is not an automata cheat. Otherwise it dispatches on the cheat id:
    /// - `CHEAT_GHOST_MODELS`: parses the cheat text into arguments. Ghost models are enabled unless the first argument is exactly "off". Returns true.
    /// - `CHEAT_ROAD_PATH_ON`: parses the cheat text into arguments. If there is no road path view yet, creates one, initialises it, sets it to ignore the depth buffer (after initialisation), and registers it with the renderer at (5, 1000); the renderer is assumed present. Then sets the view's numeric field to the first argument as an integer, or -1 if there is none. Returns true.
    /// - `CHEAT_ROAD_PATH_OFF`: if a road path view exists, removes it from the renderer, shuts it down, releases it and clears the reference. Returns true.
    /// - `CHEAT_DISPATCH_INDICATORS`: if both the dispatch manager and its vehicle view exist, shows all indicators with arguments 4 and false. Returns true.
    /// - `CHEAT_PLAYER_DRIVE`: parses the cheat text into arguments. If the first argument is exactly "reset", requests the city situation manager (the city is not checked for presence) and, if it is non-null, resets its tutorials. Otherwise enters the player drive view with no automaton. Returns true.
    /// - any other id: false.
    pub fn do_message_gz(&self, m: &mut av_iface::Message) -> bool {
        use framework::cmdline::CmdLine;
        if m.msg_type != MSG_CHEAT_CODE_V1 {
            return false;
        }
        let renderer = || ctx().renderer();
        let arg1_is = |cmd: &CmdLine, word: &str| {
            cmd.argc() >= 2 && cmd.argv(1).is_some_and(|a| a.len() == word.len() && a.as_bytes() == word.as_bytes())
        };
        match m.p1 {
            CHEAT_GHOST_MODELS => {
                let cmd = CmdLine::from_command_line(&cheat_text(m));
                set_sb_ghost_models_enabled(!arg1_is(&cmd, "off"));
                true
            }
            CHEAT_ROAD_PATH_ON => {
                let cmd = CmdLine::from_command_line(&cheat_text(m));
                let view = if let Some(v) = road_path_view() {
                    v
                } else {
                    let v = crate::path_info_view::PathInfoView::new();
                    set_sp_road_path_view(Some(v.clone()));
                    v.init();
                    v.set_should_ignore_depth_buffer(true);
                    let obj: Rc<dyn av_iface::ViewObject3DInterface> = v.clone();
                    renderer().add_view_object(Some(&obj), 5, 1000);
                    v
                };
                let n = if cmd.argc() >= 2 { libc_atoi(cmd.argv(1).unwrap_or("")) } else { -1 };
                view.network_filter.set(n.cast_unsigned());
                true
            }
            CHEAT_ROAD_PATH_OFF => {
                let Some(view) = road_path_view() else { return true };
                let obj: Rc<dyn av_iface::ViewObject3DInterface> = view.clone();
                renderer().remove_view_object(Some(&obj));
                view.shutdown();
                set_sp_road_path_view(None);
                true
            }
            CHEAT_DISPATCH_INDICATORS => {
                let Some(dm) = ctx().try_dispatch_manager() else { return true };
                let Some(view) = dm.get_dispatch_vehicle_view() else { return true };
                view.show_all_indicators(av_iface::app::DispatchVehicleView_TrackerType(4), false);
                true
            }
            CHEAT_PLAYER_DRIVE => {
                let cmd = CmdLine::from_command_line(&cheat_text(m));
                if arg1_is(&cmd, "reset") {
                    let city = ctx().city();
                    if let Some(csm) = city.get_city_situation_manager() {
                        csm.reset_tutorials();
                    }
                } else {
                    enter_player_drive_view_none();
                }
                true
            }
            _ => false,
        }
    }
}

// The cheat codes removed from the cheat manager at static shutdown; see `AUTOMATA_CHEAT_CODES` below.
// Message types handled by the automata manager's message handler, one per case.
pub const MSG_INSERT_NETWORK_OCCUPANT: u32 =
    <av_iface::msg::NetworkOccupantChanged as framework::message2::MessageId>::ID;
pub const MSG_ANIMATION_TICK: u32 = <msg::AnimationTick as MessageId>::ID;
/// BuildingOccupantInterface (`HandleInsertOccupant`, `-2015517783`).
pub const IID_BUILDING_OCCUPANT_QI: u32 = 0x87dda3a9;
/// NetworkOccupantInterface (`HandleRemoveOccupant`, `-1474170988`).
pub const IID_NETWORK_OCCUPANT_QI: u32 = 0xa821ef94;
/// Occupant type ID of buildings. Network pieces use 0xc772bf98.
pub const OCCUPANT_TYPE_BUILDING: u32 = 0x278128a0;
pub const OCCUPANT_TYPE_NETWORK: u32 = 0xc772bf98;
/// The property `DoMessage` asks occupants for before HandleInsert/RemoveOccupant (`43140315`).
pub const PROP_SKIP_AUTOMATA_TRACKING: u32 = 0x029244db;
/// 100% as a fraction, 1.0.
const K_PERCENTAGE_ONE_HUNDRED: f32 = 1.0;
/// The view input control ID `IsDrivingMode` compares with (`728798838`).
pub const VIEW_INPUT_CONTROL_PLAYER_DRIVE: u32 = 0x2b709676;

/// tDispatchLocation (sizeof 0x18): the av_iface value type (J2).
pub type DispatchLocation = av_iface::tDispatchLocation;

fn dispatch_location(loc: &tDispatchLocation) -> &DispatchLocation {
    loc
}

/// Visible area of the view as (x1, z1, x2, z2), as recorded when the view changes.
fn view_utilities_visible_area() -> [f32; 4] {
    let r = ctx().view_utilities().view_rect();
    [r.x1, r.y1, r.x2, r.y2]
}

/// Camera point and zoom level from the view utilities, as used by scroll handling.
fn view_utilities_camera_and_zoom() -> ([f32; 3], usize) {
    let v = ctx().view_utilities();
    (v.eye(), v.zoom().wrap::<usize>())
}

/// Squared scroll granularity per zoom level, stored as raw f32 bit patterns. Indexing past zoom 4 panics.
const AUTOMATA_SCROLL_GRANULARITY_SQUARED: [u32; 5] = [0x4853_b3d7, 0x476d_28f5, 0x464f_5c28, 0x4544_0000, 0x44c8_0000];
fn scroll_granularity_squared(zoom: usize) -> f32 {
    f32::from_bits(AUTOMATA_SCROLL_GRANULARITY_SQUARED[zoom])
}

/// The view's occupant filter (a new reference to it), or none. The view info is the filter itself, held as a reference-counted trait object inside `dyn Any`. The 3D view is not checked for presence.
fn view3d_occupant_filter() -> Option<Rc<dyn OccupantFilterInterface>> {
    let v = ctx().view3d();

    v.get_current_view_filter_info()
}

/// The visibility given by activation and when an automaton is added: `active`,
/// or false when the view's filter leaves its occupant out.
fn filtered_visibility(
    filter: Option<&Rc<dyn OccupantFilterInterface>>,
    a: &dyn AutomatonInterface,
    active: bool,
) -> bool {
    match filter {
        None => active,
        Some(f) => {
            let occ = a.as_occupant();
            if f.is_occupant_included(occ.as_ref()) { active } else { false }
        }
    }
}

/// Squared length of the line between two points.
fn length_of_line_squared(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    ::av_lib::geometry_utilities::GeometryUtilities::length_of_line_squared(a, b)
}

/// The insertion done when an occupant's group changes and when an automaton is added: the automaton
/// goes into the set
/// of every tracked group (table order) its occupant belongs to (`is_occupant_group`), once (the Rc
/// clone on insert).
fn track_automaton_in_groups(map: &RefCell<UnorderedMap<u32, AutomatonSet>>, a: &Rc<dyn AutomatonInterface>) {
    let keys: Vec<u32> = map.borrow().keys().copied().collect();
    for g in keys {
        let occ = a.as_occupant().expect("cISC4Automaton::AsOccupant");
        if !occ.is_occupant_group(g) {
            continue;
        }
        let mut m = map.borrow_mut();
        let set = m.get_mut(&g).expect("tracked group");
        let key = ByAddress(a.clone());
        if !set.contains(&key) {
            set.insert(key);
        }
    }
}

/// The set type of the tracked-group map's values (an unordered set of automatons, hashed by
/// address).
pub type AutomatonSet = UnorderedSet<ByAddress<Rc<dyn AutomatonInterface>>, AutomataManagerAutomatonPtrHash>;

/// Reads a layer's clock curve into the already borrowed tuning parameters. The clock curve is created empty if missing; if the property is present, its response curve data is set from it.
pub fn read_tuning_clock_into(
    tp: &mut AutomataTuningParams,
    h: &dyn PropertyHolderInterface,
    id: u32,
    layer: AutomataManager_PopulateLayer,
) {
    let curve = tp.clock_curves.get_or_insert_with(layer.0, ResponseCurve::new);
    let Some(p) = h.get_property(id) else { return };
    set_response_curve_data_from_property(curve, &p);
}

/// Recalculates the simulation speed modifier from the tuning values, according to the sim's paused state. Returns the paused flag, which is set only when the game preference is unpaused but the sim is paused.
pub fn calculate_sim_speed_modifier_impl() -> bool {
    SIM_SPEED_MODIFIER.with(|c| c.set(1.0));
    set_sim_speed_paused(false);
    let Some(sim) = ctx().try_simulator() else { return sim_speed_paused() };
    let vm = ctx().vehicle_manager();
    let tp = |i: usize| with_tuning_params(|tp| tp.sim_speed_modifiers[i]);
    let v = if vm.is_driving_mode() {
        tp(3)
    } else if !sim.is_emergency_paused() && preferences_pause_slows_automata() {
        if sim.is_paused() {
            SIM_SPEED_MODIFIER.with(|c| c.set(0.0));
            set_sim_speed_paused(true);
            return sim_speed_paused();
        }
        match sim.get_sim_speed() {
            0 => tp(0),
            2 => tp(2),
            _ => tp(1),
        }
    } else {
        tp(0)
    };
    SIM_SPEED_MODIFIER.with(|c| c.set(v));
    sim_speed_paused()
}

/// Reads a one-byte flag from the game preferences; true when it is set.
fn preferences_pause_slows_automata() -> bool {
    ctx().sc4().get_preferences().u8_at(0xf18) != 0
}

impl Default for AutomataManager {
    fn default() -> Self {
        Self::new()
    }
}

impl AutomataManager {
    /// Creates the manager with all fields zeroed, except: active is set to true, the random generator is seeded with -1, and both hash tables use a max load factor of 1.0.
    pub fn new() -> Self {
        let m = Self::zeroed();
        m.put_active(true);
        *m.random.borrow_mut() = framework::random::RandomSuper::new(0xffff_ffff);
        m
    }

    /// Sets the paused flag.
    pub fn pause(&self) {
        self.put_paused(true);
    }
    /// Clears the paused flag.
    pub fn resume(&self) {
        self.put_paused(false);
    }
    /// Whether the manager is paused.
    pub fn is_paused(&self) -> bool {
        self.rd(|s| s.paused)
    }
    /// Returns the minimum zoom level, zero-extended to i32.
    pub fn get_min_zoom(&self) -> i32 {
        i32::from(self.rd(|s| s.min_zoom))
    }
    /// Borrows the exemplar data map mutably.
    pub fn get_exemplar_data_map(&self) -> std::cell::RefMut<'_, BTreeMap<u32, Vec<u32>>> {
        self.exemplar_data_map.borrow_mut()
    }
    /// Whether the manager is active.
    pub fn is_active(&self) -> bool {
        self.rd(|s| s.active)
    }
    /// Borrows the list of exemplar data mutably.
    pub fn get_exemplar_data(&self) -> std::cell::RefMut<'_, Vec<Rc<AutomataManagerExemplarData>>> {
        self.exemplar_data.borrow_mut()
    }
    /// Handles insertion of a network occupant; always returns true.
    pub fn handle_insert_network_occupant(&self, _o: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        true
    }
    /// Handles removal of a network occupant; always returns true.
    pub fn handle_remove_network_occupant(&self, _o: Option<&Rc<dyn NetworkOccupantInterface>>) -> bool {
        true
    }
    /// Handles a render-properties change; always returns true.
    pub fn handle_render_properties_changed(&self) -> bool {
        true
    }
    /// Always returns `None`.
    pub fn dispatch_new(&self) -> Option<Rc<dyn AutomatonInterface>> {
        None
    }
    /// Always returns `None`.
    pub fn dispatch_existing(&self) -> Option<Rc<dyn AutomatonInterface>> {
        None
    }
    /// Returns the `sbCameraChanging` flag.
    pub fn is_camera_follow_updating(&self) -> bool {
        camera_changing()
    }

    /// The last instance clears the camera follow, shuts the debug view and the road path view down, and unregisters the five cheat codes from `SL::spCCM`. Returns true.
    pub fn static_shutdown(&self, this: &dyn AutomataManagerInterface) -> bool {
        let n = STATIC_INSTANCE_COUNT.with(|c| {
            c.set(c.get().wrapping_sub(1));
            c.get()
        });
        if n != 0 {
            return true;
        }
        this.set_camera_follow(None);
        if let Some(v) = DEBUG_VIEW.with(|c| c.borrow_mut().take()) {
            v.shutdown();
        }
        if let Some(v) = ROAD_PATH_VIEW.with(|c| c.borrow_mut().take()) {
            v.shutdown();
        }
        if let Some(ccm) = ctx().try_ccm() {
            // Unregisters each cheat code, in the order the five ids are listed.
            for (id, _) in AUTOMATA_CHEAT_CODES {
                ccm.unregister_cheat_code(id);
            }
        }
        true
    }

    /// Does nothing while `spPlayerDriveView` exists. Otherwise a new player-drive view input control becomes `spPlayerDriveView` (`AddRef`) and is set as `SL::spView3D`'s current view input control with `SetCurrentViewInputControl(it, 2)`, which clears the stack.
    /// Without an automaton, `EnterChoosingMode` is called. With one, its priority is set to 255, the vehicle manager's max count is set to the tuned vehicle count when the manager exists, and `EnterDrivingMode(it, false)` is called.
    /// A target is added as a callback target last.
    /// The priority is set on the automaton's class part, because setting it is not part of the automaton interface.
    pub fn enter_player_drive_view(a: Option<&Rc<dyn AutomatonInterface>>, target: Option<&TargetRef>) {
        if player_drive_view().is_some() {
            return;
        }
        let v = crate::view_input_control_player_drive::ViewInputControlPlayerDrive::new();
        v.add_ref();
        set_sp_player_drive_view(Some(v.clone() as Rc<dyn PlayerDriveView>));
        let view = ctx().view3d();
        view.set_current_view_input_control(
            Some(&(v.clone() as Rc<dyn av_iface::ViewInputControlInterface>)),
            av_iface::View3DWin_ViewInputControlStackOperation(2),
        );
        match a {
            None => v.enter_choosing_mode(),
            Some(a) => {
                let c = automaton_class(a);
                c.automaton().set_priority(255);
                if let Some(vm) = ctx().try_vehicle_manager() {
                    let n = with_tuning_params(|tp| tp.player_drive_max_count);
                    // The live-play cap is applied at runtime (AutomataManager::no_fade_cap).
                    vm.set_max_count(n.cast_signed());
                }
                v.enter_driving_mode(Some(a), false);
            }
        }
        if let Some(t) = target {
            v.add_callback_target(Some(t));
        }
    }

    /// Resets the vehicle manager's max count to the tuning's base value, then releases `spPlayerDriveView`.
    pub fn exit_player_drive_view() {
        if let Some(vm) = ctx().try_vehicle_manager() {
            let n = with_tuning_params(|tp| tp.int_params[0]);
            // The live-play cap is applied at runtime (AutomataManager::no_fade_cap).
            vm.set_max_count(n.cast_signed());
        }
        let v = PLAYER_DRIVE_VIEW.with(|c| c.borrow_mut().take());
        drop(v);
    }

    /// Whether the current view input control of `SL::spView3D` has the driving-mode ID 0x2b709676.
    /// `SL::spView3D` is used without a null check. This crate's copy is the one set by `set_sp_view3d` in helicopter.rs, which the 3D view's creator calls, because the `av_iface::sl` module has no slot for it.
    pub fn is_driving_mode(&self) -> bool {
        let v = crate::helicopter::view3d().expect("SL::spView3D (the original does not test it)");
        Self::is_driving_mode_with(&*v)
    }

    /// Checks the view's current input control: `false` if there is none, otherwise true when its ID is 0x2b709676.
    pub fn is_driving_mode_with(view: &dyn av_iface::View3DWinInterface) -> bool {
        match view.get_current_view_input_control() {
            Some(c) => c.get_id() == VIEW_INPUT_CONTROL_PLAYER_DRIVE,
            None => false,
        }
    }

    /// Every call here is a virtual call. The objects arrive typed: the `Object` slot, as the occupant senders use, or the `SetVoidN` objects (the view filters and the controller).
    pub fn do_message_2(&self, this: &dyn AutomataManagerInterface, msg: &framework::message2::MessageRef) -> bool {
        use framework::message2::{take_unknown, take_void_object};
        msg::match_msg!(msg {
            msg::NetworkOccupantChanged(_) => {
                // Requires both the `Object` slot and the data-1 value to be non-zero, then calls `HandleInsertNetworkOccupant` with the slot unchanged. The catalog type reads it as the network occupant the senders store there.
                let m = framework::message2::receive::<av_iface::msg::NetworkOccupantChanged>(&**msg)
                    .expect("type checked");
                if m.occupant.is_none() || !m.flag_set {
                    return true;
                }
                this.handle_insert_network_occupant(m.occupant.as_ref());
                // port-only mod site (no mod: a flag store): the traffic network changed.
                crate::mod_hooks::network_changed();
                // This exists only in Avenue: the object mods learn of the network piece; nothing is built when none listens.
                if av_mods::site_objects::wants_objects(avenue_mod_api::ObjectKind::Network)
                    && let Some(n) = m.occupant.as_ref()
                {
                    av_mods::site_objects::object_changed(|| {
                        let (mut x, mut z) = (0u32, 0u32);
                        n.get_occupied_cell(&mut x, &mut z);
                        let live = avenue_mod_api::ObjRef::from_raw(n.as_occupant().map_or(0, |o| o.creation_serial()));
                        av_mods::site_objects::ObjectChange {
                            kind: avenue_mod_api::ObjectKind::Network,
                            change: avenue_mod_api::ChangeKind::Created,
                            holder: live,
                            live,
                            // The lowest network type the piece is of (a piece may carry several).
                            type_id: (0..13).find(|&t| n.is_of_type(av_iface::NetworkManager_eNetworkType(t))).unwrap_or(0),
                            cell: avenue_mod_api::CellXZ { x: x.cast_signed(), z: z.cast_signed() },
                        }
                    });
                }
                true
            }
            msg::ScrollEnd(_) => {
                self.put_scrolling(0);
                this.handle_view_changed();
                true
            }
            msg::ViewRotated(_) => {
                if self.rd(|s| s.scrolling) != 0 {
                    return true;
                }
                let (cam, zoom) = view_utilities_camera_and_zoom();
                let d = length_of_line_squared(&self.rd(|s| s.last_scroll_camera_point), &cam);
                if d > scroll_granularity_squared(zoom) {
                    self.put_last_scroll_camera_point(cam);
                    this.handle_view_changed();
                }
                true
            }
            msg::ViewChanged(_) => {
                this.handle_view_changed();
                true
            }
            msg::CityPreShutdown(_) => {
                this.destroy_automata();
                true
            }
            msg::OccupantRemoved(_) | msg::OccupantInserted(_) => {
                let occ = take_unknown::<dyn OccupantInterface>(&**msg).expect("GetVoid1 null: the original crashes");
                let h = occ.as_property_holder().expect("cISC4Occupant::AsPropertyHolder");
                if h.has_property(PROP_SKIP_AUTOMATA_TRACKING) {
                    return true;
                }
                if msg.get_type() == <msg::OccupantRemoved as MessageId>::ID {
                    this.handle_remove_occupant(Some(&occ));
                } else {
                    this.handle_insert_occupant(Some(&occ));
                }
                true
            }
            msg::PreViewFilterChange(_) => {
                // The first void object is the old filter information, the second the new one. The view's sender in view3_d_win.rs writes the address of each `Option<Rc<ViewFilterInformation>>`, as prop_manager.rs reads it.
                let filter = |n: usize| {
                    let p = msg.get_data(n) as *const Option<Rc<ViewFilterInformation>>;
                    // SAFETY: a non-zero slot is the address of the sender's Option, alive for the
                    // whole MessageSend this handler runs in.
                    if p.is_null() { None } else { unsafe { (*p).clone() } }
                };
                let (old, new) = (filter(1), filter(2));
                this.handle_view_filter_changed(new.as_deref(), old.as_deref());
                true
            }
            msg::ScrollBegin(_) => {
                self.put_scrolling(1);
                true
            }
            msg::EmergencyPause(_) => {
                self.put_emergency_paused(u8::from(msg.get_data(1) != 0));
                true
            }
            msg::AnimationTick(_) => {
                let ticks =
                    <msg::AnimationTick as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().elapsed_ms;
                // The third data value holds a float's bit pattern.
                let dt = f32::from_bits(
                    <msg::AnimationTick as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().elapsed_s,
                );
                this.do_animation_tick(ticks, dt);
                true
            }
            msg::AutomataControllerRemoved(_) => {
                // The first void object is the controller, stored there by the controller-message sender.
                let c = take_void_object::<dyn AutomataControllerInterface>(&**msg, 1);
                this.handle_remove_controller(c.as_ref());
                true
            }
            msg::CityPostInit(_) => {
                this.handle_post_city_init();
                true
            }
            msg::OccupantGroupAdded(_) => {
                // The occupant's the interface lookup (0xa9b40f05): the AutomatonInterface.
                if let Some(a) = take_unknown::<dyn AutomatonInterface>(&**msg) {
                    this.handle_occupant_group_changed(Some(&a));
                }
                true
            }
            msg::EffectsParsed(_) => {
                this.handle_render_properties_changed();
                true
            }
            msg::BuildingCompletion(_) => {
                let b = take_unknown::<dyn BuildingOccupantInterface>(&**msg).expect("GetVoid1 null: the original crashes");
                if b.get_completion_percent().0 >= K_PERCENTAGE_ONE_HUNDRED {
                    this.handle_new_building(Some(&b));
                }
                true
            }
            _ => true,
        })
    }

    /// Saves the previous visible area, grows the view's visible area by 64 on each side, then calls `UpdateZoomAndRotation`. Returns true.
    pub fn handle_view_changed(&self, this: &dyn AutomataManagerInterface) -> bool {
        let old = self.rd(|s| s.visible_area);
        self.put_previous_visible_area([
            u64::from(old[0].to_bits()) | (u64::from(old[1].to_bits()) << 32),
            u64::from(old[2].to_bits()) | (u64::from(old[3].to_bits()) << 32),
        ]);
        let v = view_utilities_visible_area();
        self.put_visible_area([v[0] + -64.0, v[1] + -64.0, v[2] + 64.0, v[3] + 64.0]);
        this.update_zoom_and_rotation();
        true
    }

    /// Calls `HandleViewChanged` when the zoom changed. Returns true.
    pub fn handle_view_zoom_changed(&self, this: &dyn AutomataManagerInterface, old: i32, new: i32) -> bool {
        if old != new {
            this.handle_view_changed();
        }
        true
    }

    /// When the first flag is set, automata without flag 0x8000 are initialized, and the rest are removed from the list and shut down.
    /// When the building-count flag is set, the source building counts are recounted from the city's occupants in those groups.
    /// Then the view-changed handler runs.
    pub fn handle_post_city_init(&self, this: &dyn AutomataManagerInterface) {
        if self.rd(|s| s.read_flag) != 0 {
            let list: Vec<_> = self.automata.borrow().clone();
            for a in list {
                if !a.check_automata_flag(0x8000) {
                    a.init();
                    continue;
                }
                {
                    let mut l = self.automata.borrow_mut();
                    if let Some(i) = l.iter().position(|x| Rc::ptr_eq(x, &a)) {
                        l.remove(i);
                    }
                }
                self.put_automata_count(self.rd(|s| s.automata_count).wrapping_sub(1));
                this.remove_automaton_internal(Some(&a));
                a.shutdown();
                drop(a);
            }
            if self.rd(|s| s.recount_buildings) != 0 {
                let mut groups: Vec<u32> = Vec::with_capacity(self.source_building_counts.borrow().len());
                for (k, v) in self.source_building_counts.borrow_mut().iter_mut() {
                    groups.push(*k);
                    *v = 0;
                }
                self.nonzero_source_buildings.set(0);
                let filter: Rc<dyn OccupantFilterInterface> =
                    Rc::new(::av_lib::occupant_filter::OccupantGroupOccupantFilter::from_vec(&groups));
                let om = ctx().occupant_manager();
                let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
                if om.get_occupants_by_b_box_filter(&mut list, None, None, Some(&filter), 0xffff_ffff) {
                    for o in &list {
                        let mut set = BTreeSet::new();
                        o.get_occupant_groups(&mut set);
                        for g in &set {
                            if let Some(n) = self.source_building_counts.borrow_mut().get_mut(g) {
                                let prev = *n;
                                *n = prev.wrapping_add(1);
                                if prev == 0 && *n != 0 {
                                    self.nonzero_source_buildings.set(self.nonzero_source_buildings.get() + 1);
                                } else if prev != 0 && *n == 0 {
                                    self.nonzero_source_buildings
                                        .set(self.nonzero_source_buildings.get().saturating_sub(1));
                                }
                            }
                        }
                    }
                    om.release_occupant_list(&mut list);
                }
            }
        }
        this.handle_view_changed();
    }

    /// The automaton is added to the set of every tracked group its occupant now belongs to. Nothing is removed.
    pub fn handle_occupant_group_changed(&self, a: Option<&Rc<dyn AutomatonInterface>>) {
        if self.tracked_groups.borrow().is_empty() {
            return;
        }
        track_automaton_in_groups(&self.tracked_groups, a.expect("cISC4Automaton*"));
    }

    /// Adds one to the source building count of each of the building's occupant groups (in ascending order) that is counted. Returns true.
    pub fn handle_new_building(&self, b: Option<&Rc<dyn BuildingOccupantInterface>>) -> bool {
        let occ = b.expect("cISC4BuildingOccupant*").as_occupant();
        let mut set = BTreeSet::new();
        occ.get_occupant_groups(&mut set);
        for g in &set {
            if let Some(n) = self.source_building_counts.borrow_mut().get_mut(g) {
                let prev = *n;
                *n = prev.wrapping_add(1);
                if prev == 0 && *n != 0 {
                    self.nonzero_source_buildings.set(self.nonzero_source_buildings.get() + 1);
                } else if prev != 0 && *n == 0 {
                    self.nonzero_source_buildings.set(self.nonzero_source_buildings.get().saturating_sub(1));
                }
            }
        }
        true
    }

    /// A finished building (completion of 100% or more) goes to `HandleNewBuilding`. Returns true.
    pub fn handle_insert_occupant(
        &self,
        this: &dyn AutomataManagerInterface,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let occ = occ.expect("cISC4Occupant*");
        if occ.get_type() != OCCUPANT_TYPE_BUILDING {
            return true;
        }
        if let Some(b) = occ.as_building_occupant()
            && b.get_completion_percent().0 >= K_PERCENTAGE_ONE_HUNDRED
        {
            this.handle_new_building(Some(&b));
        }
        true
    }

    /// A network piece goes to `HandleRemoveNetworkOccupant`. Then one is subtracted from each nonzero source building count, in table order, of a group the occupant is in. Returns true.
    pub fn handle_remove_occupant(
        &self,
        this: &dyn AutomataManagerInterface,
        occ: Option<&Rc<dyn OccupantInterface>>,
    ) -> bool {
        let occ = occ.expect("cISC4Occupant*");
        if occ.get_type() == OCCUPANT_TYPE_NETWORK
            && let Some(n) = occ.as_network_occupant()
        {
            this.handle_remove_network_occupant(Some(&n));
            // port-only mod site (no mod: a flag store): the traffic network changed.
            crate::mod_hooks::network_changed();
            // This exists only in Avenue: the object mods learn of the network piece; nothing is built when none listens.
            if av_mods::site_objects::wants_objects(avenue_mod_api::ObjectKind::Network)
                && let Some(n) = Some(&n)
            {
                av_mods::site_objects::object_changed(|| {
                    let (mut x, mut z) = (0u32, 0u32);
                    n.get_occupied_cell(&mut x, &mut z);
                    let live = avenue_mod_api::ObjRef::from_raw(n.as_occupant().map_or(0, |o| o.creation_serial()));
                    av_mods::site_objects::ObjectChange {
                        kind: avenue_mod_api::ObjectKind::Network,
                        change: avenue_mod_api::ChangeKind::Removed,
                        holder: live,
                        live,
                        // The lowest network type the piece is of (a piece may carry several).
                        type_id: (0..13).find(|&t| n.is_of_type(av_iface::NetworkManager_eNetworkType(t))).unwrap_or(0),
                        cell: avenue_mod_api::CellXZ { x: x.cast_signed(), z: z.cast_signed() },
                    }
                });
            }
        }
        if self.nonzero_source_buildings.get() == 0 {
            return true;
        }
        // The table is walked in place, in table order, with one group query per nonzero entry. Each
        // count changes on its own and `is_occupant_group` only reads the occupant, so no copy of the
        // keys is needed: the counts and the queries are those of a walk over a copied key list.
        let mut emptied = 0usize;
        self.source_building_counts.borrow_mut().for_each_mut(|k, n| {
            if *n != 0 && occ.is_occupant_group(*k) {
                *n -= 1;
                if *n == 0 {
                    emptied += 1;
                }
            }
        });
        self.nonzero_source_buildings.set(self.nonzero_source_buildings.get().saturating_sub(emptied));
        true
    }

    /// Calls `HandleRemoveController` on every automaton. Returns true.
    pub fn handle_remove_controller(&self, c: Option<&Rc<dyn AutomataControllerInterface>>) -> bool {
        let list: Vec<_> = self.automata.borrow().clone();
        for a in list {
            automaton_class(&a).handle_remove_controller(c);
        }
        true
    }

    /// Stores the active flag, then sets each automaton's visibility through the view's filter. Returns the stored flag.
    pub fn activate(&self, active: bool) -> bool {
        self.put_active(active);
        let filter = view3d_occupant_filter();
        let list: Vec<_> = self.automata.borrow().clone();
        for a in list {
            a.set_visible(filtered_visibility(filter.as_ref(), &*a, self.rd(|s| s.active)));
        }
        drop(filter);
        self.rd(|s| s.active)
    }

    /// Creates the automaton with `CreateAutomatonInternal`, adds the callback, sets its position, sets its orientation when one is given, adds it with `AddAutomaton`, then releases the local reference.
    #[allow(clippy::too_many_arguments)]
    pub fn create_automaton(
        &self,
        this: &dyn AutomataManagerInterface,
        group: u32,
        pos: &Vector3,
        kind: u32,
        key: &PersistResourceKey,
        target: Option<&Rc<dyn av_iface::MessageTarget2Interface>>,
        priority: u8,
        orientation: Option<&Vector3>,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        let _ = group;
        let a = this.create_automaton_internal(group, kind, key, None, priority)?;
        a.add_callback(target);
        a.set_position(&[pos.x, pos.y, pos.z]);
        if let Some(o) = orientation {
            a.set_orientation(&[o.x, o.y, o.z]);
        }
        this.add_automaton(Some(&a));
        Some(a)
    }

    /// When the count is at its maximum, the first automaton of lower priority is removed with `remove`, not immediately. Returns true when one was removed.
    pub fn adjust_count_for_automaton(&self, priority: u8) -> bool {
        if priority == 0 || (self.rd(|s| s.automata_count).cast_unsigned()) >= self.effective_max_count_limit() {
            return false;
        }
        let list: Vec<_> = self.automata.borrow().clone();
        for a in list {
            if a.get_priority() < priority {
                a.remove(false);
                return true;
            }
        }
        false
    }

    /// A point at a random distance and direction from `center`. The distance is `(max * r - min) + min`, computed in double precision. Without flag 0x40000 the direction is flat and the height is the terrain height. The last argument is not read.
    #[allow(clippy::too_many_arguments)]
    pub fn get_random_creation_point(
        &self,
        this: &dyn AutomataManagerInterface,
        group: u32,
        center: &Vector3,
        min_r: f32,
        max_r: f32,
        out: &mut Vector3,
        flags: u32,
    ) -> bool {
        if !this.can_create_group(group) {
            return false;
        }
        let city = ctx().city();
        let count = city.cell_count_x().to_f32_lossy();
        let width = city.cell_width_x() * count;
        // A branch-free minimum of `width` and `max_r`.
        let clamped = if width < max_r { width } else { max_r };
        let max_r = if max_r < min_r { min_r } else { clamped };
        let min_d = f64::from(min_r);
        let mut rng = self.random.borrow_mut();
        let r = rng.random_double_uniform();
        let dist = ((f64::from(max_r) * r - min_d) + min_d).to_f32_lossy();
        let r = rng.random_double_uniform();
        out.x = (r + r + -1.0).to_f32_lossy();
        out.y = if flags & 0x40000 != 0 { rng.random_double_uniform().to_f32_lossy() } else { 0.0 };
        let r = rng.random_double_uniform();
        drop(rng);
        let z = (r + r + -1.0).to_f32_lossy();
        let (x, y) = (out.x, out.y);
        let len = (z * z + (y * y + x * x)).sqrt();
        let inv = SCENE_K_ONE / len;
        let (x, y, z) = (x * inv, y * inv, inv * z);
        out.x = x * dist + center.x;
        out.y = y * dist + center.y;
        out.z = z * dist + center.z;
        if flags & 0x40000 == 0 {
            let t = ctx().terrain();
            out.y = t.get_altitude(out.x, out.z);
        }
        true
    }

    /// Gives the location as a cell rectangle. A building gives its city cells and, when a lot is at (x1, y2) in the city's lot manager, the lot's rectangle. Another occupant gives its position's cell. A point gives its cell, using the cell floor below. A cell or cell rectangle is used as is.
    pub fn translate_dispatch_location_rect(&self, loc: &tDispatchLocation, r: &mut GridRect<i32>) -> bool {
        let loc = dispatch_location(loc);
        match loc.kind {
            0 => {
                let Some(o) = loc.occupant.as_ref() else { return false };
                let city = ctx().city();
                if o.get_type() == OCCUPANT_TYPE_BUILDING {
                    o.get_bounding_city_cells(r);
                    let lm = city.get_lot_manager().expect("cISC4City::GetLotManager");
                    if let Some(lot) = lm.get_lot(r.x1, r.y2, false) {
                        lot.get_bounding_rect(r);
                    }
                    return true;
                }
                let mut p = [SCENE_K_ZERO; 3];
                o.get_position(&mut p);
                let (mut cx, mut cz) = (0i32, 0i32);
                city.position_to_cell(p[0], p[2], &mut cx, &mut cz);
                r.x1 = cx;
                r.x2 = cx;
                r.y1 = cz;
                r.y2 = cz;
                true
            }
            1 => {
                let cx = cell_floor(f32::from_bits(loc.words[0]) * 0.0625);
                r.x2 = cx;
                r.x1 = cx;
                let cz = cell_floor(0.0625 * f32::from_bits(loc.words[2]));
                r.y2 = cz;
                r.y1 = cz;
                true
            }
            2 => {
                r.x2 = loc.words[0].cast_signed();
                r.x1 = loc.words[0].cast_signed();
                r.y2 = loc.words[1].cast_signed();
                r.y1 = loc.words[1].cast_signed();
                true
            }
            3 => {
                r.x1 = loc.words[0].cast_signed();
                r.y1 = loc.words[1].cast_signed();
                r.x2 = loc.words[2].cast_signed();
                r.y2 = loc.words[3].cast_signed();
                true
            }
            _ => false,
        }
    }

    /// Gives the location as a point. An occupant gives its position. A point is used as is. A cell gives its center, or a cell rectangle the midpoint of its corner centers, at the road network's altitude.
    pub fn translate_dispatch_location_point(&self, loc: &tDispatchLocation, p: &mut Vector3) -> bool {
        let loc = dispatch_location(loc);
        let city = || ctx().city();
        match loc.kind {
            0 => {
                let Some(o) = loc.occupant.as_ref() else { return false };
                let mut v = [p.x, p.y, p.z];
                o.get_position(&mut v);
                *p = Vector3 { x: v[0], y: v[1], z: v[2] };
                return true;
            }
            1 => {
                p.x = f32::from_bits(loc.words[0]);
                p.y = f32::from_bits(loc.words[1]);
                p.z = f32::from_bits(loc.words[2]);
                return true;
            }
            2 => {
                let (mut x, mut z) = (p.x, p.z);
                city().cell_center_to_position(loc.words[0].cast_signed(), loc.words[1].cast_signed(), &mut x, &mut z);
                p.x = x;
                p.z = z;
            }
            3 => {
                let k = SCENE_K_ZERO;
                let (mut x1, mut z1, mut x2, mut z2) = (k, k, k, k);
                city().cell_center_to_position(
                    loc.words[0].cast_signed(),
                    loc.words[1].cast_signed(),
                    &mut x1,
                    &mut z1,
                );
                city().cell_center_to_position(
                    loc.words[2].cast_signed(),
                    loc.words[3].cast_signed(),
                    &mut x2,
                    &mut z2,
                );
                // l80 = (x1, y1=k_zero), l72 = z1; the y pair is k_zero - k_zero.
                let (y1, y2) = (k, k);
                let dx = x2 - x1;
                let dy = y2 - y1;
                let dz = z2 - z1;
                let h = SCENE_K_ONE * 0.5;
                p.x = dx * h + x1;
                p.y = dy * h + y1;
                p.z = h * dz + z1;
            }
            _ => return false,
        }
        let net = self.traffic_network.borrow().clone().expect("cSC4AutomataManager +0xaf0");
        p.y = net.get_road_altitude(p.x, p.z);
        true
    }

    /// `chaser` pushes the chase state onto `target` and is added as a callback target of `target`. Returns false when either is missing or busy.
    pub fn chase_automaton(
        &self,
        chaser: Option<&Rc<dyn AutomatonInterface>>,
        target: Option<&Rc<dyn AutomatonInterface>>,
    ) -> bool {
        let (Some(a), Some(b)) = (chaser, target) else { return false };
        if Rc::ptr_eq(a, b) {
            return false;
        }
        if a.find_state(16).is_some()
            || a.check_automata_flag(64)
            || a.check_automata_flag(1)
            || a.find_state(52).is_some()
        {
            return false;
        }
        if !a.push_state(52, None, -1.0, false, 0, 0, None) {
            return false;
        }
        let Some(s) = a.get_state() else { return false };
        let chased = {
            let mut st = s.borrow_mut();
            let chase = st.as_state_mut::<AutomataStateChase>().expect("tAutomataStateChase");
            let same = chase.target.as_ref().is_some_and(|x| Rc::ptr_eq(x, b));
            if !same {
                chase.target = Some(b.clone());
            }
            chase.target.clone()
        };
        if let Some(t) = callback_target(Rc::clone(a) as Rc<dyn Object>, a.as_serializable().as_ref()) {
            chased.expect("tAutomataStateChase +0x38").add_callback(Some(&t));
        }
        true
    }

    /// Every instance of the group within `radius` of `target` chases it, or only the nearest one, strictly closer than radius².
    /// The group is walked in creation order, so the chasers start in that order and, on an exact distance tie, the first-created one is the nearest.
    pub fn chase_automaton_by_group(
        &self,
        this: &dyn AutomataManagerInterface,
        group: u32,
        radius: f32,
        target: Option<&Rc<dyn AutomatonInterface>>,
        all: bool,
    ) -> bool {
        let Some(t) = target else { return false };
        let mut l80 = [SCENE_K_ZERO; 3];
        let mut l96 = [SCENE_K_ZERO; 3];
        t.get_position(&mut l96);
        let mut set: AutomatonSet = UnorderedSet::new();
        if !this.get_instances_of_group(group, &mut set) {
            return false;
        }
        let r2 = radius * radius;
        let members = crate::city_situation_manager::automata_in_creation_order(&set);
        let mut chased = false;
        if all {
            for m in &members {
                m.get_position(&mut l80);
                let d = length_of_line_squared(&l80, &l96);
                if r2 > d {
                    this.chase_automaton(Some(m), Some(t));
                    chased = true;
                }
            }
        } else {
            let mut best_d = r2;
            let mut best: Option<Rc<dyn AutomatonInterface>> = None;
            for m in &members {
                m.get_position(&mut l80);
                let d = length_of_line_squared(&l80, &l96);
                if best_d > d {
                    best = Some(m.clone());
                }
                best_d = if d < best_d { d } else { best_d };
            }
            if let Some(b) = best {
                chased = this.chase_automaton(Some(&b), Some(t));
            }
        }
        this.release_automaton_set(&mut set);
        chased
    }

    /// 1.0 unless the tuning enables it. Otherwise, the layer's clock curve is evaluated at `hour + minute / 60` of the city's 24-hour clock. Layers 6, 9 and 10 use layer 4's curve.
    pub fn get_clock_multiplier(&self, layer: AutomataManager_PopulateLayer) -> f32 {
        if with_tuning_params(|tp| tp.clock_enabled) == 0 {
            return 1.0;
        }
        let Some(clock) = ctx().city().get24_hour_clock() else { return 1.0 };
        let hour = clock.get_hour();
        let minute = clock.get_minute();
        let mut l = layer.0;
        if l <= 10 && (0x640u32 >> l) & 1 != 0 {
            l = 4;
        }
        with_tuning_params(|tp| match tp.clock_curves.get(&l) {
            None => 1.0,
            Some(c) => c.get_output_value((u64::from(minute).to_f32_lossy()) / 60.0 + (u64::from(hour).to_f32_lossy())),
        })
    }

    /// Releases every tracked set through `ReleaseAutomatonSet` and clears the table. Removes every automaton from the occupant manager and renderer, stops following it, shuts it down and releases it. Returns true.
    pub fn destroy_automata(&self, this: &dyn AutomataManagerInterface) -> bool {
        let mut map = std::mem::take(&mut *self.tracked_groups.borrow_mut());
        let keys: Vec<u32> = map.keys().copied().collect();
        for k in keys {
            if let Some(s) = map.get_mut(&k) {
                this.release_automaton_set(s);
            }
        }
        map.clear();
        let list: Vec<_> = self.automata.borrow().clone();
        for a in &list {
            this.remove_automaton_internal(Some(a));
            if cam_follow().is_some_and(|c| Rc::ptr_eq(&c, a)) {
                this.set_camera_follow(None);
            }
            a.shutdown();
        }
        drop(list);
        self.automata.borrow_mut().clear();
        self.put_automata_count(0);
        true
    }

    /// Adds a reference, initializes the automaton, appends it to the back of the list, adds it to the tracked group sets, calls `AddAutomatonInternal`, then sets its visibility through the view's filter.
    pub fn add_automaton(&self, this: &dyn AutomataManagerInterface, a: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        let Some(a) = a else { return true };
        a.init();
        self.automata.borrow_mut().push(a.clone());
        self.put_automata_count(self.rd(|s| s.automata_count).wrapping_add(1));
        if !self.tracked_groups.borrow().is_empty() {
            track_automaton_in_groups(&self.tracked_groups, a);
        }
        this.add_automaton_internal(Some(a));
        let filter = view3d_occupant_filter();
        a.set_visible(filtered_visibility(filter.as_ref(), &**a, self.rd(|s| s.active)));
        true
    }

    /// A null automaton returns true.
    /// When not immediate, it sends callback message 2 with 0, is marked for removal, has its opacity set to 0, and has its reg effects stopped with transition 1 and their model cleared. It stays in the list.
    /// When immediate, it sends event 3 and is marked, and the debug view is told (`AutomatonRemoved`). It is removed from every tracked group's set, erased and released. Its first node is removed from the list. If the camera follows it, the follow is cleared. Then `RemoveAutomatonInternal` runs, it is shut down, and released. Returns true.
    /// The final release drops the list's reference. If the automaton is not in the list, there is no list reference to drop at that point.
    pub fn remove_automaton(
        &self,
        this: &dyn AutomataManagerInterface,
        a: Option<&Rc<dyn AutomatonInterface>>,
        immediate: bool,
    ) -> bool {
        let Some(a) = a else { return true };
        let class = automaton_class(a);
        if !immediate {
            class.send_callback_msg(2, 0);
            Automaton::set_marked_for_remove(&*class, true);
            a.set_opacity(0.0, with_tuning_params(|tp| tp.floats_120[5]));
            let mut e = class.automaton().reg_effects.borrow_mut();
            e.stop_all_effects(VisualEffectTransitionType(1));
            e.set_model(None);
            return true;
        }
        class.send_callback_msg(3, 0);
        Automaton::set_marked_for_remove(&*class, true);
        let view = DEBUG_VIEW.with(|c| c.borrow().clone());
        if let Some(v) = view {
            v.automaton_removed(a);
        }
        let keys: Vec<u32> = self.tracked_groups.borrow().keys().copied().collect();
        for g in keys {
            let occ = a.as_occupant().expect("cISC4Automaton::AsOccupant");
            if !occ.is_occupant_group(g) {
                continue;
            }
            let key = ByAddress(a.clone());
            let mut m = self.tracked_groups.borrow_mut();
            if let Some(set) = m.get_mut(&g)
                && set.contains(&key)
            {
                set.remove(&key);
            }
        }
        let held = {
            let mut l = self.automata.borrow_mut();
            match l.iter().position(|x| Rc::ptr_eq(x, a)) {
                Some(i) => {
                    let r = l.remove(i);
                    self.put_automata_count(self.rd(|s| s.automata_count).wrapping_sub(1));
                    Some(r)
                }
                None => None,
            }
        };
        if cam_follow().is_some_and(|c| Rc::ptr_eq(&c, a)) {
            this.set_camera_follow(None);
        }
        this.remove_automaton_internal(Some(a));
        a.shutdown();
        drop(held);
        true
    }

    /// An initialized occupant that is not yet placed goes into the occupant manager and, if it is not already there, into the renderer. Returns true when it is placed.
    pub fn add_automaton_internal(&self, a: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        let Some(a) = a else { return false };
        let flags = a.as_occupant().expect("cISC4Automaton::AsOccupant").get_flags().trunc::<u8>();
        if flags & 4 == 0 || a.check_automata_flag(0x0100_0000) {
            return false;
        }
        let class = automaton_class(a);
        if !class.place_in_occupant_manager(true) {
            return false;
        }
        if !a.check_automata_flag(0x0200_0000) {
            class.place_in_renderer(true);
        }
        true
    }

    /// Removes the automaton from the renderer and from the occupant manager. Returns true.
    pub fn remove_automaton_internal(&self, a: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        let Some(a) = a else { return true };
        let class = automaton_class(a);
        if a.check_automata_flag(0x0200_0000) {
            class.place_in_renderer(false);
        }
        if a.check_automata_flag(0x0100_0000) {
            class.place_in_occupant_manager(false);
        }
        true
    }

    /// Clamps the count to 0..=5000 and sets the cap to `(int)(n * 1.25)`. Over the new count, automata without flag 0x200000 and below priority 255 are removed internally. The removal does not shorten the list, so the walk covers all of it.
    /// On the vehicle manager ([`Self::no_fade_cap`]) the walk stops at the live-play cap of `n` ([`crate::no_fade::vehicle_cap`], `n` itself outside live play). The stored count and cap are still the values above.
    pub fn set_max_count(&self, this: &dyn AutomataManagerInterface, n: i32) {
        let n = n.max(0).min(5000);
        if n == self.rd(|s| s.max_count) {
            return;
        }
        let cap = if self.rd(|s| s.no_fade_cap) { crate::no_fade::vehicle_cap(n) } else { n };
        let list: Vec<_> = self.automata.borrow().clone();
        for a in list {
            if (cap.cast_unsigned()) >= (self.rd(|s| s.automata_count).cast_unsigned()) {
                break;
            }
            if a.check_automata_flag(0x0020_0000) || a.get_priority() == 255 {
                continue;
            }
            this.remove_automaton_internal(Some(&a));
        }
        self.put_max_count(n);
        self.put_max_count_limit(((f64::from(n) * 1.25).trunc_sat::<i32>()).cast_unsigned());
    }

    /// Among the automata `a` should collide with, returns the one whose gap `distance - (its radius + a's radius + extra)` is smallest and at most 0.
    /// The radius of `a` is read through the automaton trait.
    pub fn get_colliding_automaton(
        &self,
        a: &Rc<dyn AutomatonInterface>,
        extra: f32,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        let own_r = a.get_radius();
        let mut l88 = [SCENE_K_ZERO; 3];
        let mut l64 = [SCENE_K_ZERO; 3];
        a.get_position(&mut l88);
        let list: Vec<_> = self.automata.borrow().clone();
        let class = automaton_class(a);
        let mut best_gap = 0.0f32;
        let mut best = None;
        for o in list {
            if Rc::ptr_eq(&o, a) {
                continue;
            }
            if !class.should_collide(&o) {
                continue;
            }
            let other_r = o.get_radius();
            o.get_position(&mut l64);
            let dy = l64[1] - l88[1];
            let dz = l64[2] - l88[2];
            let dx = l64[0] - l88[0];
            let gap = (dz * dz + (dy * dy + dx * dx)).sqrt() - ((other_r + own_r) + extra);
            if best_gap >= gap {
                best_gap = gap;
                best = Some(o);
            }
        }
        best
    }
}

/// The world-to-cell floor used by the location translation: it computes `v + -0.5 + 1.5 * 2^23`, takes the float's bits minus 0x4b400000, and adds one when that integer equals `v` exactly.
fn cell_floor(v: f32) -> i32 {
    let t = (v + -0.5f32) + 12582912.0f32;
    let bits = t.to_bits().cast_signed();
    let lo = bits.wrapping_sub(0x4b40_0000);
    let hi = bits.wrapping_add(0xb4c0_0001u32.cast_signed());
    let hf = hi.to_f32_lossy();
    if v.is_nan() || hf.is_nan() || v != hf { lo } else { hi }
}

/// Float zero and one constants from the 3D vector math.
const SCENE_K_ZERO: f32 = 0.0;
const SCENE_K_ONE: f32 = 1.0;

framework::message! {
    /// The Object slot of messages that automata send with SetUnknown(occupant) and a message type of their own: `put` writes only the slot (the caller sets the type), typed and in the form the receivers in other crates read.
    pub OccupantPayload = 0 { occupant @ unknown: dyn OccupantInterface }
}

/// Sets the occupant on a message, through [`OccupantPayload`].
pub fn put_occupant(m: &dyn framework::message2::Message2, occupant: Option<Rc<dyn OccupantInterface>>) {
    <OccupantPayload as MessageId>::put(&OccupantPayload { occupant }, m);
}

/// `SL::spMS2` as the message server.
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

// The base automaton struct and its class trait. Derived automata embed `Automaton` and implement `AutomatonInterface` (interface slots 0..69) and `AutomatonClass` (class slots 70..135). Base bodies take `this: &dyn AutomatonClass` where a virtual call on this is needed.

/// Id under which an automaton's the interface lookup hands out `Rc<dyn AutomatonClass>`. The class slots are reached directly through the interface at offset 0; a Rust trait object cannot be cast into another trait, hence the query.
pub const IID_AUTOMATON_CLASS: u32 = 0x00a7_4440;
framework::interface_id!(dyn AutomatonClass = IID_AUTOMATON_CLASS);

/// The index of `a` (by address) in `l`: `hint` and `hint - 1` first, then the first match from the
/// front. The cursor of [`AutomataManager::do_animation_tick`]'s walk.
pub fn find_from_hint<T: ?Sized>(l: &[Rc<T>], a: &Rc<T>, hint: usize) -> Option<usize> {
    let at = |i: usize| l.get(i).is_some_and(|x| Rc::ptr_eq(x, a));
    if at(hint) {
        return Some(hint);
    }
    if let Some(h) = hint.checked_sub(1)
        && at(h)
    {
        return Some(h);
    }
    l.iter().position(|x| Rc::ptr_eq(x, a))
}

/// How many entries a [`ListSnapshot`] keeps inline in live play.
const SNAPSHOT_INLINE: usize = 4;

/// A copy of a short list, taken before walking it so that a call made during the walk may change the list
/// without disturbing the walk; the walk holds no borrow of the list either.
/// Live play keeps up to [`SNAPSHOT_INLINE`] entries inline, which saves a heap allocation on every model walk
/// of every automaton on every frame. A deterministic run always copies into a `Vec`, as the walks did before:
/// there every game-thread allocation comes from a bump arena whose addresses some address-hashed containers
/// read, so the sequence of allocations must not change.
pub(crate) enum ListSnapshot<T> {
    Inline([Option<T>; SNAPSHOT_INLINE]),
    Heap(Vec<T>),
}

impl<T: Clone> ListSnapshot<T> {
    /// Copies `list`, in order.
    pub(crate) fn of(list: &[T]) -> Self {
        if list.len() > SNAPSHOT_INLINE || framework::clock::deterministic() {
            return Self::Heap(list.to_vec());
        }
        let mut inline: [Option<T>; SNAPSHOT_INLINE] = Default::default();
        for (slot, item) in inline.iter_mut().zip(list) {
            *slot = Some(item.clone());
        }
        Self::Inline(inline)
    }
}

impl<T> ListSnapshot<T> {
    /// The copied entries, in list order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &T> {
        let (inline, heap): (&[Option<T>], &[T]) = match self {
            Self::Inline(entries) => (entries, &[]),
            Self::Heap(entries) => (&[], entries),
        };
        inline.iter().flatten().chain(heap)
    }

    /// The first copied entry.
    pub(crate) fn first(&self) -> Option<&T> {
        self.iter().next()
    }
}

/// The registry behind [`automaton_class_of`]: object address to the automaton's class part.
type LiveAutomata = std::collections::HashMap<
    usize,
    std::rc::Weak<dyn AutomatonClass>,
    std::hash::BuildHasherDefault<std::hash::DefaultHasher>,
>;

thread_local! {
    /// The live automata this crate built, keyed by the address of the object. Each leaf
    /// constructor records its automaton here and the leaf's `Drop` removes it, so an entry never
    /// outlives its object. The map is only ever looked up by key, never iterated, so its order
    /// cannot influence the simulation. Its hasher is a fixed one on purpose: a map seeded per
    /// process grows at a different insertion in each run, which moves every later allocation
    /// and breaks the run-to-run identity of deterministic mode.
    static LIVE_AUTOMATA: RefCell<LiveAutomata> = RefCell::new(LiveAutomata::default());
}

/// Records a newly built automaton so [`automaton_class_of`] can find its class part from any
/// handle to the same object. Called once by the constructor of each automaton leaf.
pub(crate) fn publish_automaton<T: AutomatonClass>(a: &Rc<T>) {
    let class: Rc<dyn AutomatonClass> = a.clone();
    let identity = Rc::as_ptr(a).cast::<()>() as usize;
    LIVE_AUTOMATA.with(|m| {
        m.borrow_mut().insert(identity, Rc::downgrade(&class));
    });
}

/// Forgets an automaton that is being dropped. Called by the `Drop` of each automaton leaf.
pub(crate) fn retire_automaton<T>(a: &T) {
    let identity = std::ptr::from_ref(a).cast::<()>() as usize;
    // The slot is already gone when the thread itself is shutting down; nothing to forget then.
    let _ = LIVE_AUTOMATA.try_with(|m| {
        if let Ok(mut m) = m.try_borrow_mut() {
            m.remove(&identity);
        }
    });
}

/// The class part of the automaton behind `handle`, whichever of its interfaces the handle is
/// (automaton, occupant, plain object). None when the object is not an automaton this crate built.
pub fn automaton_class_of<I: ?Sized>(handle: &Rc<I>) -> Option<Rc<dyn AutomatonClass>> {
    let identity = Rc::as_ptr(handle).cast::<()>() as usize;
    LIVE_AUTOMATA.with(|m| m.borrow().get(&identity).and_then(std::rc::Weak::upgrade))
}

/// The class part of an automaton. Every automaton of the game is one this crate built; anything
/// else is a broken invariant.
pub fn automaton_class(a: &Rc<dyn AutomatonInterface>) -> Rc<dyn AutomatonClass> {
    automaton_class_of(a).expect("the automaton is not one this crate built")
}

/// The two occupant types that the ghost model code skips: `GetType` is queried twice; the first result must be 0x496e5783 and the second 0x897f7ec2.
fn ghost_model_skipped(this: &dyn AutomatonClass) -> bool {
    let Some(occ) = this.as_occupant() else { return false };
    occ.get_type() == 0x496e_5783 && occ.get_type() == 0x897f_7ec2
}

impl Automaton {
    /// Initialises the ghost model. Skipped for the occupant types of [`ghost_model_skipped`]
    /// and when there are no model keys (`model_keys` empty).
    /// Releases the old ghost, then loads the animated model for the first model key (none: false).
    /// Draw attributes: flags |= 0x20, then 0.6, 1.0, 0.6, 0.5.
    /// The transform of the first model (`models`), taken over an identity, goes to the ghost.
    /// It is inserted into the renderer as its model instance. `ghost_processor` becomes a fresh model
    /// processor with the model instance set on it, whose result is returned.
    pub fn init_ghost_model(this: &dyn AutomatonClass) -> bool {
        if ghost_model_skipped(this) {
            return false;
        }
        let me = this.automaton();
        let Some(key) = me.model_keys.borrow().first().copied() else { return false };
        me.ghost_model.borrow_mut().take();
        let Some(ghost) = animated_model_from_key(&key) else { return false };
        *me.ghost_model.borrow_mut() = Some(ghost.clone());
        let mut attrs = ghost.get_draw_attributes();
        attrs[0] |= 0x20;
        attrs[1] = 0.6f32.to_bits();
        attrs[2] = 1.0f32.to_bits();
        attrs[3] = 0.6f32.to_bits();
        attrs[4] = 0.5f32.to_bits();
        ghost.set_draw_attributes(&mut attrs);
        let first = me.models.borrow()[0].clone();
        let mut t = identity_transform();
        first.get_transform(&mut t);
        ghost.set_transform(&t);
        let inst = ghost.as_model_instance();
        ctx().renderer().insert_model(inst.as_ref());
        *me.ghost_processor.borrow_mut() = av_scene3d::model_processor::ModelProcessor::new();
        me.ghost_processor.borrow_mut().set_model(inst.as_ref())
    }

    /// Shuts the ghost model down: with a ghost, it is removed from the renderer when the renderer
    /// reports it inserted, then released.
    pub fn shutdown_ghost_model(this: &dyn AutomatonClass) {
        let me = this.automaton();
        let Some(ghost) = me.ghost_model.borrow().clone() else { return };
        let r = ctx().renderer();
        if r.is_model_inserted(ghost.as_model_instance().as_ref()) {
            r.remove_model(ghost.as_model_instance().as_ref());
        }
        me.ghost_model.borrow_mut().take();
    }

    /// Updates the ghost model. Skipped for the occupant types of [`ghost_model_skipped`].
    /// With ghost models enabled and the vehicle manager in driving mode, a ghost appears
    /// (`init_ghost_model`) only when this automaton has models, the vehicle manager answers as an automata
    /// manager and is driving, and the driven automaton has a player-drive state (state id 16) whose cell is
    /// this position's cell (read from `position`). In a different cell an existing ghost stays.
    /// A ghost follows the first model: its transform is moved back along the view direction by 1.5 times
    /// the model's height (`GetBounds` over (1,1,1)-(0,0,0)), the first flags word is incremented and the
    /// second |= 1, then `SetTransform` is called, the renderer's `MoveModel` is used and, with a processor
    /// model, `LightModel` (the lighting manager, false).
    /// Otherwise (disabled, not driving, no models...) the ghost goes via `shutdown_ghost_model`, called directly.
    pub fn update_ghost_model(this: &dyn AutomatonClass) {
        if ghost_model_skipped(this) {
            return;
        }
        let me = this.automaton();
        if !sb_ghost_models_enabled() {
            Self::shutdown_ghost_model(this);
            return;
        }
        let vm = ctx().vehicle_manager();
        let driving = vm.is_driving_mode();
        let has_ghost = me.ghost_model.borrow().is_some();
        if !driving {
            if has_ghost {
                Self::shutdown_ghost_model(this);
            }
            return;
        }
        if !has_ghost {
            if me.models.borrow().is_empty() {
                return;
            }
            // The cell test before InitGhostModel.
            let mut same_cell = None;
            if let Some(view) = player_drive_view()
                && vm.is_driving_mode()
                && let Some(driven) = view.driven_automaton()
                && let Some(st) = driven.find_state(16)
            {
                let (cx, cz) = {
                    let b = st.borrow();
                    let pd = b.as_state::<AutomataStatePlayerDrive>().expect("state 16 = tAutomataStatePlayerDrive");
                    (pd.cell_x, pd.cell_z)
                };
                let pos = me.position.get();
                let (mut x, mut z) = (0i32, 0i32);
                ctx().occupant_manager().position_to_occupant_manager_cell(pos.x, pos.z, &mut x, &mut z);
                if cx == x {
                    same_cell = Some(cz == z);
                }
            }
            match same_cell {
                Some(true) => {
                    this.init_ghost_model();
                    // If the ghost read before the init was null, return.
                    return;
                }
                Some(false) => {}
                None => {
                    if me.ghost_model.borrow().is_none() {
                        return;
                    }
                }
            }
            if me.ghost_model.borrow().is_none() {
                return;
            }
        }
        let Some(first) = me.models.borrow().first().cloned() else { return };
        let mut t = identity_transform();
        t.generation = 0;
        t.flags = 0;
        first.get_transform(&mut t);
        let mut bb = BoundingBox { min: Vector3 { x: 1.0, y: 1.0, z: 1.0 }, max: Vector3 { x: 0.0, y: 0.0, z: 0.0 } };
        first.as_model_instance().expect("AsModelInstance").get_bounds(&mut bb);
        let h = (bb.max.y - bb.min.y) * 1.5f32;
        let dir = ctx().view_utilities().view_dir();
        t.trans_scale[0] -= dir[0] * h;
        t.trans_scale[1] -= dir[1] * h;
        t.trans_scale[2] -= h * dir[2];
        t.flags |= 1;
        t.generation = t.generation.wrapping_add(1);
        let ghost = me.ghost_model.borrow().clone().expect("+0x128");
        ghost.set_transform(&t);
        ctx().renderer().move_model(ghost.as_model_instance().as_ref());
        if me.ghost_processor.borrow().model.is_some() {
            let lm = ctx().lighting_manager();
            me.ghost_processor.borrow_mut().light_model(&*lm, false);
        }
    }

    /// Updates the attraction. Does nothing when automata flag 0x4000 is set.
    /// The attractor is found by asking the city's controller manager for the composite attraction effect of the
    /// occupant, stored into the attractor fields. A new attractor first pops every top state of the old one
    /// (`controller`, re-read after the pops), then takes `controller`.
    /// With an attractor, its behavior template is read at `position`.
    /// When the template's chance value is at least a uniform random double (a NaN skips), the top states of the
    /// same occupant and of another id (not the template's id) are popped.
    /// If no state is left, or a top whose template is not this one, the template is pushed as a behavior onto `controller`.
    /// Shared by the default and by emergency vehicles, which call it directly.
    pub fn update_attraction(this: &dyn AutomatonClass) {
        if this.check_automata_flag(0x4000) {
            return;
        }
        let me = this.automaton();
        let mgr = ctx()
            .city()
            .get_automata_controller_manager()
            .expect("GetAutomataControllerManager (the original does not test)");
        let occ = this.as_occupant();
        let (mut e0, mut d8, mut dc) =
            (me.rd(|s| s.attraction_vector), me.rd(|s| s.attraction_min_speed), me.rd(|s| s.attraction_max_speed));
        let attr = mgr.get_composite_attraction_effect(occ.as_ref(), &mut e0, &mut d8, &mut dc);
        me.put_attraction_vector(e0);
        me.put_attraction_min_speed(d8);
        me.put_attraction_max_speed(dc);
        let same = |a: &Option<Rc<dyn AutomataControllerInterface>>,
                    b: &Option<Rc<dyn AutomataControllerInterface>>| match (a, b) {
            (Some(x), Some(y)) => std::ptr::addr_eq(Rc::as_ptr(x), Rc::as_ptr(y)),
            (None, None) => true,
            _ => false,
        };
        if !same(&attr, &me.controller.borrow()) {
            if me.controller.borrow().is_some() {
                while let Some(s) = this.get_state() {
                    let top_ctl = s.borrow().base().controller.clone();
                    if !same(&top_ctl, &me.controller.borrow()) {
                        break;
                    }
                    this.pop_state();
                }
            }
            let old = me.controller.borrow().clone();
            if !same(&old, &attr) {
                *me.controller.borrow_mut() = attr.clone();
                drop(old);
            }
        }
        let Some(ctl) = me.controller.borrow().clone() else { return };
        let Some(bt) = ctl.get_behavior_template(me.rd(|s| s.attraction_min_speed), &me.position.get()) else { return };
        let r = with_s_random(av_iface::RandomSuper::random_double_uniform);
        if !(f64::from(bt.float_8) >= r) {
            return;
        }
        let bt_ptr = Rc::as_ptr(&bt) as u64;
        let occ_of = |c: &Rc<dyn AutomataControllerInterface>| c.get_occupant().map(|o| Rc::as_ptr(&o).cast::<()>());
        let push = loop {
            let Some(s) = this.get_state() else { break true };
            let (top_ctl, id, tmpl) = {
                let b = s.borrow();
                (b.base().controller.clone(), b.base().qword_8.trunc::<u32>(), b.base().cleared_30)
            };
            let pop = match &top_ctl {
                None => false,
                Some(tc) => {
                    let cur = me.controller.borrow().clone().expect("+0xd0 (the original does not test)");
                    occ_of(tc) == occ_of(&cur) && id != bt.qword_0.trunc::<u32>()
                }
            };
            if !pop {
                break tmpl != bt_ptr;
            }
            this.pop_state();
        };
        if push {
            let cur = me.controller.borrow().clone();
            this.push_behavior(Some(&*bt), cur.as_ref());
        }
    }
}

/// The virtual slots past the `AutomatonInterface` interface. The default bodies are the base's (todo! where that part has not been ported yet).
pub trait AutomatonClass: AutomatonInterface + crate::automata_leaves::AutomatonKinds {
    /// The embedded base.
    fn automaton(&self) -> &Automaton;
    /// This automaton as the `Rc` handed to its controller as `this` (in `HandleExitState`) and returned for IIDs 1 and 0xa9b40f05 by the interface lookup: the derived class answers from its `me`, since the object's `this` is the derived one, so there is no base-class answer.
    fn me_automaton(&self) -> Option<Rc<dyn AutomatonInterface>>;
    /// The serializable subobject answers the serializable interface lookup with the derived class's `me` as that face.
    fn me_serializable(&self) -> Option<Rc<dyn av_iface::Serializable>>;
    /// The message-target subobject answers the message-target interface lookup with the derived class's `me` as that face.
    fn me_message_target(&self) -> Option<framework::message2::TargetRef>;
    /// Sends a callback message carrying an event and a value.
    /// (`traffic_automata.rs` declares the same method as
    /// `TrafficAutomatonClass::send_callback_message`.)
    fn send_callback_msg(&self, event: u32, event_data: u32) {
        Automaton::send_callback_message(self.as_class(), event, event_data);
    }
    /// Updates effects.
    fn update_effects(&self) -> bool {
        self.automaton().update_effects()
    }
    /// Places the automaton in the occupant manager.
    fn place_in_occupant_manager(&self, b: bool) -> bool {
        self.automaton().place_in_occupant_manager(self.as_class(), b)
    }
    /// Places the automaton in the renderer.
    fn place_in_renderer(&self, b: bool) -> bool {
        self.automaton().place_in_renderer(self.as_class(), b)
    }
    /// Animation tick, given a tick count and elapsed time.
    fn do_animation_tick(&self, ticks: u32, dt: f32) -> bool {
        self.automaton().do_animation_tick(self.as_class(), ticks, dt)
    }
    /// Sets zoom and rotation.
    fn set_zoom_and_rotation(&self, zoom: i32, rotation: i32) {
        self.automaton().set_zoom_and_rotation(zoom, rotation);
    }
    /// Reports whether the automaton is marked for removal.
    /// Reports whether this automaton should collide with another.
    fn should_collide(&self, other: &Rc<dyn AutomatonInterface>) -> bool {
        Automaton::should_collide(self.as_class(), Some(other))
    }
    /// Handles removal of a controller.
    fn handle_remove_controller(&self, c: Option<&Rc<dyn AutomataControllerInterface>>) -> bool {
        Automaton::handle_remove_controller(self.as_class(), c)
    }
    fn get_marked_for_remove(&self) -> bool {
        Automaton::get_marked_for_remove(self.as_class())
    }
    /// Creates the state for an id. The state is zeroed with the id set, and its class depends on the id:
    /// 8 `RiotLeader` (two fields set to -1), 52 Chase, 11 `RandomWalk`, 14 Plummet, 15 `PlopJump`,
    /// 16 `PlayerDrive`, 17 Bumped, 19 `AttachAnim`, 20 Collide, 21 `PullOver` (one field set to 1.0 from the
    /// 8-byte store 0x3f80000000000000, and another set to 1.0); any other id gets the plain automata state.
    fn create_automata_state(&self, id: u32) -> Rc<RefCell<tAutomataState>> {
        create_automata_state(id)
    }
    /// Unloads models.
    fn unload_models(&self) {
        self.automaton().unload_models(self.as_class());
    }
    /// Post-initialisation.
    fn post_init(&self) -> bool {
        self.automaton().post_init(self.as_class())
    }
    /// Clears the state stack.
    fn clear_state_stack(&self) {
        self.automaton().clear_state_stack(self.as_class());
    }
    /// Handles exiting a state. The base body is below.
    fn handle_exit_state(&self, s: Option<&Rc<RefCell<tAutomataState>>>) {
        self.automaton().handle_exit_state(self.as_class(), s);
    }
    /// Translates player-drive commands. The whole state is passed, since overrides read its fields
    /// directly; the base works on the command block (`commands()` refreshes its press times).
    fn translate_player_drive_commands(&self, s: &mut AutomataStatePlayerDrive, dt: f32) -> bool {
        Automaton::translate_player_drive_commands(crate::helicopter::HeliPlayerDrive::commands(s), dt)
    }
    /// Called by `UpdateGhostModel`; the tank automaton overrides it.
    fn init_ghost_model(&self) {
        Automaton::init_ghost_model(self.as_class());
    }
    /// Shuts down the ghost model.
    fn shutdown_ghost_model(&self) {
        Automaton::shutdown_ghost_model(self.as_class());
    }
    /// Updates the ghost model; no override exists in the hierarchy. `DoAnimationTick` of the helicopter and of the other automata calls it.
    fn update_ghost_model(&self) {
        Automaton::update_ghost_model(self.as_class());
    }
    /// Bumped tick; returns the inverse of `check_automata_flag(1)`.
    fn do_bumped_tick(&self, _dt: f32) -> bool {
        !self.check_automata_flag(1)
    }
    framework::delegate! { to self.automaton();
        /// Sets the transform.
        fn set_transform(&self, t: &Transform) -> bool;
        /// Looks up an animation offset by name.
        fn get_anim_offset_by_name(&self, name: &EngineString) -> u32;
    }
    /// Handles reaching the route destination.
    fn handle_reached_route_destination(&self) {
        Automaton::handle_reached_route_destination(self.as_class());
    }
    /// Sets speed from a behavior template.
    fn set_speed_from_behavior_template(&self, t: &tBehaviorTemplate) {
        self.automaton().set_speed_from_behavior_template(self.as_class(), t);
    }
    /// The object as the class trait (for the base bodies that make virtual calls on this).
    fn as_class(&self) -> &dyn AutomatonClass;
    /// Virtual Sets the automata group. The trailer vehicle overrides it (`trailer_vehicle.rs` has the body).
    fn set_automata_group_virtual(&self, g: Option<&Rc<av_iface::OccupantGroupTemplate>>) {
        self.automaton().set_automata_group(self.as_class(), g);
    }
    /// Returns the group template (the interface hands out only an id).
    fn get_automata_group_template(&self) -> Option<Rc<OccupantGroupTemplate>> {
        self.automaton().get_automata_group()
    }
    /// Initialises lighting.
    fn init_lighting(&self) {
        self.automaton().init_lighting(self.as_class());
    }
    /// Handles entering a state.
    fn handle_enter_state(&self, s: &Rc<RefCell<tAutomataState>>) {
        Automaton::handle_enter_state(self.as_class(), Some(s));
    }
    framework::delegate! { to self.automaton();
        /// Returns the first model instance.
        fn get_model_instance(&self) -> Option<Rc<dyn ModelInstanceAnimatedInterface>>;
        /// Updates the opacity.
        fn update_opacity(&self, dt: f32);
    }
    /// Reports whether the automaton is self-controlling.
    fn get_self_controlling(&self) -> bool {
        Automaton::get_self_controlling(self.as_class())
    }
    /// Reports whether the destination has been reached, which is automata flag `4`.
    fn get_reached_destination(&self) -> bool {
        self.check_automata_flag(4)
    }
    /// Sets or clears the self-controlling state, stored as automata flag `2`.
    fn set_self_controlling(&self, b: bool) {
        self.set_automata_flag(2, b);
    }
    /// Completes a move, recording whether the automaton moved and whether it turned.
    fn finish_move(&self, moved: bool, turned: bool) {
        self.automaton().finish_move(self.as_class(), moved, turned);
    }
    /// Advances the animation by `dt`.
    fn update_animation(&self, dt: f32) -> bool {
        self.automaton().update_animation(self.as_class(), dt)
    }
    /// Updates attraction.
    fn update_attraction(&self) {
        Automaton::update_attraction(self.as_class());
    }
    /// Updates lighting.
    fn update_lighting(&self) {
        self.automaton().update_lighting(self.as_class());
    }
    /// Runs the state tick for `dt`.
    fn do_state_tick(&self, dt: f32) -> bool {
        self.automaton().do_state_tick(self.as_class(), dt)
    }
    /// Runs the idle tick for `dt`.
    fn do_idle_tick(&self, dt: f32) -> bool {
        self.automaton().do_idle_tick(self.as_class(), dt)
    }
    /// Runs the random-walk tick for `dt`.
    fn do_random_walk_tick(&self, dt: f32) -> bool {
        Automaton::do_random_walk_tick(self.as_class(), dt)
    }
    /// Runs the plop-jump tick for `dt`.
    fn do_plop_jump_tick(&self, dt: f32) -> bool {
        self.automaton().do_plop_jump_tick(self.as_class(), dt)
    }
    /// Runs the player-drive tick for `dt`.
    fn do_player_drive_tick(&self, dt: f32) -> bool {
        self.automaton().do_player_drive_tick(self.as_class(), dt)
    }
    /// Runs the magnet tick for `dt`.
    fn do_magnet_tick(&self, dt: f32) -> bool {
        self.automaton().do_magnet_tick(self.as_class(), dt)
    }
    /// Runs the scripted tick for `dt`.
    fn do_scripted_tick(&self, dt: f32) -> bool {
        Automaton::do_scripted_tick(self.as_class(), dt)
    }
    /// Runs the attach-animation tick for `dt`.
    fn do_attach_anim_tick(&self, dt: f32) -> bool {
        self.automaton().do_attach_anim_tick(self.as_class(), dt)
    }
    /// Runs the collide tick for `dt`.
    fn do_collide_tick(&self, dt: f32) -> bool {
        self.automaton().do_collide_tick(self.as_class(), dt)
    }
    /// Loads the models. `init` calls this through the vtable.
    fn load_models(&self) -> bool {
        self.automaton().load_models(self.as_class())
    }
    /// Loads the auxiliary model selected by `spec`. Spec 3 uses property 0xec214180, spec 2 uses 0xc9e69af6, and any other spec uses 0x09c80417. Each property is looked up as a resource key on the occupant's property holder.
    /// If the key is missing, returns false. Otherwise the model instance is added and stored in `out` (even when null) as a cloned `Rc`, and the return value is whether it is not null.
    fn load_auxiliary_model(&self, spec: u32, out: &RefCell<Option<Rc<dyn ModelInstanceAnimatedInterface>>>) -> bool {
        let id = if spec == 3 {
            0xec21_4180
        } else if spec == 2 {
            0xc9e6_9af6
        } else {
            0x09c8_0417
        };
        let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        let h = self
            .automaton()
            .occ
            .as_property_holder()
            .expect("cISC4Occupant::AsPropertyHolder (the original does not test)");
        if !crate::vehicle::prop_value_key(&*h, id, &mut key) {
            return false;
        }
        let m = self.automaton().add_model_instance(self.as_class(), &key);
        let ok = m.is_some();
        *out.borrow_mut() = m;
        ok
    }
    /// Enables or disables the active sound.
    fn enable_active_sound(&self, on: bool) {
        self.automaton().enable_active_sound(on);
    }
    /// Updates the active sound for `dt`.
    fn update_active_sound(&self, dt: f32) {
        self.automaton().update_active_sound(self.as_class(), dt);
    }
    /// Returns the debug text describing the flags.
    fn get_debug_flags_text(&self) -> EngineString {
        self.automaton().get_debug_flags_text(self.as_class())
    }
    /// Returns the extra debug text.
    fn get_debug_extra_text(&self) -> EngineString {
        Automaton::get_debug_extra_text(self.as_class())
    }
    /// Returns the speed modifier.
    fn get_speed_modifier(&self) -> f32 {
        Automaton::get_speed_modifier(self.as_class())
    }
}

/// `mulss`: an invalid product (0 * inf) gives x86's default NaN, 0xffc00000 ("real
/// indefinite"); `AArch64` would give 0x7fc00000. NaN operands propagate the same way on both.
fn mulss(a: f32, b: f32) -> f32 {
    let r = a * b;
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc00000) } else { r }
}

/// `addss`: as `mulss`, for inf + -inf.
fn addss(a: f32, b: f32) -> f32 {
    let r = a + b;
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc00000) } else { r }
}

/// The command block of `AutomataStatePlayerDrive` that `translate_player_drive_commands` works on:
/// thirteen commands, each with its member in parallel arrays (names are the state's field names;
/// a run of fields in the middle is not touched here).
#[derive(Clone, Debug, Default)]
pub struct PlayerDriveCommands {
    /// The time the command was pressed (-1 = never; Read sets -1).
    pub press_times: [f32; 13],
    /// The previous call's `press_times`.
    pub previous_press_times: [f32; 13],
    /// `0 < previous_press_times - press_times < 250` (bytes).
    pub short_press: [u8; 13],
    /// The repeat limit (-1 = none).
    pub repeat_limit: [i32; 13],
    /// The repeat count.
    pub repeat_count: [i32; 13],
    /// The repeat delay.
    pub repeat_delay: [f32; 13],
    /// The repeat timer.
    pub repeat_timer: [f32; 13],
    /// Active (bytes).
    pub active: [u8; 13],
    /// Speed, stored as a float. Player-drive command translation reads and writes it along with the steering angle, and `do_player_drive_tick` syncs a copy of it around each tick.
    pub speed: f32,
    pub steering_angle: f32,
}

/// The fields after the `Occupant` base.
pub struct Automaton {
    pub(crate) st: RefCell<AutomatonState>,
    /// The `Occupant` base, including its flags byte.
    pub occ: ::av_lib::occupant::Occupant,
    /// Where the automaton is in the world.
    pub position: Cell<Vector3>,
    pub destination: Cell<Vector3>,
    /// The facing direction.
    pub orientation: Cell<Vector3>,
    /// The controller (`AutomataControllerInterface`, IID 0x6a1871f8 in Read).
    pub controller: RefCell<Option<Rc<dyn AutomataControllerInterface>>>,
    /// The leading automaton, if any.
    pub leader: RefCell<Option<Rc<dyn AutomatonInterface>>>,
    /// A list of automata states.
    pub state_stack: RefCell<Vec<Rc<RefCell<tAutomataState>>>>,
    /// A list of persist resource keys.
    pub model_keys: RefCell<Vec<PersistResourceKey>>,
    /// A list of animated model instances.
    pub models: RefCell<Vec<Rc<dyn ModelInstanceAnimatedInterface>>>,
    /// The ghost model instance, if one has been set up.
    pub ghost_model: RefCell<Option<Rc<dyn ModelInstanceAnimatedInterface>>>,
    /// The ghost model's `ModelProcessor` (`init_ghost_model` assigns a fresh one).
    pub ghost_processor: RefCell<av_scene3d::model_processor::ModelProcessor>,
    /// The model processor (its model is compared and cleared when a model instance is replaced).
    pub model_processor: RefCell<av_scene3d::model_processor::ModelProcessor>,
    /// A list of message target references.
    pub callbacks: RefCell<Vec<Option<Rc<dyn av_iface::MessageTarget2Interface>>>>,
    /// The model's registered effects.
    pub reg_effects: RefCell<::av_lib::model_reg_effects::ModelRegEffects>,
    /// A list of unsigned ints: the active sounds by zoom (property 0x6c044bb5).
    pub active_sounds: RefCell<Vec<u32>>,
}

/// Plain-data state of [`Automaton`], kept in one `RefCell` so it is `Send + Sync`.
#[derive(Clone, Copy)]
pub(crate) struct AutomatonState {
    /// Set by Read.
    pub read_flag: u8,
    /// The position at the last lighting update. Initialised to -10000.0.
    pub lighting_position: Vector3,
    /// The orientation at the last lighting (set to -10000.0 by the constructor).
    pub lighting_orientation: Vector3,
    pub radius: f32,
    pub default_speed: f32,
    /// Bit flags set on the automaton.
    pub automata_flags: u32,
    /// Dispatch info identifier.
    pub dispatch_info_id: u32,
    pub priority: u8,
    pub attraction_min_speed: f32,
    pub attraction_max_speed: f32,
    pub attraction_vector: Vector3,
    pub first_model_key: PersistResourceKey,
    pub model_instance_id: u32,
    /// The two tween structures (four floats each).
    pub speed_tween: [f32; 4],
    pub opacity_tween: [f32; 4],
    /// Which group of automata this automaton belongs to.
    pub automata_group: u32,
    /// The active sound's handle.
    pub active_sound_handle: i32,
    /// The bounding box (min, max; the first model's world bounds).
    pub bounding_box: [f32; 6],
    /// The actual speed, updated on each animation tick.
    pub actual_speed: f32,
    /// Animation time: the animation update adds to it, and finishing a move resets it past 100.
    pub animation_time: f32,
    /// The SFX instance id used by starting and stopping SFX, generated for each new instance.
    pub sfx_instance_id: u32,
    /// The id of the active sound playing (the handle and this id are cleared together in a single
    /// write).
    pub active_sound_id: u32,
    /// Whether the active sound is enabled.
    pub active_sound_enabled: u8,
    /// The active sound timer, in milliseconds (updated by the active sound update).
    pub active_sound_timer: f32,
}

impl Automaton {
    /// Reads a value out of the state; the borrow ends before this returns.
    #[inline]
    pub(crate) fn rd<R>(&self, f: impl FnOnce(&AutomatonState) -> R) -> R {
        f(&self.st.borrow())
    }
    /// Stores `read_flag` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_read_flag(&self, v: u8) {
        self.st.borrow_mut().read_flag = v;
    }
    /// Stores `lighting_position` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_lighting_position(&self, v: Vector3) {
        self.st.borrow_mut().lighting_position = v;
    }
    /// Stores `lighting_orientation` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_lighting_orientation(&self, v: Vector3) {
        self.st.borrow_mut().lighting_orientation = v;
    }
    /// Stores `radius` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_radius(&self, v: f32) {
        self.st.borrow_mut().radius = v;
    }
    /// Stores `default_speed` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_default_speed(&self, v: f32) {
        self.st.borrow_mut().default_speed = v;
    }
    /// Stores `automata_flags` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_automata_flags(&self, v: u32) {
        self.st.borrow_mut().automata_flags = v;
    }
    /// Stores `dispatch_info_id` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_dispatch_info_id(&self, v: u32) {
        self.st.borrow_mut().dispatch_info_id = v;
    }
    /// Stores `priority` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_priority(&self, v: u8) {
        self.st.borrow_mut().priority = v;
    }
    /// Stores `attraction_min_speed` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_attraction_min_speed(&self, v: f32) {
        self.st.borrow_mut().attraction_min_speed = v;
    }
    /// Stores `attraction_max_speed` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_attraction_max_speed(&self, v: f32) {
        self.st.borrow_mut().attraction_max_speed = v;
    }
    /// Stores `attraction_vector` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_attraction_vector(&self, v: Vector3) {
        self.st.borrow_mut().attraction_vector = v;
    }
    /// Stores `first_model_key` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_first_model_key(&self, v: PersistResourceKey) {
        self.st.borrow_mut().first_model_key = v;
    }
    /// Stores `model_instance_id` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_model_instance_id(&self, v: u32) {
        self.st.borrow_mut().model_instance_id = v;
    }
    /// Stores `speed_tween` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_speed_tween(&self, v: [f32; 4]) {
        self.st.borrow_mut().speed_tween = v;
    }
    /// Stores `opacity_tween` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_opacity_tween(&self, v: [f32; 4]) {
        self.st.borrow_mut().opacity_tween = v;
    }
    /// Stores `automata_group` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_automata_group(&self, v: u32) {
        self.st.borrow_mut().automata_group = v;
    }
    /// Stores `active_sound_handle` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_active_sound_handle(&self, v: i32) {
        self.st.borrow_mut().active_sound_handle = v;
    }
    /// Stores `bounding_box` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_bounding_box(&self, v: [f32; 6]) {
        self.st.borrow_mut().bounding_box = v;
    }
    /// Stores `actual_speed` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_actual_speed(&self, v: f32) {
        self.st.borrow_mut().actual_speed = v;
    }
    /// Stores `animation_time` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_animation_time(&self, v: f32) {
        self.st.borrow_mut().animation_time = v;
    }
    /// Stores `sfx_instance_id` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_sfx_instance_id(&self, v: u32) {
        self.st.borrow_mut().sfx_instance_id = v;
    }
    /// Stores `active_sound_id` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_active_sound_id(&self, v: u32) {
        self.st.borrow_mut().active_sound_id = v;
    }
    /// Stores `active_sound_enabled` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_active_sound_enabled(&self, v: u8) {
        self.st.borrow_mut().active_sound_enabled = v;
    }
    /// Stores `active_sound_timer` (the value is evaluated before the borrow starts).
    #[inline]
    pub(crate) fn put_active_sound_timer(&self, v: f32) {
        self.st.borrow_mut().active_sound_timer = v;
    }
}

impl Automaton {
    /// Teardown releases the effects map, callback list, model processors, vectors, leader and occupant base, in that order.
    /// In the port, fields drop in declaration order, so `Drop` is implicit. `AddRef` and `Release` correspond to the `Rc` reference count.
    pub fn drop_note() {}

    /// Does nothing without models. Otherwise gives each reg effect the first model, initialises it, updates it from the position, orientation and a zero step, then starts all effects.
    pub fn init_effects_list(&self, this: &dyn AutomatonClass) {
        let first = {
            let m = self.models.borrow();
            if m.is_empty() {
                return;
            }
            m[0].clone()
        };
        // The whole object (offset-to-top of its vtable) as the ModelInstanceInterface.
        let first: Rc<dyn ModelInstanceInterface> = first;
        let mut fx = self.reg_effects.borrow_mut();
        fx.set_model(Some(&first));
        fx.init();
        fx.update_with(&self.position.get(), &self.orientation.get(), 0.0);
        drop(fx);
        self.start_all_effects(this);
    }

    /// Starts or stops every reg effect that has an effect, in map order. An effect is off if its flag 8 is set.
    /// If the group template has key effects, the flag of the matching key in the player drive state decides instead. With no such state it is off, and the last matching key wins.
    /// Off effects get `Stop(0)`. On effects that are not yet started get `Start(1)`.
    pub fn start_all_effects(&self, this: &dyn AutomatonClass) {
        let s16 = this.find_state(16);
        let keys: Option<Vec<(u8, String)>> = this.get_automata_group_template().and_then(|g| {
            let m = g.key_effects.borrow();
            if m.is_empty() { None } else { Some(m.iter().map(|(k, v)| (*k, v.s0.clone())).collect()) }
        });
        let effects: Vec<(Rc<dyn VisualEffectInterface>, String)> = self
            .reg_effects
            .borrow()
            .effects
            .values()
            .filter_map(|e| e.effect.clone().map(|f| (f, e.name.clone())))
            .collect();
        for (eff, name) in effects {
            let mut on = !eff.check_effect_flag(8);
            if let Some(keys) = &keys {
                for (k, n) in keys {
                    if *n == name {
                        on = match &s16 {
                            Some(s) => player_drive_key_flag(s, *k) & 1 != 0,
                            None => false,
                        };
                    }
                }
            }
            if !on {
                eff.stop(VisualEffectTransitionType(0));
            } else if !eff.is_started() {
                eff.start(VisualEffectTransitionType(1));
            }
        }
    }

    /// Shuts the automaton down.
    pub fn shutdown(&self, this: &dyn AutomatonClass) -> bool {
        this.unregister_in_game_data_registry();
        {
            let mut fx = self.reg_effects.borrow_mut();
            fx.stop_all_effects(VisualEffectTransitionType(1));
            fx.set_model(None);
        }
        let occ = this.as_occupant().expect("cSC4Automaton +0x8");
        if !occ.is_initialized() {
            return true;
        }
        let state = this.get_state();
        this.handle_exit_state(state.as_ref());
        this.clear_state_stack();
        let leader = self.leader.borrow_mut().take();
        drop(leader);
        if self.occ.get_flags() & 1 != 0 {
            this.place_in_occupant_manager(false);
        }
        if self.occ.get_flags() & 2 != 0 {
            this.place_in_renderer(false);
        }
        this.shutdown_ghost_model();
        this.unload_models();
        for c in self.callbacks.borrow_mut().iter_mut() {
            c.take();
        }
        self.callbacks.borrow_mut().clear();
        let c = self.controller.borrow_mut().take();
        drop(c);
        self.put_automata_flags(0);
        self.put_radius(0.0);
        if self.rd(|s| s.active_sound_handle) != 0 {
            // Posts event `0x6a451908` to the sound system. The sound system is required to exist, with no fallback if it is missing.
            automaton_snd_sys().expect("RZ::SS()").post_event(
                0x6a45_1908,
                self.rd(|s| s.active_sound_handle).cast_unsigned(),
                0,
                0,
                0,
            );
        }
        self.put_active_sound_handle(0);
        self.occ.shutdown(&*occ)
    }

    /// Sets the occupant's visibility with `visible`, passing `false` as the second argument. If the automaton is initialised, it is placed in the renderer, and its effects are stopped when hidden or started when shown.
    pub fn set_visible(&self, this: &dyn AutomatonClass, visible: bool) {
        let occ = this.as_occupant().expect("cSC4Automaton +0x8");
        occ.set_visibility(visible, false);
        if !occ.is_initialized() {
            return;
        }
        this.place_in_renderer(visible);
        if !visible {
            self.reg_effects.borrow_mut().stop_all_effects(VisualEffectTransitionType(1));
            return;
        }
        self.start_all_effects(this);
    }

    /// If both placement flags are set, moves to `p` with no source via `MoveTo(null, p)`. Otherwise stores `p` normalised to unit length as the orientation and positions every model.
    pub fn set_orientation(&self, this: &dyn AutomatonClass, p: &[f32; 3]) {
        if self.occ.get_flags() & 3 == 3 {
            this.move_to(None, Some(p));
            return;
        }
        self.orientation.set(Self::normalized_orientation(p));
        let models = self.models_snapshot();
        for m in models.iter() {
            self.position_model_instance(&**m);
        }
    }

    /// Scales each component of `p` by `1 / sqrt(x² + y² + z²)` to give unit length. The z component is scaled last.
    pub fn normalized_orientation(p: &[f32; 3]) -> Vector3 {
        let (x, y, z) = (p[0], p[1], p[2]);
        let s = (y * y + x * x) + z * z;
        let inv = 1.0f32 / s.sqrt();
        Vector3 { x: mulss(x, inv), y: mulss(y, inv), z: mulss(inv, z) }
    }

    /// First, each command's short-press flag is set when its held time, release minus press, is strictly between 0 and 250.
    /// Then, for each command, the press time is saved. Without a repeat limit, or while under it, the repeat timer runs while the command is inactive. It adds `dt` until the delay is reached, then the command becomes active and the timer resets.
    /// At the limit the command goes inactive. If it was ever pressed, event 20 is ended and started again. Returns true.
    pub fn translate_player_drive_commands(s: &mut PlayerDriveCommands, dt: f32) -> bool {
        for i in 0..13 {
            let t = s.previous_press_times[i] - s.press_times[i];
            s.short_press[i] = u8::from(t > 0.0 && t < 250.0);
        }
        for i in 0..13 {
            let pressed = s.press_times[i];
            let limit = s.repeat_limit[i];
            s.previous_press_times[i] = pressed;
            if limit == -1 || s.repeat_count[i] < limit {
                if s.active[i] == 0 {
                    let timer = s.repeat_timer[i];
                    if timer >= s.repeat_delay[i] {
                        s.active[i] = 1;
                        s.repeat_timer[i] = 0.0;
                    } else {
                        s.repeat_timer[i] = addss(timer, dt);
                    }
                }
            } else {
                s.active[i] = 0;
                if s.press_times[i] != -1.0 {
                    let a = ::av_lib::sl_accessor::aems().expect("SL::AEMS");
                    a.end_sound(AEMSEvents_AEMSEventType(20));
                    let a = ::av_lib::sl_accessor::aems().expect("SL::AEMS");
                    a.start_sound(AEMSEvents_AEMSEventType(20));
                }
            }
        }
        true
    }
}

/// Occupant type identifier for automatons, stored when the automaton is constructed.
pub const AUTOMATON_OCCUPANT_TYPE: u32 = 0x49d57875;
/// Interface ID the callbacks are queried for when reading, i.e. the version 2 message target interface.
pub const IID_AUTOMATON_CALLBACK: u32 = 0x452294aa;

impl Automaton {
    /// Builds an automaton with its occupant base initialised: the counter at zero, position as an uninitialised vector, orientation (1, 0, 0), the default speed at 1/36, the radius at zero, the tween pairs at (1/36, 1/36, 0, 0) and (1, 1, 0, 0), the occupant type 0x49d57875 and the occupant flag 0x10. The manager is not stored.
    /// With a key whose instance is not 0, the occupant is never initialised, so only the model resource key is registered and pushed onto the key list; no model instance is created.
    /// Not ported (no field and no reader yet): six floats of -10000.0, the model processor and the related fields.
    pub fn new(_mgr: Option<Rc<dyn AutomataManagerInterface>>, key: PersistResourceKey) -> Self {
        let occ = ::av_lib::occupant::Occupant::new();
        occ.set_type(AUTOMATON_OCCUPANT_TYPE);
        occ.set_all_flags(occ.get_flags() | 0x10);
        let k = K_UNINIT_3D_VECTOR;
        let uninit = Vector3 { x: k[0], y: k[1], z: k[2] };
        let a = Automaton {
            occ,
            st: RefCell::new(AutomatonState {
                read_flag: 0,
                radius: 0.0,
                default_speed: f32::from_bits(0x3ce38e39),
                automata_flags: 0,
                dispatch_info_id: 0,
                priority: 0,
                attraction_min_speed: 0.0,
                attraction_max_speed: 0.0,
                attraction_vector: Vector3 { x: 0.0, y: 0.0, z: 0.0 },
                first_model_key: PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 },
                model_instance_id: 0,
                lighting_position: Vector3 { x: -10000.0, y: -10000.0, z: -10000.0 },
                lighting_orientation: Vector3 { x: -10000.0, y: -10000.0, z: -10000.0 },
                speed_tween: [0.027777778, 0.027777778, 0.0, 0.0],
                opacity_tween: [1.0, 1.0, 0.0, 0.0],
                automata_group: 0,
                active_sound_handle: 0,
                bounding_box: [1.0, 1.0, 1.0, 0.0, 0.0, 0.0],
                actual_speed: 0.0,
                animation_time: 0.0,
                sfx_instance_id: 0,
                active_sound_id: 0,
                active_sound_enabled: 0,
                active_sound_timer: 0.0,
            }),
            position: Cell::new(uninit),
            destination: Cell::new(uninit),
            orientation: Cell::new(Vector3 { x: 1.0, y: 0.0, z: 0.0 }),
            controller: RefCell::new(None),
            leader: RefCell::new(None),
            state_stack: RefCell::new(Vec::new()),
            model_keys: RefCell::new(Vec::new()),
            models: RefCell::new(Vec::new()),
            ghost_model: RefCell::new(None),
            ghost_processor: RefCell::new(av_scene3d::model_processor::ModelProcessor::new()),
            model_processor: RefCell::new(av_scene3d::model_processor::ModelProcessor::new()),
            callbacks: RefCell::new(Vec::new()),
            reg_effects: RefCell::new(::av_lib::model_reg_effects::ModelRegEffects::new()),
            active_sounds: RefCell::new(Vec::new()),
        };
        if key.instance_id != 0 {
            // AddModelResourceKey's part before `AsOccupant()->IsInitialized()` (false here).
            if a.rd(|s| s.first_model_key).instance_id == 0 {
                a.put_first_model_key(key);
                a.put_model_instance_id(key.instance_id);
            }
            a.model_keys.borrow_mut().push(key);
        }
        a
    }

    /// Writes the automaton in format version 8: the occupant base first (if it reports false, that result is returned), then position, orientation, the speed and radius values, the flags, the controller unless the no-controller flag is set, the leader, the states (each id, then its own write), the keys, and the callbacks that can be serialized (their count, then each in list order). Then the two tweens, the priority byte and the extra flags field. Returns the occupant's result.
    /// Null callbacks are skipped, since they cannot be serialized.
    pub fn write(&self, this: &dyn AutomatonClass, os: &dyn OStream) -> bool {
        os.set_uint16(8);
        let occ = this.as_occupant_const().expect("cSC4Automaton::AsOccupant");
        if !self.occ.write(&*occ, os) {
            return false;
        }
        write_s3d_vector3(os, &self.position.get());
        write_s3d_vector3(os, &self.destination.get());
        write_s3d_vector3(os, &self.orientation.get());
        os.set_float32(self.rd(|s| s.radius));
        os.set_float32(self.rd(|s| s.default_speed));
        os.set_uint32(self.rd(|s| s.automata_flags));
        os.set_uint32(self.rd(|s| s.dispatch_info_id));
        let ctl = self.controller.borrow().clone();
        match ctl.filter(|c| !c.check_flag(av_iface::AutomataControllerControllerFlag(8))) {
            Some(c) => write_gz_serializable(os, Some(&c)),
            None => write_gz_serializable::<dyn Object>(os, None),
        };
        os.set_float32(self.rd(|s| s.attraction_min_speed));
        os.set_float32(self.rd(|s| s.attraction_max_speed));
        write_s3d_vector3(os, &self.rd(|s| s.attraction_vector));
        let leader = self.leader.borrow().clone();
        write_gz_serializable(os, leader.as_ref());
        let states = self.state_stack.borrow().clone();
        os.set_uint32(states.len().trunc::<u32>());
        for s in &states {
            os.set_uint32(s.borrow().base().qword_8.trunc::<u32>());
            s.borrow().write(os);
        }
        let keys = self.model_keys.borrow().clone();
        os.set_uint32(keys.len().trunc::<u32>());
        for k in &keys {
            ::av_lib::load_save_help::write_resource_key(os, k);
        }
        ::av_lib::load_save_help::write_resource_key(os, &self.rd(|s| s.first_model_key));
        os.set_uint32(self.rd(|s| s.model_instance_id));
        let cbs = self.callbacks.borrow().clone();
        let ser = |cb: &Option<Rc<dyn av_iface::MessageTarget2Interface>>| {
            cb.as_ref().and_then(framework::concrete_slot::role_of::<dyn av_iface::gz::Serializable, _>)
        };
        let n = cbs.iter().filter(|cb| ser(cb).is_some()).count();
        os.set_uint32(n.trunc::<u32>());
        for cb in &cbs {
            if let Some(s) = ser(cb) {
                write_gz_serializable(os, Some(&s));
            }
        }
        tween_write(&self.rd(|s| s.speed_tween), os);
        tween_write(&self.rd(|s| s.opacity_tween), os);
        os.set_uint8(self.rd(|s| s.priority));
        os.set_uint32(self.rd(|s| s.automata_group));
        true
    }

    /// Reads the automaton, returning false if the version is above 8 or the occupant base fails to read. Otherwise it reads the fields in the same order as the writer: the controller and leader replace the current ones; each state is created from its id, read and appended; keys are appended; every callback is appended, null ones included; the tween floats and the priority byte are read; the extra flags field is read only from version 8. Returns true. Existing vector contents are not cleared first.
    pub fn read(&self, this: &dyn AutomatonClass, is: &dyn IStream) -> bool {
        self.put_read_flag(1);
        let mut ver = 0u16;
        is.get_uint16(&mut ver);
        if ver > 8 {
            return false;
        }
        if !self.occ.read(is) {
            return false;
        }
        for f in [&self.position, &self.destination, &self.orientation] {
            let mut v = f.get();
            read_s3d_vector3(is, &mut v);
            f.set(v);
        }
        let mut v = self.rd(|s| s.radius);
        is.get_float32(&mut v);
        self.put_radius(v);
        let mut v = self.rd(|s| s.default_speed);
        is.get_float32(&mut v);
        self.put_default_speed(v);
        let mut v = self.rd(|s| s.automata_flags);
        is.get_uint32(&mut v);
        self.put_automata_flags(v);
        let mut v = self.rd(|s| s.dispatch_info_id);
        is.get_uint32(&mut v);
        self.put_dispatch_info_id(v);
        let ctl: Option<Rc<dyn AutomataControllerInterface>> =
            ::av_lib::load_save::read_serializable(is, false).ok().flatten();
        let same = match (&ctl, &*self.controller.borrow()) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = self.controller.replace(ctl);
            drop(old);
        }
        let mut v = self.rd(|s| s.attraction_min_speed);
        is.get_float32(&mut v);
        self.put_attraction_min_speed(v);
        let mut v = self.rd(|s| s.attraction_max_speed);
        is.get_float32(&mut v);
        self.put_attraction_max_speed(v);
        let mut v = self.rd(|s| s.attraction_vector);
        read_s3d_vector3(is, &mut v);
        self.put_attraction_vector(v);
        let leader: Option<Rc<dyn AutomatonInterface>> =
            ::av_lib::load_save::read_serializable(is, false).ok().flatten();
        let same = match (&leader, &*self.leader.borrow()) {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        if !same {
            let old = self.leader.replace(leader);
            drop(old);
        }
        let mut n = 0u32;
        is.get_uint32(&mut n);
        for _ in 0..n {
            let mut id = 0u32;
            is.get_uint32(&mut id);
            let s = this.create_automata_state(id);
            s.borrow_mut().read(is);
            self.state_stack.borrow_mut().push(s);
        }
        let mut n = 0u32;
        is.get_uint32(&mut n);
        for _ in 0..n {
            let mut k = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
            ::av_lib::load_save_help::read_resource_key(is, &mut k);
            self.model_keys.borrow_mut().push(k);
        }
        let mut k = self.rd(|s| s.first_model_key);
        ::av_lib::load_save_help::read_resource_key(is, &mut k);
        self.put_first_model_key(k);
        let mut v = self.rd(|s| s.model_instance_id);
        is.get_uint32(&mut v);
        self.put_model_instance_id(v);
        let mut n = 0u32;
        is.get_uint32(&mut n);
        for _ in 0..n {
            self.callbacks.borrow_mut().push(read_callback(is));
        }
        let mut v = self.rd(|s| s.speed_tween);
        for x in &mut v {
            is.get_float32(x);
        }
        self.put_speed_tween(v);
        let mut v = self.rd(|s| s.opacity_tween);
        for x in &mut v {
            is.get_float32(x);
        }
        self.put_opacity_tween(v);
        let mut b = self.rd(|s| s.priority);
        is.get_uint8(&mut b);
        self.put_priority(b);
        if ver >= 8 {
            let mut v = self.rd(|s| s.automata_group);
            is.get_uint32(&mut v);
            self.put_automata_group(v);
        }
        true
    }
}

// ---------------------------------------------------------------------------------------------
// R8-O0-17b: flags, tweens, opacity, automata group, HandleExitState and the GDR commands.
// ---------------------------------------------------------------------------------------------

/// `subss`: as `mulss`, for inf - inf.
fn subss(a: f32, b: f32) -> f32 {
    let r = a - b;
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc00000) } else { r }
}

/// `divss`: as `mulss`, for 0/0 and inf/inf.
fn divss(a: f32, b: f32) -> f32 {
    let r = a / b;
    if r.is_nan() && !a.is_nan() && !b.is_nan() { f32::from_bits(0xffc00000) } else { r }
}

/// The value of a tween {start, end, duration, elapsed}: without a duration (> 0) it is the end value. Otherwise `k = elapsed / duration`, capped at 1.0 (a NaN `k` stays NaN) and 0 when `k < 0`, giving `k * (end - start) + start`.
pub fn tween_value(t: [f32; 4]) -> f32 {
    let [start, end, dur, elapsed] = t;
    if !(dur > 0.0) {
        return end;
    }
    let k = divss(elapsed, dur);
    let m = if 1.0f32 < k { 1.0f32 } else { k };
    let m = if k < 0.0 { 0.0 } else { m };
    addss(mulss(m, subss(end, start)), start)
}

thread_local! {
    /// The shared random source, seeded at first use from the local date and time ([`s_random_static_seed`]); tests re-seed it. It is reseeded at every takeover in deterministic mode.
    static RANDOM: RefCell<framework::random::RandomSuper> =
        RefCell::new(framework::random::RandomSuper::new(s_random_static_seed()).game_static());
}

/// Seed of the file's static random generator: the local time counted as a program-start generator's, `XORed` with
/// [`RANDOM_SEED_XOR`].
fn s_random_static_seed() -> u32 {
    ::av_lib::lot_base_texture_occupant::static_random_seed(
        ::av_lib::lot_base_texture_occupant::local_now(),
        RANDOM_SEED_XOR,
    )
}

/// Runs `f` with the shared automaton random source.
pub fn with_s_random<R>(f: impl FnOnce(&mut framework::random::RandomSuper) -> R) -> R {
    RANDOM.with(|r| f(&mut r.borrow_mut()))
}

thread_local! {
    /// Maps the address of an occupant value to the automaton it stands for. A thin pointer cannot carry a trait object in Rust, so the automaton is recorded weakly (the registry does not own it) under that address.
    static GDR_CONTEXTS: RefCell<framework::collections::HashMap<usize, std::rc::Weak<dyn AutomatonInterface>>> = RefCell::new(framework::collections::HashMap::default());
}

/// Records `a` as the automaton behind the GDR context `ctx` (`RegisterInGameDataRegistry`).
fn gdr_context_register(ctx: *mut std::ffi::c_void, a: &Rc<dyn AutomatonInterface>) {
    if ctx.is_null() {
        return;
    }
    let w = Rc::downgrade(a);
    GDR_CONTEXTS.with(|m| m.borrow_mut().insert(ctx as usize, w));
}

/// Forgets the GDR context `ctx` (`UnregisterInGameDataRegistry`).
fn gdr_context_unregister(ctx: *mut std::ffi::c_void) {
    let old = GDR_CONTEXTS.with(|m| m.borrow_mut().remove(&(ctx as usize)));
    drop(old);
}

/// The GDR context of an automaton: its OccupantInterface (`AsOccupant`, slot 6) as the address of the
/// `Rc`'s value, what `RegisterInGameDataRegistry` passes to `AddValue`.
fn gdr_context_of(occ: Option<&Rc<dyn Object>>) -> *mut std::ffi::c_void {
    occ.map_or(std::ptr::null_mut(), |o| Rc::as_ptr(o).cast::<()>() as *mut std::ffi::c_void)
}

/// The automaton a GDR command runs on: `gdr->GetEntryContext(gdr->GetEntryID(data))` (slots 9, 18)
/// QI'd as AutomatonInterface (0xa9b40f05). Null context: none; a context no automaton registered (or
/// whose automaton is gone) is none too (the interface lookup of a non-automaton fails).
fn gdr_automaton(
    entry_data: *mut std::ffi::c_void,
    gdr: &dyn av_iface::GameDataRegistryInterface,
) -> Option<Rc<dyn AutomatonInterface>> {
    let ctx = gdr.get_entry_context(gdr.get_entry_id_value(entry_data));
    if ctx.is_null() {
        return None;
    }
    let w = GDR_CONTEXTS.with(|m| m.borrow().get(&(ctx as usize)).cloned())?;
    w.upgrade()
}

/// Name of the vehicle collision visual effect.
pub const K_VEHICLE_COLLIDE_FX: &str = "vehicle_collide_fx";
/// Name of the train collision visual effect.
pub const K_TRAIN_COLLIDE_FX: &str = "train_engine_collide_fx";
/// Name of the freight car collision visual effect.
pub const K_TRAIN_FREIGHT_CAR_COLLIDE_FX: &str = "train_car_collide_fx";

/// The collision effect of an `AutomataStateCollide` (state 20).
fn collide_state_effect(s: &RefCell<tAutomataState>) -> Option<Rc<dyn VisualEffectInterface>> {
    let st = s.borrow();
    st.as_state::<AutomataStateCollide>().expect("tAutomataStateCollide").collide_effect.clone()
}

/// Stores the collision effect of an `AutomataStateCollide` (the out pointer `CreateVisualEffect`
/// writes).
fn set_collide_state_effect(s: &RefCell<tAutomataState>, e: Option<Rc<dyn VisualEffectInterface>>) {
    let old = {
        let mut st = s.borrow_mut();
        let c = st.as_state_mut::<AutomataStateCollide>().expect("tAutomataStateCollide");
        std::mem::replace(&mut c.collide_effect, e)
    };
    drop(old);
}

/// The key a GDR command reads: `GetHexFromVariant` of in[0], in[1], in[2] (type, group, instance).
fn gdr_key(p: &dyn av_iface::CommandParameterSetInterface) -> av_iface::PersistResourceKey {
    let hex = |i: u32| {
        let v = p.index(i).expect("cIGZCommandParameterSet[i] null: the original crashes");
        crate::automata_scripts::AutomataScriptSystem::get_hex_from_variant(&*v)
    };
    let type_id = hex(0);
    let group_id = hex(1);
    let instance_id = hex(2);
    av_iface::PersistResourceKey { type_id, group_id, instance_id }
}

impl Automaton {
    /// The dispatch state of an automaton, always 3.
    pub fn get_dispatch_state(&self) -> av_iface::DispatchManagerDispatchState {
        av_iface::DispatchManagerDispatchState(3)
    }

    /// Does nothing; the dispatch state cannot be changed.
    pub fn set_dispatch_state(&self, _s: av_iface::DispatchManagerDispatchState) {}

    /// The occupant base sub-object of this automaton, at byte offset 8.
    pub fn as_occupant_base(&self) -> &::av_lib::occupant::Occupant {
        &self.occ
    }

    /// A copy of the model list to walk ([`ListSnapshot`]): the model calls may change the list.
    pub(crate) fn models_snapshot(&self) -> ListSnapshot<Rc<dyn ModelInstanceAnimatedInterface>> {
        ListSnapshot::of(&self.models.borrow())
    }

    /// The actual speed of the automaton.
    pub fn get_actual_speed(&self) -> f32 {
        self.rd(|s| s.actual_speed)
    }

    /// The radius of the automaton.
    pub fn get_radius(&self) -> f32 {
        self.rd(|s| s.radius)
    }

    /// The priority byte of the automaton.
    pub fn get_priority(&self) -> u8 {
        self.rd(|s| s.priority)
    }

    /// The default speed of the automaton.
    pub fn get_default_speed(&self) -> f32 {
        self.rd(|s| s.default_speed)
    }

    /// Sets or clears the given bits in the automaton's flags.
    pub fn set_automata_flag(&self, bits: u32, on: bool) {
        let v = self.rd(|s| s.automata_flags);
        self.put_automata_flags(if on { v | bits } else { !bits & v });
    }

    /// Whether any of the given flag bits are set.
    pub fn check_automata_flag(&self, bits: u32) -> bool {
        self.rd(|s| s.automata_flags) & bits != 0
    }

    /// The current speed, the value of the speed tween.
    pub fn get_current_speed(&self) -> f32 {
        tween_value(self.rd(|s| s.speed_tween))
    }

    /// The opacity, the value of the opacity tween.
    pub fn get_opacity(&self) -> f32 {
        tween_value(self.rd(|s| s.opacity_tween))
    }

    /// Whether the self-controlling flag (2) is set, checked through the trait so that overrides apply.
    pub fn get_self_controlling(this: &dyn AutomatonClass) -> bool {
        this.check_automata_flag(2)
    }

    /// Whether the special route flag (64) is set, checked through the trait so that overrides apply.
    pub fn get_special_route_flag(this: &dyn AutomatonClass) -> bool {
        this.check_automata_flag(64)
    }

    /// Sets or clears the special route flag (64), through the trait so that overrides apply.
    pub fn set_special_route_flag(this: &dyn AutomatonClass, b: bool) {
        this.set_automata_flag(64, b);
    }

    /// The first model instance, or none when there are no models.
    pub fn get_model_instance(&self) -> Option<Rc<dyn ModelInstanceAnimatedInterface>> {
        self.models.borrow().first().cloned()
    }

    /// Recreates the registered effects, then updates the effects.
    pub fn recreate_named_effects(
        &self,
        this: &dyn AutomatonClass,
        name: &framework::string::EngineString,
        t: av_iface::VisualEffectTransitionType,
        b: bool,
    ) -> bool {
        self.reg_effects.borrow_mut().recreate_named_effects(name, t, b);
        this.update_effects()
    }

    pub fn stop_key_effects(&self, this: &dyn AutomatonClass) {
        // Finds state 16 and the automaton group. With no group or no key effects, does nothing. For each key effect, in map order, calls StopNamedEffects on the registered effects with the effect's name, unless the player drive state has that key's byte set.
        let s16 = this.find_state(16);
        let Some(g) = this.get_automata_group_template() else { return };
        let keys: Vec<(u8, String)> = {
            let m = g.key_effects.borrow();
            if m.is_empty() {
                return;
            }
            m.iter().map(|(k, v)| (*k, v.s0.clone())).collect()
        };
        for (k, name) in keys {
            let on = s16.as_ref().is_some_and(|s| player_drive_key_flag(s, k) != 0);
            if !on {
                self.reg_effects
                    .borrow_mut()
                    .stop_named_effects(&EngineString::from_str(&name), VisualEffectTransitionType(1));
            }
        }
    }

    /// Gets the automaton group. With no group or no key effects, does nothing. For each key effect (in map order) with a non-empty reg point, adds a reg effect at that point using the effect's name. A null result only builds a warning string that is never shown, so nothing is done for it.
    pub fn init_key_effects(&self, this: &dyn AutomatonClass) {
        let Some(g) = this.get_automata_group_template() else { return };
        let keys: Vec<(String, String)> = {
            let m = g.key_effects.borrow();
            if m.is_empty() {
                return;
            }
            m.iter().map(|(_, v)| (v.s28.clone(), v.s0.clone())).collect()
        };
        for (point, effect) in keys {
            if !point.is_empty() {
                let r = self
                    .reg_effects
                    .borrow_mut()
                    .add_reg_effect(&EngineString::from_str(&point), &EngineString::from_str(&effect));
                drop(r);
            }
        }
    }

    /// The automaton group: none when the group id is 0 or there is no city. Otherwise the group with that id from the city's automata script system, or none if the system is missing.
    pub fn get_automata_group(&self) -> Option<Rc<OccupantGroupTemplate>> {
        let id = self.rd(|s| s.automata_group);
        if id == 0 {
            return None;
        }
        let city = ctx().try_city()?;
        let ss = city.get_automata_script_system()?;
        ss.get_automata_group_by_id(id)
    }

    /// Interface query by id: the automaton id and id 1 give this automaton, the occupant id gives the occupant base, and the serializable and message-target ids give their bases. Each result is a new reference (the Rc). Any other id gives none.
    pub fn query_face(this: &dyn AutomatonClass, iid: u32) -> Option<DynObj> {
        match iid {
            1 => this.me_automaton().map(|a| framework::answer!(dyn Object, a)),
            IID_CHASE_AUTOMATON => this.me_automaton().map(|o| framework::answer!(dyn AutomatonInterface, o)),
            av_iface::IID_OCCUPANT => this.as_occupant().map(|o| framework::answer!(dyn OccupantInterface, o)),
            av_iface::gz::IID_IGZ_SERIALIZABLE => {
                this.me_serializable().map(|o| framework::answer!(dyn av_iface::Serializable, o))
            }
            // the automaton, whose message-target role is its callback target
            IID_AUTOMATON_CALLBACK => this.me_automaton().map(|o| framework::answer!(dyn AutomatonInterface, o)),
            _ => None,
        }
    }

    /// Sends the callback message for an event to every callback target. With an empty list, nothing happens.
    /// Otherwise a standard callback message is built with this automaton as void 1 (its address in data 1, as receivers decode it), the event as data 2 and `data` as data 3. It is handed to each non-null target in list order, then released.
    /// Iteration walks a snapshot of the list.
    pub fn send_callback_message(this: &dyn AutomatonClass, event: u32, event_data: u32) {
        let a = this.automaton();
        if a.callbacks.borrow().is_empty() {
            return;
        }
        let mut m = framework::message::StandardMessage::new(MSG_AUTOMATON_CALLBACK);
        framework::Message2::set_data1(&mut m, std::ptr::from_ref::<dyn AutomatonClass>(this).cast::<()>() as u64);
        framework::Message2::set_data2(&mut m, u64::from(event));
        framework::Message2::set_data3(&mut m, u64::from(event_data));
        let targets: Vec<_> = a.callbacks.borrow().clone();
        let _sender = CallbackSender::enter(framework::Message2::get_data1(&m), this.me_automaton());
        for t in targets.iter().flatten() {
            deliver_callback(t, &m);
        }
    }

    /// Reads the current opacity tween value. While the elapsed time is under the duration, advances it by `dt / 1000.0`; when it reaches the duration, the tween ends and its start becomes its end value. Then, if the value changed, sets opacity on every model: (true, v) when v is below 1.0, else (false, 1.0).
    pub fn update_opacity(&self, dt: f32) {
        let mut t = self.rd(|s| s.opacity_tween);
        let before = tween_value(t);
        let mut v = t[1];
        let dur = t[2];
        let mut recompute = true;
        if dur > t[3] {
            let e = addss(divss(dt, 1000.0), t[3]);
            t[3] = e;
            self.put_opacity_tween(t);
            if e >= dur {
                t[2] = 0.0;
                t[3] = 0.0;
                t[0] = v;
                self.put_opacity_tween(t);
                recompute = false;
            }
        }
        if recompute && dur > 0.0 {
            v = tween_value([t[0], t[1], dur, t[3]]);
        }
        if v == before {
            return;
        }
        let models = self.models_snapshot();
        for m in models.iter() {
            if 1.0f32 > v {
                m.set_opacity(true, v);
            } else {
                m.set_opacity(false, 1.0);
            }
        }
    }

    /// Relights the automaton only when there is a lighting manager, lighting is not disabled by flag `0x10_0000`, and there is a processor model. The thresholds depend on the zoom level (zero without view utilities). Relights when the orientation has changed by more than the zoom's orientation threshold, or when the squared distance moved exceeds the zoom's position threshold.
    /// Relighting calls `LightModel` on the manager (not forced), then stores the position and orientation.
    pub fn update_lighting(&self, this: &dyn AutomatonClass) {
        let lm = ctx().try_lighting_manager();
        let flag = this.check_automata_flag(0x0010_0000);
        let Some(lm) = lm else { return };
        if flag || self.model_processor.borrow().model.is_none() {
            return;
        }
        let zoom = ctx().try_view_utilities().map_or(0, |v| v.zoom().wrap::<usize>());
        let o = self.orientation.get();
        let lo = self.rd(|s| s.lighting_orientation);
        let min_o = LIGHTING_MIN_ORIENTATION_CHANGE[zoom].map(f32::from_bits);
        if !((o.x - lo.x).abs() > min_o[0]) && !((o.y - lo.y).abs() > min_o[1]) && !((o.z - lo.z).abs() > min_o[2]) {
            let p = self.position.get();
            let lp = self.rd(|s| s.lighting_position);
            let dx = p.x - lp.x;
            let dy = p.y - lp.y;
            let dz = p.z - lp.z;
            if !(dz * dz + (dy * dy + dx * dx) > f32::from_bits(LIGHTING_MIN_POSITION_CHANGE_SQUARE[zoom])) {
                return;
            }
        }
        self.model_processor.borrow_mut().light_model(&*lm, false);
        self.put_lighting_position(self.position.get());
        self.put_lighting_orientation(self.orientation.get());
    }

    /// Initializes lighting. When there are models and lighting is not disabled by flag `0x10_0000`, the first model's instance goes to the processor if it is not already its model. A successful `SetModel` ends here.
    /// Otherwise, even when it is the same model, a processor holding a model gets SetModel(null).
    pub fn init_lighting(&self, this: &dyn AutomatonClass) {
        let first = self.models.borrow().first().cloned();
        if let Some(m) = first
            && !this.check_automata_flag(0x0010_0000)
        {
            let mi = m.as_model_instance();
            let same = match (&self.model_processor.borrow().model, &mi) {
                (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
                (None, None) => true,
                _ => false,
            };
            if !same && self.model_processor.borrow_mut().set_model(mi.as_ref()) {
                return;
            }
        }
        if self.model_processor.borrow().model.is_none() {
            return;
        }
        self.model_processor.borrow_mut().set_model(None);
    }

    /// Adds the automaton to the collision system and returns whether it has an effect. Without models, only the answer is returned.
    /// The effect name is the vehicle collision effect, unless the occupant is in group 0x4005: then it is the freight car effect for group 0x4236 and the train effect otherwise. The effect is created through the effects manager at the state's transform (not tested).
    /// With an effect, the source transform gets a rotation aligned to the X axis with Y up from the orientation, the position, a field set to 1.0, and two flag bytes set to 2 and 5.
    /// Float parameter 15 is the orientation, scaled by speed times 1500 divided by the length of (z, y, x) when the sum of squares is positive.
    /// Void parameter 7 is the first model's instance, which is started with Start(0). The automaton flags `0x1_0000`, 0x2000 and 0x2000000 are set and flag 1 is cleared.
    /// If the registered effects list has items, they are shut down, then each item is started and its effect and transform are passed as void parameter 18 to the collision effect, in order.
    /// Pointers for `SetVoidParams` follow the effects crate convention: parameter 7 carries an `Rc<dyn ModelInstanceInterface>` (null without a model); parameter 18 carries the item's `Rc<dyn VisualEffectInterface>` and its `Transform`.
    /// True when the state has an effect.
    pub fn add_to_collision_system(&self, this: &dyn AutomatonClass, s: &Rc<RefCell<tAutomataState>>) -> bool {
        let has_effect = |s: &Rc<RefCell<tAutomataState>>| collide_state_effect(s).is_some();
        let first = self.models.borrow().first().cloned();
        let Some(first) = first else { return has_effect(s) };
        let occ = this.as_occupant().expect("cSC4Automaton+0x8 (the original calls through it)");
        let name = if occ.is_occupant_group(0x4005) {
            if occ.is_occupant_group(0x4236) { K_TRAIN_FREIGHT_CAR_COLLIDE_FX } else { K_TRAIN_COLLIDE_FX }
        } else {
            K_VEHICLE_COLLIDE_FX
        };
        let em = ctx().effects_manager();
        let mut out = collide_state_effect(s);
        em.create_visual_effect_by_name(name, &mut out);
        set_collide_state_effect(s, out.clone());
        let Some(fx) = out else { return false };

        let rot = ::av_scene3d::utilities::align_dir_to_x_with_y_up(&{
            let o = self.orientation.get();
            [o.x, o.y, o.z]
        });
        let pos = self.position.get();
        let v = |i: usize| Vector3 { x: rot[i * 3], y: rot[i * 3 + 1], z: rot[i * 3 + 2] };
        let t = av_iface::Transform {
            generation: 2,
            flags: 5,
            rot: av_iface::Matrix3 { rows: [v(0), v(1), v(2)] },
            trans_scale: [pos.x, pos.y, pos.z, 1.0],
        };
        fx.set_source_transform(&t);

        let o = self.orientation.get();
        let mut vel = [o.x, o.y, o.z];
        let sum = addss(mulss(o.z, o.z), addss(mulss(o.y, o.y), mulss(o.x, o.x)));
        if sum > 0.0 {
            let k = divss(mulss(self.rd(|s| s.actual_speed), 1500.0), sum.sqrt());
            vel = [mulss(o.x, k), mulss(o.y, k), mulss(k, o.z)];
        }
        fx.set_float_params(av_iface::VisualEffectParamType(15), &vel);

        let model = first.as_model_instance();
        let model_ptr = model.as_ref().map_or(std::ptr::null_mut(), |m| {
            std::ptr::from_ref::<Rc<dyn av_iface::ModelInstanceInterface>>(m) as *mut std::ffi::c_void
        });
        fx.set_void_params(av_iface::VisualEffectParamType(7), &[model_ptr]);
        fx.start(av_iface::VisualEffectTransitionType(0));
        this.set_automata_flag(0x1_0000, true);
        this.set_automata_flag(0x2000, true);
        this.set_automata_flag(0x200_0000, true);
        this.set_automata_flag(1, false);

        let mut items: Vec<::av_lib::model_reg_effects::CurrentEffectItem> = Vec::new();
        let got = {
            let mut re = self.reg_effects.borrow_mut();
            let got = re.get_current_effects(&mut items);
            if got {
                re.shutdown();
            }
            got
        };
        if got {
            for item in &items {
                let e = item.effect.as_ref().expect("CurrentEffectItem +0x0 (the original calls through it)");
                e.start(av_iface::VisualEffectTransitionType(0));
                let pe = std::ptr::from_ref::<Rc<dyn VisualEffectInterface>>(e) as *mut std::ffi::c_void;
                let pt = &raw const item.transform as *mut std::ffi::c_void;
                fx.set_void_params(av_iface::VisualEffectParamType(18), &[pe, pt]);
            }
        }
        drop(items);
        true
    }

    /// Handles entering a state. With no state: plays animation 0, sends callback message 12 with 0, and returns false.
    /// Otherwise: sets the flags, plays the animation, and starts the sound when its id is not 0. Then, by state id:
    /// 11 is a random walk: position delta 0, vertical speed -0.01, orientation set, extra value 0.
    /// 14 is a plummet: vertical speed 0, a random value between 1.0 and 2.5 times 1000, the orientation's y, a fixed constant, 0.5, and the target cleared.
    /// 15 is a plop jump: a field set to the position's y, and another set to a random value between 30 and 50 divided by 3600.
    /// 16 is player drive: the marked-for-removal flag is cleared, opacity is set to 1.0 with a 0.0 tween, flags 0x2000000, 2 and `0x1_0000` are set, the speed tween is zeroed, the thirteen commands are reset, the flags are cleared, the fifth float is reset, and the target is cleared.
    /// 18 sets flags 0x2000000 and 0x2000. 20 adds the automaton to the collision system.
    /// A behavior template sets flags 0x2000, 0x20000, 0x40000, 0x4000, 0x400000 and 0x800000 according to six bytes of its data, then sets the speed from the template.
    /// State 1 calls Remove(false).
    /// Then SendCallbackMessage(12, id) is sent. If there is a controller, its `handle_enter_state` is called and its answer is returned; otherwise false.
    /// Pointers that are overwritten without release are dropped by the Rc.
    /// `SetMarkedForRemove` is called non-virtually here, because the class trait has no such method and no subclass overrides it in this port.
    pub fn handle_enter_state(this: &dyn AutomatonClass, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        let a = this.automaton();
        let Some(s) = s else {
            this.play_anim_by_id(0);
            this.send_callback_msg(12, 0);
            return false;
        };
        let (f28, f24) = {
            let mut st = s.borrow_mut();
            let b = st.base_mut();
            b.dword_2c = a.rd(|s| s.automata_flags);
            (b.dword_28, b.sfx_handle)
        };
        this.play_anim_by_id(f28);
        if f24 != 0 {
            this.start_sfx(f24);
        }
        let id = s.borrow().base().qword_8.trunc::<u32>();
        match id {
            11 => {
                let o = a.orientation.get();
                let mut st = s.borrow_mut();
                let w = st.as_state_mut::<AutomataStateRandomWalk>().expect("tAutomataStateRandomWalk (state 11)");
                w.turn_timer = 0.0;
                w.pause_timer = f32::from_bits(0xbc23_d70a);
                w.heading = o;
                w.idle_flag = 0;
            }
            14 => {
                let r = with_s_random(|r| r.random_double_range_uniform(1.0, 2.5));
                let o = a.orientation.get();
                let mut st = s.borrow_mut();
                let p = st.as_state_mut::<AutomataStatePlummet>().expect("tAutomataStatePlummet (state 14)");
                p.float_48 = 0.0;
                p.float_44 = (r * 1000.0).to_f32_lossy();
                p.start_height = o.y;
                p.float_38 = f32::from_bits(0xbb88_888a);
                p.float_3c = 0.5;
                p.splash_effect = None;
            }
            15 => {
                let y = a.position.get().y;
                let r = with_s_random(|r| r.random_double_range_uniform(30.0, 50.0));
                let mut st = s.borrow_mut();
                let p = st.as_state_mut::<AutomataStatePlopJump>().expect("tAutomataStatePlopJump (state 15)");
                p.floor_height = y;
                p.vertical_speed = (r * 0.000_277_777_813_607_826_83).to_f32_lossy();
            }
            16 => {
                let o = a.orientation.get();
                let pos = a.position.get();
                let r = a.rd(|s| s.radius);
                let h = f32::from_bits(0x3f00_0000);
                let x1 = mulss(mulss(o.x, r), h);
                let x2 = mulss(mulss(o.y, r), h);
                let x0 = mulss(mulss(r, o.z), h);
                {
                    let mut st = s.borrow_mut();
                    let p =
                        st.as_state_mut::<AutomataStatePlayerDrive>().expect("tAutomataStatePlayerDrive (state 16)");
                    p.speed_38 = 0.0;
                    p.orientation_48 = [o.x, o.y, o.z];
                    p.orientation_60 = [o.x, o.y, o.z];
                    p.position_54 = [subss(pos.x, x1), subss(pos.y, x2), subss(pos.z, x0)];
                    p.value_6c = 0;
                    p.damage = 0;
                    p.speed = 0.0;
                    p.mouse_x = 0;
                    p.mouse_y = 0;
                    p.speed_flag = 0;
                    p.toggle_255 = 0;
                    p.value_258 = u64::MAX;
                }
                Automaton::set_marked_for_remove(this, false);
                this.set_opacity(1.0, 0.0);
                this.set_automata_flag(0x0200_0000, true);
                this.set_automata_flag(2, true);
                this.set_automata_flag(0x0001_0000, true);
                a.put_speed_tween([0.0; 4]);
                let mut st = s.borrow_mut();
                let p = st.as_state_mut::<AutomataStatePlayerDrive>().expect("tAutomataStatePlayerDrive (state 16)");
                for i in 0..13 {
                    p.command_press_times[i] = f32::from_bits(0xbf80_0000);
                    p.ints_120[i] = 0;
                    p.cmds.short_press[i] = 0;
                    p.cmds.repeat_limit[i] = -1;
                    p.cmds.repeat_count[i] = 0;
                    p.cmds.repeat_delay[i] = f32::from_bits(0xbf80_0000);
                    p.cmds.repeat_timer[i] = 0.0;
                    p.cmds.active[i] = 1;
                    p.command_flags[i] = 0;
                }
                p.command_press_times[4] = 0.0;
                p.damage_effect = None;
            }
            18 => {
                this.set_automata_flag(0x0200_0000, true);
                this.set_automata_flag(0x2000, true);
            }
            20 => {
                a.add_to_collision_system(this, s);
            }
            _ => {}
        }
        let tp = s.borrow().base().cleared_30;
        if tp != 0 {
            // SAFETY: the template pointer PushState stored (`base.f30` in push_state);
            // the templates live in the script system for the whole city.
            let t = unsafe { &*(tp as *const tBehaviorTemplate) };
            let b5c = t.dword_5c.to_le_bytes();
            let b60 = t.word_60.to_le_bytes();
            let flags = [
                (b5c[0], 0x2000),
                (b5c[1], 0x2_0000),
                (b5c[2], 0x4_0000),
                (b5c[3], 0x4000),
                (b60[0], 0x40_0000),
                (b60[1], 0x80_0000),
            ];
            for (b, f) in flags {
                if b != 0 {
                    this.set_automata_flag(f, true);
                }
            }
            this.set_speed_from_behavior_template(t);
        }
        let mut id = s.borrow().base().qword_8.trunc::<u32>();
        if id == 1 {
            this.remove(false);
            id = s.borrow().base().qword_8.trunc::<u32>();
        }
        this.send_callback_msg(12, id);
        let ctl = s.borrow().base().controller.clone();
        let Some(ctl) = ctl else { return false };
        let id = s.borrow().base().qword_8.trunc::<u32>();
        ctl.handle_enter_state(this.me_automaton().as_ref(), id)
    }

    /// Registers the automaton in the in-game data registry and returns its id. An occupant already registered returns its existing id.
    /// Otherwise a node for the occupant is added to the city's automata script system. Float values x, y and z are added from the position, and callback values `fade_out`, remove, `attach_anim`, `play_anim`, `play_sfx` and `push_state` are added, keyed to the occupant with the occupant as context.
    /// The registry service is looked up for each call and used without a null check.
    pub fn register_in_game_data_registry(this: &dyn AutomatonClass) -> u64 {
        use ::av_effects::ns_game_data_registry as ns;
        let a = this.automaton();
        let occ = this.as_occupant().map(|o| o as Rc<dyn Object>);
        let ss = av_iface::prelude::ctx().city().get_automata_script_system().map(|s| s as Rc<dyn Object>);
        let gdr = automaton_gdr_service().expect("cISC4GameDataRegistry (the original calls through null)");
        let id = gdr.get_entry_id(occ.as_ref());
        if id != 0 {
            return id;
        }
        ns::add_node_c_igz_unknown_c_automata_script_system(
            occ.as_ref(),
            "",
            ss.as_ref(),
            0,
            std::ptr::null_mut(),
            Some(&gdr),
        );
        let me = this.me_automaton().map(|m| m as Rc<dyn Object>);
        let p = a.position.as_ptr().cast::<f32>();
        for (i, name) in ["x", "y", "z"].into_iter().enumerate() {
            let key = p.wrapping_add(i).cast::<std::ffi::c_void>();
            ns::add_value_c_automaton(
                key,
                name,
                ns::generic_value_exchnage_func_float32,
                me.as_ref(),
                2,
                std::ptr::null_mut(),
                Some(&gdr),
            );
        }
        let ctx = gdr_context_of(occ.as_ref());
        if let Some(a) = this.me_automaton() {
            gdr_context_register(ctx, &a);
        }
        let calls: [(&str, av_iface::GameDataRegistry_ValueCallFn); 6] = [
            ("fade_out", gdr_fade_out),
            ("remove", gdr_remove),
            ("attach_anim", gdr_attach_anim),
            ("play_anim", gdr_play_anim),
            ("play_sfx", gdr_play_sfx),
            ("push_state", gdr_push_state),
        ];
        let mut r = 0;
        for (name, f) in calls {
            r = ns::add_value_c_igz_unknown(std::ptr::null_mut(), name, f, occ.as_ref(), 0, ctx, Some(&gdr));
        }
        r
    }
}

/// The av_iface's MessageTarget2Interface (`framework::message`) takes `&mut self` in `DoMessage`, but the
/// callback list shares the targets (the original calls through the shared pointer). The port's
/// targets are adapters that forward to `&self` methods (interior mutability only).
fn deliver_callback(t: &Rc<dyn av_iface::MessageTarget2Interface>, m: &dyn framework::Message2) -> bool {
    // SAFETY: single-threaded; the targets keep no state of their own that DoMessage mutates.
    unsafe { (*(Rc::as_ptr(t) as *mut dyn av_iface::MessageTarget2Interface)).do_message(m) }
}

/// A sender being delivered: (its data-1 address, itself).
type SenderEntry = (u64, Option<Rc<dyn AutomatonInterface>>);

thread_local! {
    /// The automaton whose SendCallbackMessage is being delivered: (its data-1 address, itself).
    static CALLBACK_SENDER: RefCell<Vec<SenderEntry>> = const { RefCell::new(Vec::new()) };
}

/// The void 1 of the callback message is the automaton's address, which controller managers hand to every controller's remove handler. This port's message carries only that address (as data 1). While `send_callback_message` delivers, this records the sender so a receiver can turn the address back into the automaton ([`callback_sender`]). Nests.
pub struct CallbackSender;

impl CallbackSender {
    pub fn enter(addr: u64, a: Option<Rc<dyn AutomatonInterface>>) -> CallbackSender {
        CALLBACK_SENDER.with(|s| s.borrow_mut().push((addr, a)));
        CallbackSender
    }
}

impl Drop for CallbackSender {
    fn drop(&mut self) {
        let _ = CALLBACK_SENDER.try_with(|s| s.borrow_mut().pop());
    }
}

/// The automaton being delivered whose callback message has data 1 = `addr` (see
/// [`CallbackSender`]); None outside a delivery or for another address.
pub fn callback_sender(addr: u64) -> Option<Rc<dyn AutomatonInterface>> {
    CALLBACK_SENDER.with(|s| s.borrow().iter().rev().find(|(a, _)| *a == addr).and_then(|(_, r)| r.clone()))
}

/// The message type used for automaton callbacks.
pub const MSG_AUTOMATON_CALLBACK: u32 = <msg::AutomatonCallback as MessageId>::ID;

macro_rules! automaton_gdr_call {
    ($name:ident, $f:ident) => {
        /// The GDR value-call face of the Automaton command (`Option` parameter sets in the
        /// av_iface callback type; the original dereferences them).
        fn $name(
            data: *mut std::ffi::c_void,
            i: Option<&Rc<dyn av_iface::CommandParameterSetInterface>>,
            o: Option<&Rc<dyn av_iface::CommandParameterSetInterface>>,
            gdr: &dyn av_iface::GameDataRegistryInterface,
        ) -> bool {
            let i = i.expect("cIGZCommandParameterSet (the original does not test)");
            let o = o.expect("cIGZCommandParameterSet (the original does not test)");
            Automaton::$f(data, &**i, &**o, gdr)
        }
    };
}
automaton_gdr_call!(gdr_fade_out, s_fade_out);
automaton_gdr_call!(gdr_remove, s_remove);
automaton_gdr_call!(gdr_attach_anim, s_attach_anim);
automaton_gdr_call!(gdr_play_anim, s_play_anim);
automaton_gdr_call!(gdr_play_sfx, s_play_sfx);
automaton_gdr_call!(gdr_push_state, s_push_state);

impl Automaton {
    /// Removes a model instance from the automaton. With models, the registered effects drop their model when it is the first model's.
    /// If the automaton is in the renderer and has models, it is first removed from the renderer directly. Every entry equal to `m` is erased from the models; the processor drops its model if it is `m`'s, and `m` is released each time.
    /// Then, if it was in the renderer and models remain, it is placed back in the renderer, and lighting is initialized.
    pub fn remove_model_instance(&self, this: &dyn AutomatonClass, m: &Rc<dyn ModelInstanceAnimatedInterface>) {
        let same = |a: &Option<Rc<dyn ModelInstanceInterface>>, b: &Option<Rc<dyn ModelInstanceInterface>>| match (a, b)
        {
            (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
            (None, None) => true,
            _ => false,
        };
        let first = self.models.borrow().first().cloned();
        if let Some(first) = first {
            let fm = first.as_model_instance();
            let hit = same(&self.reg_effects.borrow().model, &fm);
            if hit {
                self.reg_effects.borrow_mut().set_model(None);
            }
        }
        let in_renderer = self.occ.get_flags() & 2 != 0;
        if in_renderer && !self.models.borrow().is_empty() {
            self.place_in_renderer(this, false);
        }
        let mi = m.as_model_instance();
        loop {
            let pos = self.models.borrow().iter().position(|x| std::ptr::addr_eq(Rc::as_ptr(x), Rc::as_ptr(m)));
            let Some(i) = pos else { break };
            let removed = self.models.borrow_mut().remove(i);
            if same(&self.model_processor.borrow().model, &mi) {
                self.model_processor.borrow_mut().set_model(None);
            }
            drop(removed);
        }
        if in_renderer && !self.models.borrow().is_empty() {
            self.place_in_renderer(this, true);
        }
        self.init_lighting(this);
    }

    /// Sets the opacity target as a tween lasting `time`. When `time` is below 0.001 the change is immediate: every non-null model gets `set_opacity(true, opacity)` when `opacity < 1.0`, otherwise `(false, 1.0)` (NaN included).
    pub fn set_opacity(&self, opacity: f32, time: f32) {
        let mut t = self.rd(|s| s.opacity_tween);
        tween_set_desired(&mut t, opacity, time);
        self.put_opacity_tween(t);
        if 0.001f32 > time {
            let models = self.models_snapshot();
            for m in models.iter() {
                if 1.0f32 > opacity {
                    m.set_opacity(true, opacity);
                } else {
                    m.set_opacity(false, 1.0);
                }
            }
        }
    }

    /// Assigns the automata group. A null group does nothing. Otherwise the group ID is stored. When the minimum speed is above 0, the maximum is the first positive max speed found walking up the parent groups (0 if none). A random speed in that range, times 1/3600, becomes the default speed and is applied with `SetSpeed(v, 0)`. Then key effects are stopped and re-initialized.
    pub fn set_automata_group(&self, this: &dyn AutomatonClass, g: Option<&Rc<av_iface::OccupantGroupTemplate>>) {
        let Some(g) = g else { return };
        self.put_automata_group(g.group_id.get());
        let lo = g.speed_min.get();
        if lo > 0.0 {
            let mut cur = g.clone();
            let mut hi = cur.speed_max.get();
            while !(hi > 0.0) {
                let p = cur.parent.borrow().clone();
                match p {
                    None => {
                        hi = 0.0;
                        break;
                    }
                    Some(p) => {
                        cur = p;
                        hi = cur.speed_max.get();
                    }
                }
            }
            let r = with_s_random(|r| r.random_double_range_uniform(f64::from(lo), f64::from(hi)));
            let v = mulss(r.to_f32_lossy(), (1.0f64 / 3600.0).to_f32_lossy());
            self.put_default_speed(v);
            this.set_speed(v, 0.0);
        }
        self.stop_key_effects(this);
        self.init_key_effects(this);
    }

    /// Handles leaving a state. A null state returns false.
    /// Leaving the attach-animation state removes and releases its model. Leaving the player-drive state clears the drive command bytes and stops key effects, then runs the state's shutdown as for the exit-state case below. Any sound effect is stopped.
    /// The automaton's flags take the state's flag word, keeping the bits under mask `0x0600_c001`. A callback message 13 with the state id is sent. With a controller, its `handle_exit_state` result is returned; otherwise true.
    pub fn handle_exit_state(&self, this: &dyn AutomatonClass, s: Option<&Rc<RefCell<tAutomataState>>>) -> bool {
        let Some(s) = s else { return false };
        let id = s.borrow().base().qword_8.trunc::<u32>();
        match id {
            19 => {
                let m = s.borrow().as_state::<AutomataStateAttachAnim>().and_then(|a| a.model.clone());
                if let Some(m) = m {
                    self.remove_model_instance(this, &m);
                    if let Some(a) = s.borrow_mut().as_state_mut::<AutomataStateAttachAnim>() {
                        a.model = None;
                    }
                }
            }
            16 | 20 => {
                if id == 16 {
                    if let Some(p) = s.borrow_mut().as_state_mut::<AutomataStatePlayerDrive>() {
                        for i in [5usize, 6, 7, 8, 9, 0, 4] {
                            p.command_flags[i] = 0;
                        }
                    }
                    self.stop_key_effects(this);
                }
                let me: &dyn AutomatonInterface = this;
                s.borrow_mut().shutdown(me);
            }
            _ => {}
        }
        let (f24, f2c, ctl) = {
            let b = s.borrow();
            (b.base().sfx_handle, b.base().dword_2c, b.base().controller.clone())
        };
        if f24 != 0 {
            this.stop_sfx(f24);
        }
        self.put_automata_flags(f2c | (self.rd(|s| s.automata_flags) & 0x600c001));
        this.send_callback_msg(13, id);
        let Some(ctl) = ctl else { return true };
        ctl.handle_exit_state(this.me_automaton().as_ref(), id)
    }

    /// Attaches an animation, built from the first three parameters as a key, with arguments 1, true and -1.0. Returns true.
    pub fn s_attach_anim(
        entry_data: *mut std::ffi::c_void,
        input: &dyn av_iface::CommandParameterSetInterface,
        _out: &dyn av_iface::CommandParameterSetInterface,
        gdr: &dyn av_iface::GameDataRegistryInterface,
    ) -> bool {
        if let Some(a) = gdr_automaton(entry_data, gdr) {
            let key = gdr_key(input);
            a.attach_anim(&key, av_iface::AnimInfo_ePlayMode(1), true, -1.0);
        }
        true
    }

    /// Plays an animation on the entry's automaton. With three parameters it plays the key built from them. With one parameter it plays the string value of the second parameter (index 1 is read even though the set has one parameter). Returns true.
    pub fn s_play_anim(
        entry_data: *mut std::ffi::c_void,
        input: &dyn av_iface::CommandParameterSetInterface,
        _out: &dyn av_iface::CommandParameterSetInterface,
        gdr: &dyn av_iface::GameDataRegistryInterface,
    ) -> bool {
        if let Some(a) = gdr_automaton(entry_data, gdr) {
            if input.get_parameter_count() == 3 {
                let key = gdr_key(input);
                a.play_anim(&key);
            } else if input.get_parameter_count() == 1 {
                let mut s = framework::string::EngineString::new();
                input
                    .index(1)
                    .expect("in[1] of a one-parameter set: the original reads past it")
                    .get_val_string(&mut s);
                a.play_anim_by_name(&s);
            }
        }
        true
    }

    /// Starts the sound effect whose hex ID is the first parameter, when that ID is nonzero. Returns true.
    pub fn s_play_sfx(
        entry_data: *mut std::ffi::c_void,
        input: &dyn av_iface::CommandParameterSetInterface,
        _out: &dyn av_iface::CommandParameterSetInterface,
        gdr: &dyn av_iface::GameDataRegistryInterface,
    ) -> bool {
        if let Some(a) = gdr_automaton(entry_data, gdr) {
            let v = input.index(0).expect("cIGZCommandParameterSet[0] null: the original crashes");
            let id = crate::automata_scripts::AutomataScriptSystem::get_hex_from_variant(&*v);
            if id != 0 {
                a.start_sfx(id);
            }
        }
        true
    }
}

// =============================================================================================
// Automaton, sheet R7-O0-10c: the tweens and the OBB, position and orientation, placement in
// the occupant manager and in the renderer, MoveTo/FinishMove and the animation and state ticks.
// =============================================================================================

/// Clamp used by the tweens: `min(1, t)`, so NaN stays NaN, and 0 when `t < 0`.
fn tween_clamp(t: f32) -> f32 {
    let m = if 1.0 < t { 1.0 } else { t };
    if t < 0.0 { 0.0 } else { m }
}

/// Tween state: current value, desired value, duration and elapsed time.
pub type TweenStruct = [f32; 4];

/// Sets a new desired value. Does nothing when it equals the current desired value (NaN is never equal). Otherwise the current value is set to the tween's present position: interpolated from current toward desired by the clamped elapsed/duration when duration is positive, else the desired value. Then desired = x, duration = d and elapsed = 0.
pub fn tween_set_desired(t: &mut TweenStruct, x: f32, d: f32) {
    let mut v = t[1];
    if v == x {
        return;
    }
    if t[2] > 0.0 {
        let c = tween_clamp(divss(t[3], t[2]));
        v = addss(mulss(subss(v, t[0]), c), t[0]);
    }
    t[0] = v;
    t[1] = x;
    t[2] = d;
    t[3] = 0.0;
}

/// Writes the four float fields to the stream in order.
pub fn tween_write(t: &TweenStruct, os: &dyn OStream) {
    for v in t {
        os.set_float32(*v);
    }
}

/// 36 bytes: valid flag, center x/z, half extents, two zeroed fields, and axis (cos, -sin).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AutomataOBB {
    pub valid: u8,
    pub center_x: f32,
    pub center_z: f32,
    pub half_extent_x: f32,
    pub half_extent_z: f32,
    pub zero_14: u32,
    pub zero_18: u32,
    pub axis_cos: f32,
    pub axis_neg_sin: f32,
}

impl AutomataOBB {
    /// Builds the box from the automaton's model. Without a model all fields are zeroed. Otherwise width is max.x - min.x and depth is max.z - min.z, reduced by 2.0/1.0 when the automaton answers the train-car interface query (released at once) and by 0.5/0.5 otherwise. Center is the model translation (x, z) plus `pos` (x, z). Half extents are size * 0.5 * `scale`. Axis is (m00, -m02) normalized by 1/sqrt(m00² + m02²). Then valid.
    /// On the early return the valid flag is not written; here the struct starts from Default, so it stays false.
    pub fn new(a: &dyn AutomatonClass, pos: &Vector3, scale: f32) -> Self {
        let mut o = AutomataOBB::default();
        let Some(m) = a.get_model_instance() else { return o };
        let mut bb = BoundingBox { min: Vector3 { x: 1.0, y: 1.0, z: 1.0 }, max: Vector3 { x: 0.0, y: 0.0, z: 0.0 } };
        m.get_bounds(&mut bb);
        // Train-car automata (a train is one too) have long models: the box is shrunk by 2.0 x 1.0 instead of 0.5 x 0.5.
        let long = a.as_train_car().is_some();
        let (sx, sz) = if long { (2.0f32, 1.0f32) } else { (0.5, 0.5) };
        let w = subss(subss(bb.max.x, bb.min.x), sx);
        let d = subss(subss(bb.max.z, bb.min.z), sz);
        let mut t = identity_transform();
        m.get_transform(&mut t);
        o.center_x = addss(t.trans_scale[0], pos.x);
        o.center_z = addss(t.trans_scale[2], pos.z);
        o.half_extent_x = mulss(mulss(w, 0.5), scale);
        o.half_extent_z = mulss(mulss(d, 0.5), scale);
        let (c, s) = (t.rot.rows[0].x, t.rot.rows[0].z);
        let inv = divss(1.0, addss(mulss(c, c), mulss(s, s)).sqrt());
        o.axis_cos = mulss(c, inv);
        o.axis_neg_sin = -mulss(inv, s);
        o.valid = 1;
        o
    }

    /// False unless both boxes are valid. Otherwise runs the separating-axis test over the four axes.
    pub fn test_for_collision(&self, b: &AutomataOBB) -> bool {
        if self.valid == 0 || b.valid == 0 {
            return false;
        }
        let half_x = self.half_extent_x;
        let cos_a = self.axis_cos;
        let sin_a = self.axis_neg_sin;
        let dx = subss(b.center_x, self.center_x);
        let dz = subss(b.center_z, self.center_z);
        let proj = addss(mulss(cos_a, dx), mulss(dz, sin_a));
        let cc = mulss(cos_a, b.axis_cos);
        let sin_b = b.axis_neg_sin;
        let cs = mulss(cos_a, sin_b);
        let r00 = addss(mulss(sin_b, sin_a), cc);
        let r02 = subss(cs, mulss(b.axis_cos, sin_a));
        let abs_proj = proj.abs();
        let half_bx = b.half_extent_x;
        let ra = addss(mulss(half_bx, r00).abs(), half_x);
        let half_bz = b.half_extent_z;
        let neg_r02 = -r02;
        if subss(abs_proj, addss(mulss(half_bz, neg_r02).abs(), ra)) > 0.0 {
            return false;
        }
        let dx_sin = mulss(dx, sin_a);
        let proj2 = subss(mulss(cos_a, dz), dx_sin);
        let half_z = self.half_extent_z;
        if subss(proj2.abs(), addss(addss(mulss(half_bx, r02).abs(), half_z), mulss(r00, half_bz).abs())) > 0.0 {
            return false;
        }
        let proj3 = addss(mulss(proj, r00), mulss(proj2, r02)).abs();
        let abs_r00 = r00.abs();
        if subss(proj3, addss(addss(half_bx, mulss(half_x, abs_r00)), mulss(r02.abs(), half_z))) > 0.0 {
            return false;
        }
        let v = addss(mulss(proj, neg_r02), mulss(proj2, r00)).abs();
        !(subss(v, addss(addss(half_bz, mulss(half_x, neg_r02.abs())), mulss(abs_r00, half_z))) > 0.0)
    }
}

/// Transform with zero flags, identity rotation, and the (0, 0, 0, 1) vector set.
fn identity_transform() -> Transform {
    let mut t = Transform::default();
    t.rot.rows =
        [Vector3 { x: 1.0, y: 0.0, z: 0.0 }, Vector3 { x: 0.0, y: 1.0, z: 0.0 }, Vector3 { x: 0.0, y: 0.0, z: 1.0 }];
    t.trans_scale = [0.0, 0.0, 0.0, 1.0];
    t
}

/// `AlignZToDirWithYUp(Vector3` const&, Matrix3&) (av_scene3d): the nine floats in memory
/// order as the matrix rows.
fn align_z(d: Vector3) -> Matrix3 {
    let m = av_scene3d::utilities::align_z_to_dir_with_y_up(&[d.x, d.y, d.z]);
    let r = |i: usize| Vector3 { x: m[3 * i], y: m[3 * i + 1], z: m[3 * i + 2] };
    Matrix3 { rows: [r(0), r(1), r(2)] }
}

/// Returns the shared renderer service as the 3D render interface.
fn renderer() -> Option<Rc<dyn Render3DInterface>> {
    ctx().try_renderer()
}

/// Computes floor(v * 0.0625) by rounding `v - 0.5` to nearest-even via the float magic-number trick, adding one when that result equals `v` exactly.
fn cell_of(v: f32) -> i32 {
    let b = ((v - 0.5) + 12582912.0f32).to_bits().cast_signed();
    let lo = b.wrapping_sub(0x4b400000);
    let hi = b.wrapping_sub(0x4b3fffff);
    if v == hi.to_f32_lossy() { hi } else { lo }
}

/// The byte array of an `AutomataStatePlayerDrive` (state 16) that `StartAllEffects` reads per key
/// effect: not a field of the port's struct yet.
fn player_drive_key_flag(s: &RefCell<tAutomataState>, key: u8) -> u8 {
    let st = s.borrow();
    let pd = st.as_state::<AutomataStatePlayerDrive>().expect("tAutomataStatePlayerDrive (state 16)");
    *pd.command_flags.get(key as usize).expect("key effect key < 13 (the original reads past +0x23d)")
}

/// Loads an animated model from a resource key. An 3D model type loads a mesh animation through the resource manager, whose lookup is not checked for failure. A sprite type builds a sprite animated instance and hands it out as its COM object. Any other type gives None. Callers pass a null out pointer, which every failure path leaves null.
pub(crate) fn animated_model_from_key(key: &PersistResourceKey) -> Option<Rc<dyn ModelInstanceAnimatedInterface>> {
    let get_res_model = |k: &::persist::dbpf::TGI, iid: u32| -> Option<Rc<dyn av_iface::ResModelInterface>> {
        let rm = ::av_res::exemplar_cache::sp_rm_slots().expect("SL::spRM is null (the original does not check)");
        rm.get_resource(k, iid)?.role::<dyn av_iface::ResModelInterface>()
    };
    let mut out = None;
    if !::av_scene3d::animated_model::get_animated_model_from_resource_key(
        &::av_scene3d::res_com::GameSpriteServices,
        &get_res_model,
        key,
        &mut out,
    ) {
        return None;
    }
    match out? {
        ::av_scene3d::animated_model::AnimatedModel::Mesh(m) => Some(m),
        ::av_scene3d::animated_model::AnimatedModel::Sprite(s) => {
            Some(::av_scene3d::res_com::ModelInstanceAnimatedSpriteCom::wrap(s))
        }
    }
}

#[cfg(test)]
mod animated_model_from_key_tests;

/// Property ID of the automata groups list.
const PROP_AUTOMATA_GROUPS: u32 = 0xaa1d_d396;

/// Returns the game data registry service, or None without a framework or the service.
fn automaton_gdr_service() -> Option<Rc<dyn av_iface::GameDataRegistryInterface>> {
    crate::automata_scripts::gdr_service()
}

/// Interface pointers are compared to identify the same COM object.
/// Queries the object for its message-target-2 interface, used for chased-automaton callbacks. Every port class answers, and the result is wrapped in a `Message2Callback` since the callback list holds message targets.
fn callback_target(
    obj: Rc<dyn Object>,
    serializable: Option<&Rc<dyn av_iface::Serializable>>,
) -> Option<Rc<dyn av_iface::MessageTarget2Interface>> {
    let target = framework::object::role::<dyn framework::message2::MessageTarget2Interface, _>(&obj)?;
    let callback: Rc<dyn av_iface::MessageTarget2Interface> = Rc::new(Message2Callback { object: obj, target });
    if let Some(s) = serializable {
        framework::concrete_slot::publish_role_as(&callback, s);
    }
    Some(callback)
}

/// Reads one callback from the stream: reads the object, then queries its message-target-2 interface. Returns None when there is none.
fn read_callback(is: &dyn IStream) -> Option<Rc<dyn av_iface::MessageTarget2Interface>> {
    let obj: Option<Rc<dyn av_iface::Serializable>> = ::av_lib::load_save::read_serializable(is, false).ok().flatten();
    let obj = obj?;
    callback_target(Rc::clone(&obj) as Rc<dyn Object>, Some(&obj))
}

/// Unlike the original game, the callback list (`callbacks`) and `AutomatonInterface::add_callback` take
/// an object's `framework::message2` target (the `MessageTarget2Interface` its face 0x452294aa holds) as
/// the `framework::message` target. The message's type and data 1..3 go to the object's
/// `DoMessage`; the interface lookup is the object's (Write saves the object), and so is its
/// identity (`AddCallback` / `RemoveCallback` compare the object, as the original compares its
/// identity).
struct Message2Callback {
    object: Rc<dyn Object>,
    target: Rc<dyn framework::message2::MessageTarget2Interface>,
}

impl Drop for Message2Callback {
    fn drop(&mut self) {
        // The object was published under this callback's address; the address is free for reuse
        // from here on, so the publication goes with the callback.
        framework::concrete_slot::set_role_at::<dyn av_iface::Serializable>(std::ptr::from_ref(self).cast(), None);
    }
}

impl Object for Message2Callback {
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        Rc::clone(&self.object).by_id(iid)
    }
}

impl av_iface::MessageTarget2Interface for Message2Callback {
    fn do_message(&mut self, msg: &dyn av_iface::Message2) -> bool {
        use framework::message2::Message2 as _;
        let m = framework::message2::StandardMessage::with_type(msg.get_type());
        m.set_data(1, msg.get_data1());
        m.set_data(2, msg.get_data2());
        m.set_data(3, msg.get_data3());
        self.target.do_message(&(m as framework::message2::MessageRef))
    }
    fn as_message2_target(&self) -> Option<framework::message2::TargetRef> {
        Some(Rc::clone(&self.target))
    }
    fn target_identity(&self) -> *const () {
        Rc::as_ptr(&self.object).cast::<()>()
    }
}

fn same_target(a: &dyn av_iface::MessageTarget2Interface, b: &dyn av_iface::MessageTarget2Interface) -> bool {
    std::ptr::eq(a.target_identity(), b.target_identity())
}

/// 1/3600 as a float constant, used to convert speeds given per hour.
const K_PER_HOUR: f32 = f32::from_bits(0x3991_a2b5);

impl Automaton {
    /// Adds a model instance from a key. A key without an instance returns None. The first key with an instance becomes the primary key. While it loads the model is removed from the renderer (occupant flag 2). A loaded model gets the occupant as owner, property set 1, the view's zoom and rotation, and its position, and is added to the model list with its key recorded. Then the renderer initializes lighting. Returns the model without an extra reference.
    pub fn add_model_instance(
        &self,
        this: &dyn AutomatonClass,
        key: &PersistResourceKey,
    ) -> Option<Rc<dyn ModelInstanceAnimatedInterface>> {
        if key.instance_id == 0 {
            return None;
        }
        if self.rd(|s| s.first_model_key).instance_id == 0 {
            self.put_first_model_key(*key);
            self.put_model_instance_id(key.instance_id);
        }
        let flags = self.occ.get_flags();
        if flags & 2 != 0 {
            this.place_in_renderer(false);
        }
        let model = animated_model_from_key(key);
        if let Some(m) = &model {
            let mi = m.as_model_instance().expect("cIS3DModelInstanceAnimated::AsModelInstance");
            let owner = this.as_occupant().map(av_iface::occupant_handle);
            mi.set_owner(owner.as_ref());
            mi.set_properties(1);
            let (mut zoom, mut rotation) = (0, 0);
            ctx().view_utility_statics().get_zoom_and_rotation(&mut zoom, &mut rotation);
            m.set_zoom_and_rotation(zoom, rotation);
            self.position_model_instance(&**m);
            self.models.borrow_mut().push(m.clone());
            self.model_keys.borrow_mut().push(*key);
        }
        if flags & 2 != 0 {
            this.place_in_renderer(true);
        }
        this.init_lighting();
        model
    }

    /// Replaces the model instance for a key. Does nothing when the key's instance is already the primary one; otherwise it becomes the primary instance. If the regular effects hold the first model, they release it and get it back at the end. While loading the model is removed from the renderer (occupant flag 2, read once). The model for the key (a sprite-type key falls back to the animated-model type with the same group and instance) gets the occupant as owner, property set 1, the view's zoom and rotation, and its position. It takes the place of the old model in the list (the old one is released and removed from the model processor if it held it) or is appended. Its index entry records the key; there is no bounds check, so an index past the end panics. Lighting is always initialized.
    pub fn replace_model_instance(
        &self,
        this: &dyn AutomatonClass,
        m: Option<&Rc<dyn ModelInstanceAnimatedInterface>>,
        key: &PersistResourceKey,
    ) {
        if key.instance_id == self.rd(|s| s.model_instance_id) {
            return;
        }
        self.put_model_instance_id(key.instance_id);
        let first_mi = || {
            self.models
                .borrow()
                .first()
                .map(|f| f.as_model_instance().expect("cIS3DModelInstanceAnimated::AsModelInstance"))
        };
        let mut had_effects_model = false;
        if let Some(first) = first_mi() {
            let held = self.reg_effects.borrow().get_model();
            if held.as_ref().is_some_and(|h| std::ptr::addr_eq(Rc::as_ptr(h), Rc::as_ptr(&first))) {
                self.reg_effects.borrow_mut().set_model(None);
                had_effects_model = true;
            }
        }
        let flags = self.occ.get_flags();
        if flags & 2 != 0 {
            this.place_in_renderer(false);
        }
        let found =
            m.and_then(|m| self.models.borrow().iter().position(|x| std::ptr::addr_eq(Rc::as_ptr(x), Rc::as_ptr(m))));
        let index = found.unwrap_or(self.models.borrow().len());
        let mut model = animated_model_from_key(key);
        if model.is_none() && key.type_id == 0x29a5_d1ec {
            let alt = PersistResourceKey { type_id: 0x5ad0_e817, group_id: key.group_id, instance_id: key.instance_id };
            model = animated_model_from_key(&alt);
        }
        if let Some(nm) = &model {
            let mi = nm.as_model_instance().expect("cIS3DModelInstanceAnimated::AsModelInstance");
            let owner = this.as_occupant().map(av_iface::occupant_handle);
            mi.set_owner(owner.as_ref());
            mi.set_properties(1);
            let (mut zoom, mut rotation) = (0, 0);
            ctx().view_utility_statics().get_zoom_and_rotation(&mut zoom, &mut rotation);
            nm.set_zoom_and_rotation(zoom, rotation);
            self.position_model_instance(&**nm);
            match found {
                Some(i) => {
                    let old = self.models.borrow_mut().remove(i);
                    let old_mi = old.as_model_instance();
                    let mut proc_ = self.model_processor.borrow_mut();
                    let holds = match (&proc_.model, &old_mi) {
                        (Some(a), Some(b)) => std::ptr::addr_eq(Rc::as_ptr(a), Rc::as_ptr(b)),
                        _ => false,
                    };
                    if holds {
                        proc_.set_model(None);
                    }
                    drop(proc_);
                    drop(old_mi);
                    drop(old);
                    self.models.borrow_mut().insert(i, nm.clone());
                }
                None => self.models.borrow_mut().push(nm.clone()),
            }
            self.model_keys.borrow_mut()[index] = *key;
        }
        if flags & 2 != 0 {
            this.place_in_renderer(true);
        }
        if had_effects_model && let Some(first) = first_mi() {
            self.reg_effects.borrow_mut().set_model(Some(&first));
        }
        this.init_lighting();
    }

    /// Adds a resource key. The first key with an instance becomes the primary key, and the key is appended to the key list. If the automaton is not yet initialized, returns true. Otherwise returns whether `add_model_instance` produced a model.
    pub fn add_model_resource_key(&self, this: &dyn AutomatonClass, key: &PersistResourceKey) -> bool {
        if key.instance_id != 0 && self.rd(|s| s.first_model_key).instance_id == 0 {
            self.put_first_model_key(*key);
            self.put_model_instance_id(key.instance_id);
        }
        self.model_keys.borrow_mut().push(*key);
        let occ = this.as_occupant().expect("cSC4Automaton::AsOccupant");
        if !occ.is_initialized() {
            return true;
        }
        self.add_model_instance(this, key).is_some()
    }

    /// Looks up an animation offset by name. Reads the automata-groups property from the holder; if absent, returns 0. Then, from the city's automata script system, the first group whose anim-offset names include `name` gives its offset. Otherwise 0.
    pub fn get_anim_offset_by_name(&self, name: &EngineString) -> u32 {
        let h = self.occ.as_property_holder().expect("cSC4Automaton +0x18 property holder");
        let Some(p) = h.get_property(PROP_AUTOMATA_GROUPS) else { return 0 };
        let city = ctx().city();
        let scripts = city.get_automata_script_system().expect("cISC4City::GetAutomataScriptSystem");
        let var = p.get_property_value();
        let data = var.uint32_values();
        let mut i = 0u32;
        if var.get_count() == 0 {
            return 0;
        }
        loop {
            let id = data[i as usize];
            if let Some(g) = scripts.get_automata_group_by_id(id) {
                let mut out = 0u32;
                if g.get_anim_offset(name, &mut out) {
                    return out;
                }
            }
            i += 1;
            if i >= var.get_count() {
                return 0;
            }
        }
    }

    /// Removes a controller. Null does nothing. If the top state uses it, that state is popped. Every other state using it is removed, with the controller released and the state deleted. The controller slot is cleared if it holds it. Returns true.
    pub fn handle_remove_controller(
        this: &dyn AutomatonClass,
        c: Option<&Rc<dyn AutomataControllerInterface>>,
    ) -> bool {
        let Some(c) = c else { return true };
        let is_c = |s: &Rc<RefCell<tAutomataState>>| {
            s.borrow().base().controller.as_ref().is_some_and(|x| std::ptr::addr_eq(Rc::as_ptr(x), Rc::as_ptr(c)))
        };
        while let Some(s) = this.get_state() {
            if !is_c(&s) {
                break;
            }
            this.pop_state();
        }
        let me = this.automaton();
        loop {
            let pos = me.state_stack.borrow().iter().position(&is_c);
            let Some(i) = pos else { break };
            let s = me.state_stack.borrow_mut().remove(i);
            let ctl = s.borrow_mut().base_mut().controller.take();
            drop(ctl);
            drop(s);
        }
        let held = me.controller.borrow().as_ref().is_some_and(|x| std::ptr::addr_eq(Rc::as_ptr(x), Rc::as_ptr(c)));
        if held {
            let old = me.controller.borrow_mut().take();
            drop(old);
        }
        true
    }

    /// Unregisters from the game data registry: marks the automaton as an occupant (result unused), then removes its child entry from the registry when the framework service exists.
    pub fn unregister_in_game_data_registry(this: &dyn AutomatonClass) {
        let occ = this.as_occupant().map(|o| o as Rc<dyn Object>);
        gdr_context_unregister(gdr_context_of(occ.as_ref()));
        let Some(gdr) = automaton_gdr_service() else { return };
        let me = this.me_automaton().map(|a| a as Rc<dyn Object>);
        gdr.remove_child_entry(me.as_ref());
    }

    /// Pushes a state. The id is the first parameter as uint32. The time is the second parameter in seconds times 1000 when there are two or more parameters, otherwise -1. Returns true.
    pub fn s_push_state(
        entry_data: *mut std::ffi::c_void,
        input: &dyn av_iface::CommandParameterSetInterface,
        _out: &dyn av_iface::CommandParameterSetInterface,
        gdr: &dyn av_iface::GameDataRegistryInterface,
    ) -> bool {
        if let Some(a) = gdr_automaton(entry_data, gdr) {
            let id = input.index(0).expect("cIGZCommandParameterSet[0]").get_val_uint32_2();
            let time = if input.get_parameter_count() >= 2 {
                input.index(1).expect("cIGZCommandParameterSet[1]").get_val_float32_2() * 1000.0
            } else {
                -1.0
            };
            a.push_state(id, None, time, false, 0, 0, None);
        }
        true
    }

    /// Handles a player-drive command press or release. Returns false when there is no drive state. Pressed: a negative stored value becomes 0, then event 14 is sent. Released: if the stored value is non-negative, event 15 is sent first, then the value becomes -1. Returns true. NaN sends neither.
    pub fn handle_player_drive_command(
        this: &dyn AutomatonClass,
        cmd: av_iface::Automaton_ePlayerDriveCommand,
        pressed: bool,
    ) -> bool {
        let Some(s) = this.find_state(16) else { return false };
        let i = cmd.0 as usize;
        let get = |s: &Rc<RefCell<tAutomataState>>| {
            s.borrow()
                .as_state::<AutomataStatePlayerDrive>()
                .expect("state 16 = tAutomataStatePlayerDrive")
                .command_press_times[i]
        };
        let set = |s: &Rc<RefCell<tAutomataState>>, v: f32| {
            s.borrow_mut()
                .as_state_mut::<AutomataStatePlayerDrive>()
                .expect("state 16 = tAutomataStatePlayerDrive")
                .command_press_times[i] = v;
        };
        let (value, event) = Self::player_drive_command_step(get(&s), pressed);
        if pressed {
            if let Some(v) = value {
                set(&s, v);
            }
            if let Some(e) = event {
                this.send_callback_msg(e, cmd.0);
            }
            return true;
        }
        if let Some(e) = event {
            this.send_callback_msg(e, cmd.0);
        }
        if let Some(v) = value {
            set(&s, v);
        }
        true
    }

    /// Decides the new stored value (None means unchanged) and the event (14 pressed, 15 released) for a command. Pressed writes the value before sending the event; released sends the event before writing the value.
    pub fn player_drive_command_step(v: f32, pressed: bool) -> (Option<f32>, Option<u32>) {
        if pressed {
            if v < 0.0 { (Some(0.0), Some(14)) } else { (None, None) }
        } else {
            (Some(-1.0), if v >= 0.0 { Some(15) } else { None })
        }
    }

    /// Sets speed from a behavior template. Starts from the stored speed. If the template's first two rate values are both positive, the speed becomes a random value in that range (exact when equal), times 1/3600. If the template's factor pair differs (unordered too), speed is multiplied by a random value in that range, rounded to float. Otherwise it is multiplied by the first factor. Applies the result with `SetSpeed`, using the template's final value as the second argument.
    pub fn set_speed_from_behavior_template(&self, this: &dyn AutomatonClass, t: &tBehaviorTemplate) {
        let speed = Self::speed_from_behavior_template(self.rd(|s| s.default_speed), t);
        this.set_speed(speed, t.float_58);
    }

    /// The speed passed to `SetSpeed`, computed from the stored speed and the template, with random draws as above.
    pub fn speed_from_behavior_template(fb4: f32, t: &tBehaviorTemplate) -> f32 {
        let mut speed = fb4;
        if t.value_50 > 0 && t.value_54 > 0 {
            let n = if t.value_50 == t.value_54 {
                t.value_50
            } else {
                with_s_random(|r| r.random_sint32_range_uniform(t.value_50, t.value_54))
            };
            speed = mulss(n.to_f32_lossy(), K_PER_HOUR);
        }
        if t.float_48 == t.float_4c {
            speed = mulss(speed, t.float_48);
        } else {
            let r = with_s_random(|r| r.random_double_range_uniform(f64::from(t.float_48), f64::from(t.float_4c)));
            speed = (f64::from(speed) * r).to_f32_lossy();
        }
        speed
    }

    /// Handles the automaton reaching its route destination: sets flags 4 and 32 and fires event 5. Unless flag `0x100_0000` is set, it then removes the automaton with `Remove(false)`.
    pub fn handle_reached_route_destination(this: &dyn AutomatonClass) {
        this.set_automata_flag(4, true);
        this.set_automata_flag(32, true);
        this.send_callback_msg(5, 0);
        if !this.check_automata_flag(0x100_0000) {
            this.remove(false);
        }
    }

    /// Removes the automaton: sets flags 1 and `0x1000_0000`.
    /// Not immediate: fires event 2, fades opacity to 0 over a tuning parameter, stops the registered effects with transition 1 and clears their model.
    /// Immediate: sets opacity to 0 at once and stops the effects with transition 0.
    pub fn remove(&self, this: &dyn AutomatonClass, immediate: bool) {
        this.set_automata_flag(1, true);
        this.set_automata_flag(0x1000_0000, true);
        if !immediate {
            this.send_callback_msg(2, 0);
            let fade = with_tuning_params(|tp| tp.floats_120[5]);
            self.set_opacity(0.0, fade);
            let mut e = self.reg_effects.borrow_mut();
            e.stop_all_effects(VisualEffectTransitionType(1));
            e.set_model(None);
            return;
        }
        self.set_opacity(0.0, 0.0);
        self.reg_effects.borrow_mut().stop_all_effects(VisualEffectTransitionType(0));
    }

    /// Gets the first model's transform. Returns false when there are no models.
    pub fn get_transform(&self, out: &mut Transform) -> bool {
        let first = self.models.borrow().first().cloned();
        let Some(m) = first else { return false };
        m.get_transform(out);
        true
    }

    /// Sets every model's transform to `t`. Returns true when there are models.
    pub fn set_transform(&self, t: &Transform) -> bool {
        let models = self.models_snapshot();
        for m in models.iter() {
            m.set_transform(t);
        }
        !self.models.borrow().is_empty()
    }

    /// Plays an animation from a key. If the key has an instance, it replaces the first model. Returns true.
    pub fn play_anim(&self, this: &dyn AutomatonClass, key: &PersistResourceKey) -> bool {
        if key.instance_id == 0 {
            return true;
        }
        let first = self.models.borrow().first().cloned();
        if let Some(m) = first {
            self.replace_model_instance(this, Some(&m), key);
        }
        true
    }

    /// Moves the instance by the offset to replace the first model. Returns true, even without a key or models.
    pub fn play_anim_by_id(&self, this: &dyn AutomatonClass, offset: u32) -> bool {
        let mut key = self.rd(|s| s.first_model_key);
        if key.instance_id == 0 {
            return true;
        }
        let first = self.models.borrow().first().cloned();
        let Some(m) = first else { return true };
        key.instance_id = key.instance_id.wrapping_add(offset);
        self.replace_model_instance(this, Some(&m), &key);
        true
    }

    /// Looks up the animation offset for the name and plays it by offset.
    pub fn play_anim_by_name(this: &dyn AutomatonClass, name: &EngineString) -> bool {
        let offset = this.get_anim_offset_by_name(name);
        this.play_anim_by_id(offset)
    }

    /// Pushes an attach-anim state with no target and the given time, passing the float through unchanged. The state records the loop flag, the play mode and the model that `AddModelInstance` loads. A model gets the play mode and is made fully opaque with `SetOpacity(true, 0)`. Returns true.
    pub fn attach_anim(
        &self,
        this: &dyn AutomatonClass,
        key: &PersistResourceKey,
        mode: av_iface::AnimInfo_ePlayMode,
        looping: bool,
        time: f32,
    ) -> bool {
        if !this.push_state(19, None, time, false, 0, 0, None) {
            return false;
        }
        let s = this.get_state().expect("PushState(19) leaves the state on top");
        {
            let mut b = s.borrow_mut();
            let st = b.as_state_mut::<AutomataStateAttachAnim>().expect("state 19 = tAutomataStateAttachAnim");
            st.flag = looping;
            st.play_mode = mode.0.trunc::<u16>();
        }
        let m = self.add_model_instance(this, key);
        {
            let mut b = s.borrow_mut();
            let st = b.as_state_mut::<AutomataStateAttachAnim>().expect("state 19 = tAutomataStateAttachAnim");
            st.model = m.clone();
        }
        let Some(m) = m else { return false };
        m.set_play_mode(mode.0.cast_signed());
        m.set_opacity(true, 0.0);
        true
    }

    /// Adds a non-null target to the callback list if it is not already there, and retains it (increases its reference count).
    pub fn add_callback(&self, t: Option<&Rc<dyn av_iface::MessageTarget2Interface>>) {
        let Some(t) = t else { return };
        if self.callbacks.borrow().iter().any(|c| c.as_ref().is_some_and(|c| same_target(&**c, &**t))) {
            return;
        }
        self.callbacks.borrow_mut().push(Some(t.clone()));
    }

    /// Removes the first callback entry matching the pointer and releases it.
    pub fn remove_callback(&self, t: Option<&Rc<dyn av_iface::MessageTarget2Interface>>) {
        let removed = {
            let mut l = self.callbacks.borrow_mut();
            let pos = l.iter().position(|c| match (c, t) {
                (Some(c), Some(t)) => same_target(&**c, &**t),
                (None, None) => true,
                _ => false,
            });
            pos.map(|i| l.remove(i))
        };
        drop(removed);
    }

    /// Returns the behavior value stored on the top state, or 0 when the state stack is empty.
    pub fn get_behavior(&self) -> u32 {
        self.state_stack.borrow().last().map_or(0, |s| s.borrow().base().qword_8.trunc::<u32>())
    }

    /// Exits the current state, clears the state stack, then pushes the new behavior.
    pub fn set_behavior(
        this: &dyn AutomatonClass,
        t: Option<&tBehaviorTemplate>,
        c: Option<&Rc<dyn AutomataControllerInterface>>,
    ) -> bool {
        let s = this.get_state();
        this.handle_exit_state(s.as_ref());
        this.clear_state_stack();
        this.push_behavior(t, c)
    }

    /// Calls `Remove(false)` on the entry's automaton, fading it out. Returns true.
    pub fn s_fade_out(
        entry_data: *mut std::ffi::c_void,
        _input: &dyn av_iface::CommandParameterSetInterface,
        _out: &dyn av_iface::CommandParameterSetInterface,
        gdr: &dyn av_iface::GameDataRegistryInterface,
    ) -> bool {
        if let Some(a) = gdr_automaton(entry_data, gdr) {
            a.remove(false);
        }
        true
    }

    /// Calls `Remove(true)` on the entry's automaton. Returns true.
    pub fn s_remove(
        entry_data: *mut std::ffi::c_void,
        _input: &dyn av_iface::CommandParameterSetInterface,
        _out: &dyn av_iface::CommandParameterSetInterface,
        gdr: &dyn av_iface::GameDataRegistryInterface,
    ) -> bool {
        if let Some(a) = gdr_automaton(entry_data, gdr) {
            a.remove(true);
        }
        true
    }
}

// Behaviors, sound effects, debug text, active sound and named effects of the automaton. The state reader is [`AutomataStateBase::read`].

/// The sound system as the automata use it: posts an event id with four data values. The av_win `SndSysInterface` only exposes UI operations, hence this trait as a seam.
pub trait AutomatonSndSys {
    fn post_event(&self, id: u32, d1: u32, d2: u32, d3: u32, d4: u32);
}

thread_local! {
    static VIEW_UTILITIES_ZOOM: Cell<Option<u32>> = const { Cell::new(None) };
}

/// Returns the app's sound system, from `av_win::services::ss`.
pub fn automaton_snd_sys() -> Option<Rc<dyn AutomatonSndSys>> {
    av_win::services::ss().map(|s| Rc::new(RzSsFace(s)) as Rc<dyn AutomatonSndSys>)
}

/// `SS()` (the real SndSysInterface) as [`AutomatonSndSys`].
struct RzSsFace(Rc<dyn av_win::services::SndSysInterface>);

impl AutomatonSndSys for RzSsFace {
    fn post_event(&self, id: u32, d1: u32, d2: u32, d3: u32, d4: u32) {
        self.0.post_event_data(id, d1, d2, d3, d4);
    }
}

/// The zoom of the view utilities, a u32. `ViewUtilityStatics` has no accessor for it:
/// the owner of the view utilities publishes it with `set_view_utilities_zoom`.
fn view_utilities_zoom() -> u32 {
    VIEW_UTILITIES_ZOOM.with(std::cell::Cell::get).unwrap_or_else(|| ctx().view_utilities().zoom().cast_unsigned())
}

/// Publishes the zoom of the view utilities for `UpdateActiveSound`.
pub fn set_view_utilities_zoom(v: Option<u32>) {
    VIEW_UTILITIES_ZOOM.with(|z| z.set(v));
}

/// Message type used to start a sound effect.
pub const MSG_AUTOMATON_START_SFX: u32 = (-1976017448i32).cast_unsigned();
/// Message type used to stop a sound effect.
pub const MSG_AUTOMATON_STOP_SFX: u32 = (-1439078048i32).cast_unsigned();
/// Sound event ids posted by the active-sound update: start, stop and position.
pub const SND_EVENT_ACTIVE_SOUND_STOP: u32 = 0x6a45_1908;
pub const SND_EVENT_ACTIVE_SOUND_START: u32 = 0xea45_1903;
pub const SND_EVENT_ACTIVE_SOUND_POSITION: u32 = 0xca45_190f;
/// The active sounds property that `EnableActiveSound` reads.
pub const PROP_ACTIVE_SOUNDS: u32 = 0x6c04_4bb5;
/// Sentinel value (-1, -2, -3) marking an uninitialised 3D vector, set up at startup.
pub const K_UNINIT_3D_VECTOR: [f32; 3] = [-1.0, -2.0, -3.0];
/// Salt `XORed` into the seed of the automata random generator.
pub const RANDOM_SEED_XOR: u32 = 0x4c09_c170;

/// The debug flags and their texts, in reporting order.
const DEBUG_FLAG_TEXTS: [(u32, &str); 18] = [
    (1, " (remove)"),
    (2, " (self control)"),
    (4, " (reached dest)"),
    (8, " (collide)"),
    (16, " (stop light)"),
    (32, " (stopped)"),
    (64, " (special route)"),
    (128, " (Emergency!)"),
    (256, " (idle)"),
    (512, " (repathing)"),
    (1024, " (teleporting)"),
    (2048, " (ignore lights)"),
    (4096, " (ignore speed limit)"),
    (8192, " (ignore paths)"),
    (16384, " (ignore attractors)"),
    (131072, " (ignore roads)"),
    (4194304, " (avoid lots)"),
    (8388608, " (avoid roads)"),
];

/// Resizes the vector to the property's value count, fills it with the values, and returns true.
fn prop_u32s(h: &dyn PropertyHolderInterface, id: u32, out: &mut Vec<u32>) -> bool {
    let Some(p) = h.get_property(id) else { return false };
    let var = p.get_property_value();
    let n = var.get_count() as usize;
    *out = var.uint32_values();
    out.resize(n, 0);
    true
}

use framework::cast::*;
use framework::x86::cvttss2si64;

/// Static initialisation for this file: copies the 3D constants (consts in this port), sets the camera velocity and follow-position statics to zero, sets the tuning parameters to defaults, sets the player drive view to null, and sets the default behavior template, the time reference date and [`K_UNINIT_3D_VECTOR`]. `sRandom` is seeded from local time as a program-start generator (seconds since Julian day 0), `XORed` with 0x4c09c170. When the date's Julian day is 0, the seed is just the salt.
pub fn global_sub_i_automata() {
    with_tuning_params(|p| *p = AutomataTuningParams::default());
    set_sp_player_drive_view(None);
    set_cam_velocity([0.0; 3]);
    set_cam_follow_last_position([0.0; 3]);
    RANDOM.with(|r| *r.borrow_mut() = framework::random::RandomSuper::new(s_random_static_seed()));
}

impl Automaton {
    /// Collision hook that always returns true.
    pub fn handle_collision(&self, _other: Option<&Rc<dyn AutomatonInterface>>, _at: &Vector3) -> bool {
        true
    }

    /// Does nothing.
    pub fn set_call_number(&self, _n: u16) {}

    /// Does nothing.
    pub fn return_to_source_occupant(&self) {}

    /// Returns the leader without taking an extra reference.
    pub fn get_leader(&self) -> Option<Rc<dyn AutomatonInterface>> {
        self.leader.borrow().clone()
    }

    /// Sets the desired value of the speed tween.
    pub fn set_speed(&self, x: f32, d: f32) {
        let mut t = self.rd(|s| s.speed_tween);
        tween_set_desired(&mut t, x, d);
        self.put_speed_tween(t);
    }

    /// Reports whether the disabled automata flag is set.
    pub fn get_disabled(this: &dyn AutomatonClass) -> bool {
        this.check_automata_flag(0x0800_0000)
    }

    /// Sets or clears the marked-for-remove automata flag.
    pub fn set_marked_for_remove(this: &dyn AutomatonClass, b: bool) {
        this.set_automata_flag(1, b);
    }

    /// Returns false for a null argument. Otherwise picks a random sound id from the template's SFX list when it is non-empty, and a random animation name. It looks up that animation's offset by name, then pushes a state with the controller, the timeout in milliseconds, the offset, the sound id and the template. Returns that push's result.
    pub fn push_behavior(
        this: &dyn AutomatonClass,
        t: Option<&tBehaviorTemplate>,
        c: Option<&Rc<dyn AutomataControllerInterface>>,
    ) -> bool {
        let Some(t) = t else { return false };
        let mut sfx = 0u32;
        if !t.buffer.is_empty() {
            let i = with_s_random(|r| r.random_uint32_uniform((t.buffer.len() >> 2).trunc::<u32>())) as usize;
            sfx = u32::from_le_bytes(t.buffer[i * 4..i * 4 + 4].try_into().expect("u32"));
        }
        let mut anim = 0u32;
        if !t.names.is_empty() {
            let i = with_s_random(|r| r.random_uint32_uniform(t.names.len().trunc::<u32>())) as usize;
            anim = this.get_anim_offset_by_name(&EngineString::from_str(&t.names[i]));
        }
        this.push_state(t.qword_0.trunc::<u32>(), c, t.get_timeout_milliseconds(), t.byte_44 != 0, anim, sfx, Some(t))
    }

    /// The message of StartSFX/StopSFX: a standard message with the type, its occupant set to
    /// `AsOccupant()`, data 1 set to the sound, data 2 set to `sfx_instance_id`, posted through
    /// the message service with flag 0.
    fn post_sfx_message(&self, this: &dyn AutomatonClass, msg_type: u32, sound: u32) {
        let occupant = this.as_occupant();
        let instance = self.rd(|s| s.sfx_instance_id);
        // 0x8a385dd8 (start) and 0xaa396960 (stop) share the layout.
        let mr = if msg_type == MSG_AUTOMATON_STOP_SFX {
            framework::message2::make::<msg::AutomatonStop>(&msg::AutomatonStop { occupant, sound, data2: instance })
        } else {
            framework::message2::make::<msg::AutomatonSound>(&msg::AutomatonSound { occupant, sound, data2: instance })
        };
        ms2().expect("SL::spMS2").message_post(&mr, false);
    }

    /// Returns false for sound id 0. Otherwise assigns a new sound instance id from the static generator, sends the start-SFX message, and returns true. This port does not call the sound-manager getter first, since the id generator is static.
    pub fn start_sfx(&self, this: &dyn AutomatonClass, sound: u32) -> bool {
        if sound == 0 {
            return false;
        }
        self.put_sfx_instance_id(av_audio::audio_sound_manager::AudioSoundManager::generate_new_instance_id());
        self.post_sfx_message(this, MSG_AUTOMATON_START_SFX, sound);
        true
    }

    /// Does nothing when the sound instance id is 0. Otherwise sends the stop-SFX message. Returns true either way, and the instance id is kept.
    pub fn stop_sfx(&self, this: &dyn AutomatonClass, sound: u32) -> bool {
        if self.rd(|s| s.sfx_instance_id) == 0 {
            return true;
        }
        self.post_sfx_message(this, MSG_AUTOMATON_STOP_SFX, sound);
        true
    }

    /// Returns the names of the set debug flags, in table order. Appends [ON LOT] when the lot manager has a lot on the cell under the automaton's position, with x and z divided by 16 and rounded down, inside the city's cell count bounds. Returns a new string, not a shared static buffer.
    pub fn get_debug_flags_text(&self, this: &dyn AutomatonClass) -> EngineString {
        let mut s = EngineString::new();
        for (flag, text) in DEBUG_FLAG_TEXTS {
            if this.check_automata_flag(flag) {
                s.append(text);
            }
        }
        let Some(lm) = ctx().try_lot_manager() else { return s };
        let p = self.position.get();
        let x = cell_floor(p.x * 0.0625f32);
        let z = cell_floor(0.0625f32 * p.z);
        if (z | x) < 0 {
            return s;
        }
        let city = ctx().city();
        if x >= city.cell_count_x() {
            return s;
        }
        if z >= city.cell_count_z() {
            return s;
        }
        if lm.get_lot(x, z, false).is_some() {
            s.append(" [ON LOT]");
        }
        s
    }

    /// Returns the debug text State: followed by the current behavior value and two spaces, as a new string.
    pub fn get_debug_extra_text(this: &dyn AutomatonClass) -> EngineString {
        EngineString::from_str(&format!("State: {}  ", this.get_behavior().cast_signed()))
    }

    /// When switching from off to on, clears the active sound list and refills it from the active-sounds property of the occupant's property holder. Then stores the flag.
    pub fn enable_active_sound(&self, on: bool) {
        if self.rd(|s| s.active_sound_enabled) == 0 && on {
            self.active_sounds.borrow_mut().clear();
            if let Some(h) = self.occ.as_property_holder() {
                prop_u32s(&*h, PROP_ACTIVE_SOUNDS, &mut self.active_sounds.borrow_mut());
            }
        }
        self.put_active_sound_enabled(u8::from(on));
    }

    /// Does nothing without a sound system or sounds. Advances the timer by dt. Once past 100, it wraps to 0 and picks the sound for the current zoom level, capped at the last one, or none when disabled or in driving mode. A playing sound that differs from the chosen one is stopped and cleared. A new sound gets a fresh instance id and is started with the position. The position is then posted as integers, truncated toward zero. The sound system is looked up again before each event is posted.
    pub fn update_active_sound(&self, this: &dyn AutomatonClass, dt: f32) {
        let Some(ss) = automaton_snd_sys() else { return };
        let n = self.active_sounds.borrow().len().trunc::<u32>();
        if n == 0 {
            return;
        }
        let t = addss(dt, self.rd(|s| s.active_sound_timer));
        self.put_active_sound_timer(t);
        if !(t > 100.0f32) {
            return;
        }
        self.put_active_sound_timer(0.0);
        let zoom = view_utilities_zoom();
        let idx = if zoom < n { zoom } else { n - 1 };
        let mut sound = 0u32;
        if self.rd(|s| s.active_sound_enabled) != 0 {
            let driving = ctx().vehicle_manager().is_driving_mode();
            if !driving {
                sound = self.active_sounds.borrow()[idx as usize];
            }
        }
        let mut start = true;
        if self.rd(|s| s.active_sound_handle) != 0 {
            if sound == self.rd(|s| s.active_sound_id) {
                start = false;
            } else {
                ss.post_event(SND_EVENT_ACTIVE_SOUND_STOP, self.rd(|s| s.active_sound_handle).cast_unsigned(), 0, 0, 0);
                self.put_active_sound_handle(0);
                self.put_active_sound_id(0);
            }
        }
        if start {
            if sound == 0 {
                return;
            }
            let id = av_audio::audio_sound_manager::AudioSoundManager::generate_new_instance_id();
            self.put_active_sound_handle(id.cast_signed());
            self.put_active_sound_id(sound);
            ss.post_event(
                SND_EVENT_ACTIVE_SOUND_START,
                self.rd(|s| s.active_sound_id),
                self.rd(|s| s.active_sound_handle).cast_unsigned(),
                0,
                0,
            );
            if self.rd(|s| s.active_sound_handle) == 0 {
                return;
            }
        }
        let mut p = [SCENE_K_ZERO; 3];
        this.get_position(&mut p);
        ss.post_event(
            SND_EVENT_ACTIVE_SOUND_POSITION,
            self.rd(|s| s.active_sound_handle).cast_unsigned(),
            cvttss2si64(p[0]).trunc::<u32>(),
            cvttss2si64(p[1]).trunc::<u32>(),
            cvttss2si64(p[2]).trunc::<u32>(),
        );
    }

    /// Stops the named effects in the model effects registry. The result is that of updating effects.
    pub fn stop_named_effects(
        &self,
        this: &dyn AutomatonClass,
        name: &EngineString,
        t: VisualEffectTransitionType,
    ) -> bool {
        self.reg_effects.borrow_mut().stop_named_effects(name, t);
        this.update_effects()
    }

    /// Starts the named effects in the model effects registry and returns its result.
    pub fn start_named_effects(&self, name: &EngineString, t: VisualEffectTransitionType, create: bool) -> bool {
        self.reg_effects.borrow_mut().start_named_effects(name, t, create)
    }
}

/// Cheat-code ids and their strings, registered at static init and unregistered at shutdown, in order: draw automata paths, hide automata paths, player drive, no CSI, and ghost models.
pub const AUTOMATA_CHEAT_CODES: [(u32, &str); 5] = [
    ((-377_500_728i32).cast_unsigned(), "DrawPaths"),
    ((-377_500_727i32).cast_unsigned(), "HidePaths"),
    (191_940_973, "udriveit"),
    (1_806_914_759, "NoCSI"),
    ((-867_726_471i32).cast_unsigned(), "Casper"),
];

/// The message-target interface of this manager, which init and shutdown pass to the command manager. It is obtained by querying the derived manager's own handle for the message-target interface.
fn manager_message_target(this: &dyn AutomataManagerInterface) -> Rc<dyn av_win::rz::MessageTarget> {
    this.self_message_target().expect("cSC4AutomataManager +0x8 cIGZMessageTarget")
}

impl AutomataManager {
    /// On the first instance, if debug functionality is enabled, registers the five automata cheat codes with the command manager and then reads the tuning parameters. Every call increments the instance count. Returns true.
    pub fn static_init(&self) -> bool {
        if STATIC_INSTANCE_COUNT.with(std::cell::Cell::get) == 0 {
            if ctx().try_ccm().is_some() && ctx().sc4().get_debug_functionality_enabled() {
                // Registers each of the five cheat codes with the cheat code manager.
                let ccm = ctx().ccm();
                for (id, code) in AUTOMATA_CHEAT_CODES {
                    ccm.register_cheat_code(id, code);
                }
            }
            read_tuning_parameters();
        }
        STATIC_INSTANCE_COUNT.with(|c| c.set(c.get().wrapping_add(1)));
        true
    }
}

impl AutomataManager {
    pub fn get_gzclsid(&self) -> u32 {
        0x498f9cb5
    }

    /// Collects into `out` the automata of the group that are not marked for removal, whose occupant belongs to the group, and that are not already in `out`, each taking a new reference. Searches the group's tracked set in its node order when the group is tracked, otherwise the full automaton list.
    /// Returns whether `out` is non-empty.
    pub fn get_instances_of_group(&self, group: u32, out: &mut AutomatonSet) -> bool {
        let tracked: Option<Vec<Rc<dyn AutomatonInterface>>> =
            self.tracked_groups.borrow().get(&group).map(|s| s.iter().map(|k| k.0.clone()).collect());
        let list = match tracked {
            Some(v) => v,
            None => self.automata.borrow().clone(),
        };
        for a in list {
            if a.check_automata_flag(1) {
                continue;
            }
            let occ = a.as_occupant().expect("cISC4Automaton::AsOccupant");
            if !occ.is_occupant_group(group) {
                continue;
            }
            let key = ByAddress(a.clone());
            if !out.contains(&key) {
                out.insert(key);
            }
        }
        !out.is_empty()
    }

    /// Releases every automaton in the set, then clears the set, dropping its references.
    pub fn release_automaton_set(&self, set: &mut AutomatonSet) {
        set.clear();
    }
}

impl Automaton {
    /// Always returns 0.
    pub fn get_call_number(&self) -> u16 {
        0
    }

    /// Returns the dispatch info ID.
    pub fn get_dispatch_info_id(&self) -> u32 {
        self.rd(|s| s.dispatch_info_id)
    }

    /// Sets the dispatch info ID.
    pub fn set_dispatch_info_id(&self, id: u32) {
        self.put_dispatch_info_id(id);
    }

    /// Sets the priority.
    pub fn set_priority(&self, p: u8) {
        self.put_priority(p);
    }

    /// Returns this automaton as its own driving automaton.
    pub fn find_driving_automaton(this: &dyn AutomatonClass) -> Option<Rc<dyn AutomatonInterface>> {
        this.me_automaton()
    }

    /// Toggles the named effects, then updates the effects.
    pub fn toggle_named_effects(
        &self,
        this: &dyn AutomatonClass,
        name: &EngineString,
        t: VisualEffectTransitionType,
        create: bool,
    ) -> bool {
        self.reg_effects.borrow_mut().toggle_named_effects(name, t, create);
        this.update_effects()
    }

    /// Returns whether the automaton is marked for removal.
    pub fn get_marked_for_remove(this: &dyn AutomatonClass) -> bool {
        this.check_automata_flag(1)
    }

    /// Returns false unless the message is of the expected type with data value 2 or 3; from then on returns true. If the current state is a chase state whose target is the message's sender, the target is cleared and released and the state is popped (a null target matching a null sender also pops).
    /// Callback messages carry the address of the sender's `Rc` value, which is compared with the target's `Rc::as_ptr`.
    pub fn do_message(&self, this: &dyn AutomatonClass, msg: &framework::message2::MessageRef) -> bool {
        if msg.get_type() != <msg::AutomatonCallback as MessageId>::ID {
            return false;
        }
        if msg.get_data(2) & !1 != 2 {
            return false;
        }
        let Some(s) = this.find_state(0x34) else { return true };
        let void1 =
            <msg::AutomatonCallback as MessageId>::take(msg::AsMessage2::as_message2(msg)).unwrap().automaton_ptr;
        let released = {
            let mut st = s.borrow_mut();
            let chase = st.as_state_mut::<AutomataStateChase>().expect("state 0x34 is a tAutomataStateChase");
            let target = chase.target.as_ref().map_or(0, |t| Rc::as_ptr(t).cast::<()>() as u64);
            if target != void1 {
                return true;
            }
            chase.target.take()
        };
        drop(released);
        this.pop_state();
        true
    }

    /// Sets the leader. Does nothing if it is the same automaton; otherwise takes a reference to the new leader and drops the old one.
    pub fn set_leader(&self, a: Option<&Rc<dyn AutomatonInterface>>) {
        let same = match (self.leader.borrow().as_ref(), a) {
            (Some(x), Some(y)) => Rc::ptr_eq(x, y),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let old = self.leader.replace(a.cloned());
        drop(old);
    }

    /// Writes the position into `out`.
    pub fn get_position(&self, out: &mut [f32; 3]) {
        let p = self.position.get();
        *out = [p.x, p.y, p.z];
    }

    /// With both placement flags set, moves to the position without a direction; otherwise stores the position and updates every model's position.
    pub fn set_position(&self, this: &dyn AutomatonClass, p: &[f32; 3]) {
        if self.occ.get_flags() & 3 == 3 {
            this.move_to(Some(p), None);
            return;
        }
        self.position.set(Vector3 { x: p[0], y: p[1], z: p[2] });
        let models = self.models_snapshot();
        let pos = self.position.get();
        for m in models.iter() {
            m.set_position(&pos);
        }
    }

    /// Writes the orientation into `out` and returns true.
    pub fn get_orientation(&self, out: &mut [f32; 3]) -> bool {
        let p = self.orientation.get();
        *out = [p.x, p.y, p.z];
        true
    }

    /// Writes the destination into `out`.
    pub fn get_destination(&self, out: &mut [f32; 3]) {
        let p = self.destination.get();
        *out = [p.x, p.y, p.z];
    }

    /// Sets the destination.
    pub fn set_destination(&self, p: &[f32; 3]) {
        self.destination.set(Vector3 { x: p[0], y: p[1], z: p[2] });
    }

    /// Writes the bounding box: the lower corner into `lo` and the upper corner into `hi`.
    pub fn get_bounding_box(&self, lo: &mut [f32; 3], hi: &mut [f32; 3]) {
        let b = self.rd(|s| s.bounding_box);
        *lo = [b[0], b[1], b[2]];
        *hi = [b[3], b[4], b[5]];
    }

    /// Returns the i-th model resource key, or the zero key when `i` is out of range.
    pub fn get_model_resource_key(&self, i: i32) -> PersistResourceKey {
        let keys = self.model_keys.borrow();
        match keys.get(i.cast_unsigned() as usize) {
            Some(k) => PersistResourceKey { type_id: k.type_id, group_id: k.group_id, instance_id: k.instance_id },
            None => PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 },
        }
    }

    /// The first model's world bounds, written into `bounding_box` when placing in the occupant manager
    /// and when finishing a move.
    fn update_world_bounds(&self) {
        let first = self.models.borrow().first().cloned();
        if let Some(m) = first {
            let b = self.rd(|s| s.bounding_box);
            let mut bb =
                BoundingBox { min: Vector3 { x: b[0], y: b[1], z: b[2] }, max: Vector3 { x: b[3], y: b[4], z: b[5] } };
            m.get_world_bounds(&mut bb);
            self.put_bounding_box([bb.min.x, bb.min.y, bb.min.z, bb.max.x, bb.max.y, bb.max.z]);
        }
    }

    /// Adds or removes the automaton from the occupant manager. Returns true if it is already in the requested state, and false when there is no occupant manager.
    /// Placing: sets the bounds from the first model, inserts the occupant (false if refused) and sets the flag. Removing: if it is in the renderer, removes every model from it and clears the renderer flag; then removes the occupant and clears the occupant flag.
    pub fn place_in_occupant_manager(&self, this: &dyn AutomatonClass, place: bool) -> bool {
        let flags = self.occ.get_flags();
        if (flags & 1 != 0) == place {
            return true;
        }
        let Some(om) = ctx().try_occupant_manager() else { return false };
        let occ = this.as_occupant().expect("cSC4Automaton +0x8");
        if flags & 1 == 0 {
            self.update_world_bounds();
            if !om.insert_occupant(Some(&occ), 0) {
                return false;
            }
            occ.set_flag(1);
            return true;
        }
        if flags & 2 != 0 {
            if let Some(r) = renderer() {
                let models = self.models_snapshot();
                for m in models.iter() {
                    r.remove_model(m.as_model_instance().as_ref());
                }
            }
            occ.clear_flag(2);
        }
        om.remove_occupant(Some(&occ), false, 0);
        occ.clear_flag(1);
        true
    }

    /// Adds or removes the automaton from the renderer. Returns true if it is already in the requested state, and false when there is no renderer.
    /// Removing: removes every model from the renderer, clears the renderer flag and returns true. Placing: first moves it into the occupant manager if it is not there (false if that fails); each model is set to the current tween opacity (fully opaque at 1.0) and inserted, stopping at the first refusal (false). Then sets the flag and returns true.
    pub fn place_in_renderer(&self, this: &dyn AutomatonClass, place: bool) -> bool {
        let flags = self.occ.get_flags();
        if (flags & 2 != 0) == place {
            return true;
        }
        let Some(r) = renderer() else { return false };
        let occ = this.as_occupant().expect("cSC4Automaton +0x8");
        if flags & 2 != 0 {
            let models = self.models_snapshot();
            for m in models.iter() {
                r.remove_model(m.as_model_instance().as_ref());
            }
            occ.clear_flag(2);
            return true;
        }
        if flags & 1 == 0 {
            this.place_in_occupant_manager(true);
        }
        if self.occ.get_flags() & 1 == 0 {
            return false;
        }
        let op = tween_value(self.rd(|s| s.opacity_tween));
        let models = self.models_snapshot();
        for m in models.iter() {
            if 1.0 > op {
                m.set_opacity(true, op);
            } else {
                m.set_opacity(false, 1.0);
            }
            if !r.insert_model(m.as_model_instance().as_ref()) {
                return false;
            }
        }
        occ.set_flag(2);
        true
    }

    /// Sets the model instance's transform: rotation aligns its Z axis with the orientation (Y up) and translation is the position.
    pub fn position_model_instance(&self, m: &dyn ModelInstanceAnimatedInterface) {
        let mut t = identity_transform();
        m.get_transform(&mut t);
        let rot = align_z(self.orientation.get());
        let p = self.position.get();
        t.trans_scale[0] = p.x;
        t.trans_scale[1] = p.y;
        t.trans_scale[2] = p.z;
        t.rot = rot;
        t.flags |= 5;
        t.generation = t.generation.wrapping_add(2);
        m.set_transform(&t);
    }

    /// Advances the random walk by `dt` (in seconds). While pausing, the pause timer counts up; once it is negative again, the automaton idles (unless already idle and nearly stopped). When the pause ends, a new random pause length is drawn and the walk animation resumes.
    /// While walking, the walk timer counts down and a pause starts when it reaches zero, with a random length and speed set to zero. Unless the template's walk value is effectively 1e-5, the walk timer is not applied.
    /// When the turn timer runs out, a new heading is drawn at random around the current heading, with a full-turn offset on a random side. The new direction blends that heading with the current direction over `dt`, normalized. The speed is the current speed, or an interpolated value when a tween is active, scaled by the speed modifier and `dt`.
    /// Unless flagged, the step is constrained to the traffic network; with the road-following flag set and not the fixed-height flag, the height is taken from the road altitude. The automaton then moves and updates its attraction unless flagged. Always returns true.
    pub fn do_random_walk_tick(this: &dyn AutomatonClass, dt: f32) -> bool {
        let me = this.automaton();
        let st = this.get_state().expect("GetState (the original does not test)");
        let tp = st.borrow().base().cleared_30;
        let default_t;
        let t: &tBehaviorTemplate = if tp != 0 {
            // SAFETY: the template pointer PushState stored; the templates live in the
            // script system for the whole city.
            unsafe { &*(tp as *const tBehaviorTemplate) }
        } else {
            default_t = tBehaviorTemplate::new();
            &default_t
        };
        let t80 = f32::from_bits(t.qword_80.trunc::<u32>());
        let t84 = f32::from_bits((t.qword_80 >> 32) as u32);
        let walk = |f: &mut dyn FnMut(&mut AutomataStateRandomWalk)| {
            let mut b = st.borrow_mut();
            f(b.as_state_mut::<AutomataStateRandomWalk>().expect("tAutomataStateRandomWalk (state 11)"));
        };
        let get = |f: fn(&AutomataStateRandomWalk) -> f32| {
            let mut v = 0.0;
            walk(&mut |w| v = f(w));
            v
        };
        let step = dt / 1000.0f32;
        let f48 = get(|w| w.pause_timer);
        if 0.0f32 > f48 {
            let n = step + f48;
            walk(&mut |w| w.pause_timer = n);
            if !(n >= 0.0f32) {
                let mut idle = 0u8;
                walk(&mut |w| idle = w.idle_flag);
                if idle != 0 {
                    return true;
                }
                if f32::from_bits(0x3c23_d70a) > this.get_current_speed() {
                    walk(&mut |w| w.idle_flag = 1);
                    this.play_anim_by_name(&EngineString::from_str("idle"));
                }
                return true;
            }
            let r = with_s_random(|r| r.random_double_range_uniform(f64::from(t80), f64::from(t84))).to_f32_lossy();
            walk(&mut |w| w.pause_timer = r);
            this.set_speed_from_behavior_template(t);
            walk(&mut |w| w.idle_flag = 0);
            let anim = st.borrow().base().dword_28;
            this.play_anim_by_id(anim);
            return true;
        }
        let x = t80 + f32::from_bits(0xb727_c5ac);
        let a = if x < 0.0 { -x } else { x };
        if !(f32::from_bits(0x38d1_b717) > a) {
            let n = f48 - step;
            walk(&mut |w| w.pause_timer = n);
            if 0.0f32 >= n {
                let r = with_s_random(|r| r.random_double_range_uniform(f64::from(t.float_88), f64::from(t.float_8c)))
                    .to_f32_lossy();
                walk(&mut |w| w.pause_timer = -r);
                this.set_speed(0.0, t.float_90);
                return true;
            }
        }
        let f44 = get(|w| w.turn_timer) - step;
        walk(&mut |w| w.turn_timer = f44);
        let mut d = [0.0f32; 3];
        if 0.0f32 >= f44 {
            loop {
                let r = with_s_random(|r| r.random_double_range_uniform(f64::from(t.float_68), f64::from(t.float_6c)));
                walk(&mut |w| w.turn_timer = (f64::from(w.turn_timer) + r).to_f32_lossy());
                let (h38, h40) = (get(|w| w.heading.x), get(|w| w.heading.z));
                let ang = framework::x86_libm::atan2f(h40, h38);
                let t70 = f64::from(t.float_70);
                let r = with_s_random(|r| r.random_double_range_uniform(-1e-5f64 - t70, t70 + 1e-5f64)).to_f32_lossy();
                let two_pi = f32::from_bits(0x40c9_0fdb);
                let base = ang + r * two_pi;
                let turn = t.float_74 * two_pi;
                let (sn, cs) = framework::x86_libm::sincosf(base + if r < 0.0 { -turn } else { turn });
                walk(&mut |w| w.heading = Vector3 { x: cs, y: 0.0, z: sn });
                d = [cs, 0.0, sn];
                if !(0.0f32 >= get(|w| w.turn_timer)) {
                    break;
                }
            }
        } else {
            walk(&mut |w| d = [w.heading.x, w.heading.y, w.heading.z]);
        }
        if !this.check_automata_flag(0x4000) {
            let e = me.rd(|s| s.attraction_vector);
            d = [d[0] + e.x, d[1] + e.y, d[2] + e.z];
        }
        let k = dt / 500.0f32;
        let o = me.orientation.get();
        let v = [d[0] * k + o.x, d[1] * k + o.y, k * d[2] + o.z];
        let n = SCENE_K_ONE / (v[2] * v[2] + (v[1] * v[1] + v[0] * v[0])).sqrt();
        let dir = [v[0] * n, v[1] * n, n * v[2]];
        let p = me.position.get();
        let sp = me.rd(|s| s.speed_tween);
        let speed = if sp[2] > 0.0f32 {
            let q = sp[3] / sp[2];
            let m = if 1.0f32 < q { 1.0f32 } else { q };
            let c = if q < 0.0f32 { 0.0f32 } else { m };
            c * (sp[1] - sp[0]) + sp[0]
        } else {
            sp[1]
        };
        let result = [dir[0] * speed, dir[1] * speed, dir[2] * speed];
        let m = this.get_speed_modifier();
        let mut np = Vector3 { x: result[0] * m * dt + p.x, y: result[1] * m * dt + p.y, z: result[2] * m * dt + p.z };
        let net = ctx().city().get_traffic_network().expect("GetTrafficNetwork (the original does not test)");
        if !this.check_automata_flag(0x2_0000) {
            net.constrain_vector_to_network_tile(&p, &mut np, 0xc49);
        } else if !this.check_automata_flag(0x4_0000) {
            np.y = net.get_road_altitude(np.x, np.z);
        }
        this.move_to(Some(&[np.x, np.y, np.z]), Some(&dir));
        if !this.check_automata_flag(0x4000) {
            this.update_attraction();
        }
        true
    }

    /// If models are already loaded, updates opacity, initializes lighting and returns false.
    /// Otherwise, if there are no keys and a default key is set, that key is added. Each key's model is loaded; if one is missing, returns false at once, without updating opacity or lighting.
    /// The first model's bounds set the half-height to the smaller of 32 and half the model's Z extent (a NaN passes).
    /// Every model is set fully transparent, positioned, owned by the occupant, given properties 3, and the view's zoom and rotation. Then each auxiliary-model property value from 1 to 3 loads an auxiliary model, which is released.
    /// Finally updates opacity and initializes lighting; returns true when keys were present.
    pub fn load_models(&self, this: &dyn AutomatonClass) -> bool {
        let mut loaded = false;
        if self.models.borrow().is_empty() {
            if self.model_keys.borrow().is_empty() && self.rd(|s| s.first_model_key).instance_id != 0 {
                let k = self.rd(|s| s.first_model_key);
                self.model_keys.borrow_mut().push(k);
            }
            let keys = self.model_keys.borrow().clone();
            for (i, key) in keys.iter().enumerate() {
                let Some(m) = animated_model_from_key(key) else { return false };
                self.models.borrow_mut().push(m.clone());
                let mi = m.as_model_instance().expect("cIS3DModelInstanceAnimated::AsModelInstance");
                if i == 0 {
                    let mut bb = BoundingBox {
                        min: Vector3 { x: 1.0, y: 1.0, z: 1.0 },
                        max: Vector3 { x: 0.0, y: 0.0, z: 0.0 },
                    };
                    mi.get_bounds(&mut bb);
                    let v = (bb.max.z - bb.min.z) * 0.5f32;
                    let h = if 32.0f32 < v { 32.0f32 } else { v };
                    self.put_radius(h);
                }
                m.set_opacity(true, 0.0);
                self.position_model_instance(&*m);
                let owner = this.as_occupant().map(av_iface::occupant_handle);
                mi.set_owner(owner.as_ref());
                mi.set_properties(3);
                let (mut zoom, mut rotation) = (0, 0);
                ctx().view_utility_statics().get_zoom_and_rotation(&mut zoom, &mut rotation);
                m.set_zoom_and_rotation(zoom, rotation);
            }
            loaded = !keys.is_empty();
            let h =
                self.occ.as_property_holder().expect("cISC4Occupant::AsPropertyHolder (the original does not test)");
            let mut specs = Vec::new();
            if prop_u32s(&*h, 0xcc21_420d, &mut specs) {
                for spec in specs {
                    if spec.wrapping_sub(1) <= 2 {
                        let out = RefCell::new(None);
                        this.load_auxiliary_model(spec, &out);
                        drop(out);
                    }
                }
            }
        }
        this.update_opacity(0.0);
        this.init_lighting();
        loaded
    }

    /// Moves the automaton and/or sets its direction. A direction that is not NaN and not all near zero is normalized and applied to every model's rotation. With no position, finishes the move as not moved, and turned only if the direction changed.
    /// A position containing NaN is checked against the city bounds; if outside, the automaton is removed and the call returns.
    /// Otherwise the position is stored and applied to every model. Unless already marked for removal, with flag 0x400000 the automaton is removed when there is a lot on its cell, and with 0x800000 when there is a network tile there.
    /// Then updates lighting and effects, finishes the move with the moved and turned results, and returns true.
    pub fn move_to(&self, this: &dyn AutomatonClass, pos: Option<&[f32; 3]>, dir: Option<&[f32; 3]>) -> bool {
        let mut turned = false;
        if let Some(d) = dir {
            let (x, y, z) = (d[0], d[1], d[2]);
            let tiny = x.abs() < 1e-5 && y.abs() < 1e-5 && z.abs() < 1e-5;
            if !x.is_nan() && !y.is_nan() && !z.is_nan() && !tiny {
                self.orientation.set(Automaton::normalized_orientation(d));
                let rot = align_z(self.orientation.get());
                let models = self.models_snapshot();
                for m in models.iter() {
                    let mut t = identity_transform();
                    m.get_transform(&mut t);
                    t.rot = rot;
                    t.flags |= 4;
                    t.generation = t.generation.wrapping_add(1);
                    m.set_transform(&t);
                }
                turned = true;
            }
        }
        let Some(p) = pos else {
            if !turned {
                this.finish_move(false, false);
                return true;
            }
            this.update_lighting();
            this.update_effects();
            this.finish_move(false, turned);
            return true;
        };
        if p[0].is_nan() || p[1].is_nan() || p[2].is_nan() {
            let city = ctx().city();
            if 0.0 > p[0] || 0.0 > p[2] || p[0] >= city.size_x() || p[2] >= city.size_z() {
                this.remove(false);
                return true;
            }
        }
        self.position.set(Vector3 { x: p[0], y: p[1], z: p[2] });
        let models = self.models_snapshot();
        for m in models.iter() {
            let mut t = identity_transform();
            m.get_transform(&mut t);
            t.trans_scale[0] = p[0];
            t.trans_scale[1] = p[1];
            t.trans_scale[2] = p[2];
            t.flags |= 1;
            t.generation = t.generation.wrapping_add(1);
            m.set_transform(&t);
        }
        if !this.check_automata_flag(1) && (this.check_automata_flag(0x400000) || this.check_automata_flag(0x800000)) {
            let lm = ctx().lot_manager();
            let net = ctx().city().get_traffic_network();
            let pos = self.position.get();
            let cx = cell_of(mulss(pos.x, 0.0625));
            let cz = cell_of(mulss(0.0625, pos.z));
            if (this.check_automata_flag(0x400000) && lm.get_lot(cx, cz, false).is_some())
                || (this.check_automata_flag(0x800000)
                    && net.expect("cISC4TrafficNetworkMap").safe_get_tile_info_at_cell(cx, cz).is_some())
            {
                this.remove(false);
            }
        }
        this.update_lighting();
        this.update_effects();
        this.finish_move(true, turned);
        true
    }

    /// Finishes a move: updates the first model's bounds. If the occupant has flag 4, it is taken out of the renderer, moved within the occupant manager (inserted if not there), and put back in the renderer when it was in the manager.
    /// While in the renderer, each model is moved when moved, or rotated when only turned; the occupant is then moved in the manager if it is there.
    /// Once the move counter passes 100, sends callback event 9 and resets the counter to 0.
    pub fn finish_move(&self, this: &dyn AutomatonClass, moved: bool, turned: bool) {
        self.update_world_bounds();
        let occ = this.as_occupant().expect("cSC4Automaton +0x8");
        if occ.is_flag_set(4) {
            if self.occ.get_flags() & 2 == 0 {
                if self.occ.get_flags() & 1 == 0 {
                    this.place_in_occupant_manager(true);
                } else {
                    let om = ctx().occupant_manager();
                    om.move_occupant(Some(&occ), false);
                }
                if self.occ.get_flags() & 1 != 0 {
                    this.place_in_renderer(true);
                }
            } else {
                let models = self.models_snapshot();
                for m in models.iter() {
                    let r = renderer().expect("SL::spRenderer");
                    if moved {
                        r.move_model(m.as_model_instance().as_ref());
                    } else if turned {
                        r.change_model(m.as_model_instance().as_ref(), 3);
                    }
                }
                if self.occ.get_flags() & 1 != 0 {
                    let om = ctx().occupant_manager();
                    om.move_occupant(Some(&occ), false);
                }
            }
        }
        if self.rd(|s| s.animation_time) > 100.0 {
            this.send_callback_msg(9, 0);
            self.put_animation_time(0.0);
        }
    }

    /// Advances the position tween by `dt`, then updates opacity and animation.
    /// A self-controlled automaton is handled by its state or its destination and only sends event 0. Otherwise it moves toward its destination (the position when a component is negative). Over 0.01 away, its orientation becomes the unit direction and it steps by direction × speed × modifier × `dt`, constrained to the network tile unless flagged, and records distance moved / `dt` as its speed. Otherwise it sets flag 4 and sends event 4.
    /// Then sends event 0 and returns true.
    pub fn do_animation_tick(&self, this: &dyn AutomatonClass, _ticks: u32, dt: f32) -> bool {
        let mut tw = self.rd(|s| s.speed_tween);
        if tw[2] > tw[3] {
            let e = addss(divss(dt, 1000.0), tw[3]);
            tw[3] = e;
            if e >= tw[2] {
                tw[2] = 0.0;
                tw[3] = 0.0;
                tw[0] = tw[1];
            }
            self.put_speed_tween(tw);
        }
        this.update_opacity(dt);
        this.update_animation(dt);
        if !this.get_self_controlling() || this.do_state_tick(dt) || this.get_reached_destination() {
            this.send_callback_msg(0, 0);
            return true;
        }
        let mut dest = self.destination.get();
        if dest.x < 0.0 || dest.y < 0.0 || dest.z < 0.0 {
            dest = self.position.get();
            self.destination.set(dest);
        }
        let pos = self.position.get();
        let dx = subss(dest.x, pos.x);
        let dy = subss(dest.y, pos.y);
        let dz = subss(dest.z, pos.z);
        let dist = addss(mulss(dz, dz), addss(mulss(dx, dx), mulss(dy, dy))).sqrt();
        if dist > 0.01 {
            let old = pos;
            let inv = divss(1.0, dist);
            let dir = Vector3 { x: mulss(dx, inv), y: mulss(dy, inv), z: mulss(dz, inv) };
            self.orientation.set(dir);
            let speed = this.get_current_speed();
            let vx = mulss(dir.x, speed);
            let vy = mulss(dir.y, speed);
            let vz = mulss(speed, dir.z);
            let m = this.get_speed_modifier();
            let mut new = Vector3 {
                x: addss(mulss(mulss(vx, m), dt), pos.x),
                y: addss(mulss(mulss(vy, m), dt), pos.y),
                z: addss(mulss(mulss(vz, m), dt), pos.z),
            };
            if !this.check_automata_flag(0x20000) {
                let net = ctx().city().get_traffic_network();
                net.expect("cISC4TrafficNetworkMap").constrain_vector_to_network_tile(&pos, &mut new, 0xc49);
            }
            let o = self.orientation.get();
            this.move_to(Some(&[new.x, new.y, new.z]), Some(&[o.x, o.y, o.z]));
            let ex = subss(new.x, old.x);
            let ey = subss(new.y, old.y);
            let ez = subss(new.z, old.z);
            let moved = addss(mulss(ez, ez), addss(mulss(ex, ex), mulss(ey, ey))).sqrt();
            self.put_actual_speed(divss(moved, dt));
            this.send_callback_msg(0, 0);
            return true;
        }
        this.set_automata_flag(4, true);
        this.send_callback_msg(4, 0);
        this.send_callback_msg(0, 0);
        true
    }

    /// If the flag is set and no group is assigned yet, takes the occupant's groups in set order; each becomes the group, so the last one is kept.
    /// For every group after the first, also looks up its template and hierarchy depth, discarding the result. Returns true.
    pub fn post_init(&self, this: &dyn AutomatonClass) -> bool {
        if self.rd(|s| s.read_flag) == 0 || self.rd(|s| s.automata_group) != 0 {
            return true;
        }
        let ss = ctx().city().get_automata_script_system();
        let Some(ss) = ss else { return true };
        let mut groups = BTreeSet::new();
        let occ = this.as_occupant().expect("cSC4Automaton +0x8");
        if !occ.get_occupant_groups(&mut groups) {
            return true;
        }
        for g in groups {
            if self.rd(|s| s.automata_group) != 0
                && let Some(t) = ss.get_automata_group_by_id(g)
            {
                let _ = t.get_group_hierarchy_depth();
            }
            self.put_automata_group(g);
        }
        true
    }

    /// Does nothing while the simulator is paused (unless emergency paused). Otherwise advances each model's frame automatically.
    /// When callbacks are set, sends event 1 once the first model reaches its last frame. Adds `dt` to the event timer and returns true.
    pub fn update_animation(&self, this: &dyn AutomatonClass, dt: f32) -> bool {
        let sim = ctx().simulator();
        if !sim.is_emergency_paused() && sim.is_paused() {
            return true;
        }
        let models = self.models_snapshot();
        for m in models.iter() {
            m.do_auto_frame_update(dt);
        }
        if !self.callbacks.borrow().is_empty()
            && let Some(m) = models.first()
            && m.get_frame() >= m.get_frame_count().wrapping_sub(1)
        {
            this.send_callback_msg(1, 0);
        }
        self.put_animation_time(addss(dt, self.rd(|s| s.animation_time)));
        true
    }

    /// Returns false when there are no states. Counts down the top state's timer while positive; when it drops below zero the state is popped, and returns true when no states remain.
    /// The state's controller gets the tick first; if it reports true, the tick ends. Otherwise dispatches by state id: 1 removes the automaton (unless already marked) and returns true; ids 7, 11, 15, 16, 18, 19, 20 and 10 run the idle, random walk, plop jump, player drive, magnet, attach animation, collide and scripted ticks; any other id returns false.
    pub fn do_state_tick(&self, this: &dyn AutomatonClass, dt: f32) -> bool {
        let Some(mut s) = self.state_stack.borrow().last().cloned() else { return false };
        let t = s.borrow().base().float_1c;
        if t > 0.0 {
            let v = subss(t, dt);
            s.borrow_mut().base_mut().float_1c = v;
            if v < 0.0 {
                this.pop_state();
                match self.state_stack.borrow().last().cloned() {
                    Some(n) => s = n,
                    None => return true,
                }
            }
        }
        let (ctl, id) = {
            let b = s.borrow();
            (b.base().controller.clone(), b.base().qword_8.trunc::<u32>())
        };
        if let Some(c) = ctl
            && c.handle_state_tick(this.me_automaton().as_ref(), id, dt)
        {
            return true;
        }
        match id {
            1 => {
                if !this.get_marked_for_remove() {
                    this.remove(false);
                }
                true
            }
            10 => this.do_scripted_tick(dt),
            16 => this.do_player_drive_tick(dt),
            7 => this.do_idle_tick(dt),
            11 => this.do_random_walk_tick(dt),
            15 => this.do_plop_jump_tick(dt),
            18 => this.do_magnet_tick(dt),
            19 => this.do_attach_anim_tick(dt),
            20 => this.do_collide_tick(dt),
            _ => false,
        }
    }

    /// Returns false when marked for removal; otherwise updates attraction and returns true.
    pub fn do_idle_tick(&self, this: &dyn AutomatonClass, _dt: f32) -> bool {
        if this.get_marked_for_remove() {
            return false;
        }
        this.update_attraction();
        true
    }
}

// =============================================================================================
// Automaton, sheet T-Automata-01: Init and the state ticks.
// =============================================================================================

/// Gravity acceleration, scaled by `dt`, applied to the plop jump's fall speed.
pub const PLOP_JUMP_GRAVITY: f32 = -5.5555563e-5;
/// Time the collide tick waits before sending event 9.
const COLLIDE_EVENT_TIME: f32 = 100.0;
/// Distance under which the magnet tick does not move.
const MAGNET_MIN_DISTANCE: f32 = 0.0001;

/// Ages each pressed command's timer by `dt`. Pressed timers are non-negative; timers saturate at the maximum float instead of overflowing.
pub fn player_drive_timers_tick(t: &mut [f32; 13], dt: f32) {
    let lim = subss(f32::MAX, dt);
    for v in t.iter_mut() {
        let x = *v;
        if x >= 0.0 {
            *v = if lim > x { addss(x, dt) } else { f32::MAX };
        }
    }
}

/// Computes the new height as velocity × `dt` + y, clamped up to the floor. The velocity only changes by `dt` × gravity when the height was not clamped. Returns (height, new velocity).
pub fn plop_jump_step(y: f32, floor: f32, vy: f32, dt: f32) -> (f32, f32) {
    let h = addss(mulss(vy, dt), y);
    if floor > h {
        return (floor, vy);
    }
    (h, addss(vy, mulss(dt, PLOP_JUMP_GRAVITY)))
}

/// Returns None when the attractor is within 0.0001 of `pos`. Otherwise returns a point one step from `pos` toward `target`, the step being the length of the tween (from, to, duration, time). Past the tween's duration, or without one, the tween's `to` is returned.
pub fn magnet_step(pos: [f32; 3], target: [f32; 3], tween: [f32; 4]) -> Option<[f32; 3]> {
    let dx = subss(target[0], pos[0]);
    let dy = subss(target[1], pos[1]);
    let dz = subss(target[2], pos[2]);
    let len = addss(mulss(dz, dz), addss(mulss(dx, dx), mulss(dy, dy))).sqrt();
    if !(len > MAGNET_MIN_DISTANCE) {
        return None;
    }
    let inv = SCENE_K_ONE / len;
    let (nx, ny, nz) = (mulss(dx, inv), mulss(dy, inv), mulss(dz, inv));
    let step = if tween[2] > 0.0 {
        let t = tween[3] / tween[2];
        let span = subss(tween[1], tween[0]);
        let c = if 1.0 < t { 1.0 } else { t };
        addss(mulss(if t < 0.0 { 0.0 } else { c }, span), tween[0])
    } else {
        tween[1]
    };
    Some([addss(pos[0], mulss(nx, step)), addss(mulss(ny, step), pos[1]), addss(pos[2], mulss(nz, step))])
}

impl Automaton {
    /// Returns true if already initialized (the occupant is set up). Otherwise loads models; if that succeeds, initializes the effects list; then initializes the occupant. Returns the result of loading models.
    pub fn init(&self, this: &dyn AutomatonClass) -> bool {
        let occ = this.as_occupant().expect("cSC4Automaton: the cISC4Occupant at +0x8");
        if occ.is_initialized() {
            return true;
        }
        let r = this.load_models();
        if r {
            self.init_effects_list(this);
        }
        self.occ.init(&*occ);
        r
    }

    /// Returns false when marked for removal. Otherwise steps the height and moves to (x, height, z). Returns true.
    pub fn do_plop_jump_tick(&self, this: &dyn AutomatonClass, dt: f32) -> bool {
        if this.check_automata_flag(1) {
            return false;
        }
        let st = this.get_state().expect("cSC4Automaton::GetState (slot 56)");
        let p = self.position.get();
        let h = {
            let mut b = st.borrow_mut();
            let s = b.as_state_mut::<AutomataStatePlopJump>().expect("state 15 = tAutomataStatePlopJump");
            let (h, v) = plop_jump_step(p.y, s.floor_height, s.vertical_speed, dt);
            s.vertical_speed = v;
            h
        };
        this.move_to(Some(&[p.x, h, p.z]), None);
        true
    }

    /// Returns false when marked for removal. Otherwise ages the command timers, translates the player drive commands, and records the cell of the position in the occupant manager. Returns true.
    pub fn do_player_drive_tick(&self, this: &dyn AutomatonClass, dt: f32) -> bool {
        if this.check_automata_flag(1) {
            return false;
        }
        let st = this.get_state().expect("cSC4Automaton::GetState (slot 56)");
        fn pd(b: &mut tAutomataState) -> &mut AutomataStatePlayerDrive {
            b.as_state_mut::<AutomataStatePlayerDrive>().expect("state 16 = tAutomataStatePlayerDrive")
        }
        // Gets the state itself (held borrowed for the call, as the original's pointer;
        // a re-entrant GetState borrow would panic instead of reading a stale copy).
        let (mut cx, mut cz) = {
            let mut b = st.borrow_mut();
            let s = pd(&mut *b);
            player_drive_timers_tick(&mut s.command_press_times, dt);
            s.cmds.press_times = s.command_press_times;
            this.translate_player_drive_commands(s, dt);
            (s.cell_x, s.cell_z)
        };
        let p = self.position.get();
        let om = ctx().occupant_manager();
        om.position_to_occupant_manager_cell(p.x, p.z, &mut cx, &mut cz);
        let mut b = st.borrow_mut();
        let s = pd(&mut *b);
        s.cell_x = cx;
        s.cell_z = cz;
        true
    }

    /// Returns false if the automaton has flag 1 set. Otherwise hides it when flag 2 is set in its flags, stores the first model's world bounds, and removes it from the occupant manager if it is there. When its event counter passes 100, sends event 9 to callbacks and resets the counter to 0. Returns true.
    pub fn do_collide_tick(&self, this: &dyn AutomatonClass, _dt: f32) -> bool {
        if this.check_automata_flag(1) {
            return false;
        }
        if self.occ.get_flags() & 2 != 0 {
            this.set_visible(false);
        }
        self.update_world_bounds();
        if self.occ.get_flags() & 1 != 0 {
            let om = ctx().occupant_manager();
            om.move_occupant(this.as_occupant().as_ref(), false);
        }
        if self.rd(|s| s.animation_time) > COLLIDE_EVENT_TIME {
            this.send_callback_msg(9, 0);
            self.put_animation_time(0.0);
        }
        true
    }

    /// Returns false if flag 1 is set. Otherwise moves the automaton one magnet step toward its controller's position. Unless flag `0x40000` is set, the height is the road altitude at that position from the city's traffic network. It then moves to the new position and updates attraction. Returns true.
    pub fn do_magnet_tick(&self, this: &dyn AutomatonClass, _dt: f32) -> bool {
        if this.check_automata_flag(1) {
            return false;
        }
        let st = this.get_state().expect("cSC4Automaton::GetState (slot 56)");
        let ctl = st.borrow().base().controller.clone();
        if let Some(ctl) = ctl {
            let mut target = [SCENE_K_ZERO; 3];
            ctl.get_position(&mut target);
            let p = self.position.get();
            if let Some(mut to) = magnet_step([p.x, p.y, p.z], target, self.rd(|s| s.speed_tween)) {
                if !this.check_automata_flag(0x40000) {
                    let net = ctx().city().get_traffic_network();
                    to[1] = net.expect("cISC4City::GetTrafficNetwork").get_road_altitude(to[0], to[2]);
                }
                this.move_to(Some(&to), None);
            }
        }
        this.update_attraction();
        true
    }

    /// Returns true only when flag 1 is not set.
    pub fn do_scripted_tick(this: &dyn AutomatonClass, _dt: f32) -> bool {
        !this.check_automata_flag(1)
    }

    /// Returns false if flag 1 is set. Otherwise, while the model's opacity is below 1, fades it in by `dt` divided by half the fade time, clamped to 1. Unless the animation mode is 2 or 3, pops the state and returns true once the current frame reaches the last frame. Otherwise returns the automaton's stored result flag.
    pub fn do_attach_anim_tick(&self, this: &dyn AutomatonClass, dt: f32) -> bool {
        if this.check_automata_flag(1) {
            return false;
        }
        let st = this.get_state().expect("cSC4Automaton::GetState (slot 56)");
        let (model, keep, f44) = {
            let mut b = st.borrow_mut();
            let s = b.as_state_mut::<AutomataStateAttachAnim>().expect("state 19 = tAutomataStateAttachAnim");
            (s.model.clone(), s.flag, u32::from(s.play_mode))
        };
        if let Some(m) = &model {
            let base = m.as_model_instance().expect("cIS3DModelInstance base");
            let o = f32::from_bits(base.get_draw_attributes()[4]);
            if o < 1.0 {
                let k = mulss(with_tuning_params(|t| t.floats_120[5]), 0.5);
                let o = addss(o, dt / k);
                m.set_opacity(true, if o > 1.0 { 1.0 } else { o });
            }
        }
        if f44 & 0xffff_fffe != 2
            && let Some(m) = &model
        {
            let n = m.get_frame_count();
            if m.get_frame() >= n.wrapping_sub(1) {
                this.pop_state();
                return true;
            }
        }
        keep
    }
}

// =============================================================================================
// Automaton, sheet R7-O0-10d (part): the reg effect forwards, the state stack, collision
// helpers, speed and zoom.
// =============================================================================================

/// Scale applied to the maximum speed tuning value, 1/3600, converting an hourly figure to per-second.
const K_MAX_SPEED_SCALE: f32 = f32::from_bits(0x3991a2b5);

impl Automaton {
    /// Looks up a registered effect by name in the registered effects list.
    pub fn find_reg_effect(&self, name: &EngineString) -> Option<Rc<dyn VisualEffectInterface>> {
        self.reg_effects.borrow().find_reg_effect(name)
    }

    /// Removes the named effect from the registered effects list.
    pub fn remove_reg_effect(&self, name: &EngineString) {
        self.reg_effects.borrow_mut().remove_reg_effect(name);
    }

    /// Adds a registered effect built from the given effect name under the given name, then starts it at time zero.
    pub fn add_reg_effect(&self, name: &EngineString, effect: &EngineString) {
        let e = self.reg_effects.borrow_mut().add_reg_effect(name, effect);
        if let Some(e) = e {
            e.start(VisualEffectTransitionType(0));
        }
    }

    /// Updates every registered effect with this automaton's position and orientation and a delta of 0.0.
    pub fn update_effects(&self) -> bool {
        self.reg_effects.borrow_mut().update_with(&self.position.get(), &self.orientation.get(), 0.0)
    }

    /// Never reports a colliding automaton.
    pub fn get_colliding_automaton(&self, _r: f32) -> Option<Rc<dyn AutomatonInterface>> {
        None
    }

    pub fn recalculate_leaders(&self) {}

    /// Removes the automaton from the renderer if it is in it, releases all its models, clears the model keys and reinitializes lighting. Returns true.
    /// This port has no model processor field, so there is nothing to reset for it.
    pub fn unload_models(&self, this: &dyn AutomatonClass) -> bool {
        if self.occ.get_flags() & 2 != 0 {
            this.place_in_renderer(false);
        }
        let models = std::mem::take(&mut *self.models.borrow_mut());
        drop(models);
        self.model_keys.borrow_mut().clear();
        this.init_lighting();
        true
    }

    /// Returns false for no automaton or itself, or for one without flag 8 or marked for removal. Returns true unless this automaton has flag `0x200000` and the other does not. Otherwise returns whether bit 2 of the other's occupant flags is set.
    pub fn should_collide(this: &dyn AutomatonClass, other: Option<&Rc<dyn AutomatonInterface>>) -> bool {
        let Some(o) = other else { return false };
        let me = std::ptr::from_ref::<dyn AutomatonClass>(this).cast::<()>();
        if Rc::as_ptr(o).cast::<()>() == me {
            return false;
        }
        if !o.check_automata_flag(8) {
            return false;
        }
        if automaton_class(o).get_marked_for_remove() {
            return false;
        }
        if !this.check_automata_flag(0x200000) {
            return true;
        }
        if o.check_automata_flag(0x200000) {
            return true;
        }
        let occ = o.as_occupant().expect("cSC4Automaton +0x8");
        (occ.get_flags() & 4) >> 2 != 0
    }

    /// Writes into `out` the position less the orientation, scaled by the radius `r` per component: x*r, y*r and r*z.
    pub fn get_collide_position(&self, out: &mut Vector3) {
        let p = self.position.get();
        let o = self.orientation.get();
        let r = self.rd(|s| s.radius);
        *out = Vector3 { x: subss(p.x, mulss(o.x, r)), y: subss(p.y, mulss(o.y, r)), z: subss(p.z, mulss(r, o.z)) };
    }

    /// If the behavior is 52 and the current state holds a target, writes the target's position less this automaton's position into `out` and returns true. Otherwise returns false.
    pub fn get_chase_vector(&self, this: &dyn AutomatonClass, out: &mut Vector3) -> bool {
        if this.get_behavior() != 52 {
            return false;
        }
        let Some(s) = this.get_state() else { return false };
        let target = s.borrow().as_state::<AutomataStateChase>().and_then(|c| c.target.clone());
        let Some(t) = target else { return false };
        let mut v = [out.x, out.y, out.z];
        t.get_position(&mut v);
        let p = self.position.get();
        *out = Vector3 { x: subss(v[0], p.x), y: subss(v[1], p.y), z: subss(v[2], p.z) };
        true
    }

    /// Returns the simulation speed modifier from the managers. When flag 128 is set, returns 1.0 if the modifier is positive and 0.0 otherwise.
    pub fn get_speed_modifier(this: &dyn AutomatonClass) -> f32 {
        let m = sim_speed_modifier();
        if !this.check_automata_flag(128) {
            return m;
        }
        if 0.0 < m { 1.0 } else { 0.0 }
    }

    /// Returns the maximum speed tuning value as a float, multiplied by `K_MAX_SPEED_SCALE`.
    pub fn get_max_speed(&self) -> f32 {
        let v = with_tuning_params(|t| t.int_params[2]);
        mulss(i64::from(v).to_f32_lossy(), K_MAX_SPEED_SCALE)
    }

    /// Sets the zoom and rotation on every model.
    pub fn set_zoom_and_rotation(&self, zoom: i32, rotation: i32) {
        let models = self.models_snapshot();
        for m in models.iter() {
            m.set_zoom_and_rotation(zoom, rotation);
        }
    }

    /// Shuts down every state from the top of the stack downward, then empties the stack.
    pub fn clear_state_stack(&self, this: &dyn AutomatonClass) {
        let states = std::mem::take(&mut *self.state_stack.borrow_mut());
        let a: &dyn AutomatonInterface = this;
        for s in states {
            s.borrow_mut().shutdown(a);
        }
    }

    /// Returns the state on top of the stack, if any.
    pub fn get_state(&self) -> Option<Rc<RefCell<tAutomataState>>> {
        self.state_stack.borrow().last().cloned()
    }

    /// Returns the topmost state with the given id.
    pub fn find_state(&self, id: u32) -> Option<Rc<RefCell<tAutomataState>>> {
        self.state_stack.borrow().iter().rev().find(|s| s.borrow().base().qword_8.trunc::<u32>() == id).cloned()
    }

    /// Returns the state beneath the given one, found by its index less one. Returns none if given none or if it is the bottom state.
    pub fn prev_state(&self, s: Option<&tAutomataState>) -> Option<Rc<RefCell<tAutomataState>>> {
        let s = s?;
        let i = s.base().dword_18;
        if i == 0 {
            return None;
        }
        self.state_stack.borrow().get((i - 1) as usize).cloned()
    }

    /// Returns false if the top state has its keep flag set. Otherwise pops every state and returns the result of pushing the new one.
    #[allow(clippy::too_many_arguments)]
    pub fn set_state(
        this: &dyn AutomatonClass,
        id: u32,
        ctl: Option<&Rc<dyn AutomataControllerInterface>>,
        timer: f32,
        remove: bool,
        flags: u32,
        sfx_handle: u32,
        b: Option<&tBehaviorTemplate>,
    ) -> bool {
        loop {
            if this.automaton().state_stack.borrow().is_empty() {
                break;
            }
            if let Some(s) = this.get_state()
                && s.borrow().base().flag_20
            {
                return false;
            }
            if !this.pop_state() {
                break;
            }
        }
        this.push_state(id, ctl, timer, remove, flags, sfx_handle, b)
    }

    /// Pushes a new state. State 0 without a controller returns false on an empty stack; otherwise it sets state 0 and returns true. If the top already has the same state and controller, returns false. Otherwise notifies the top that it is exiting, creates the new state with its id, controller (shared), timer, flags, template and index, notifies it of entry, and returns true.
    #[allow(clippy::too_many_arguments)]
    pub fn push_state(
        this: &dyn AutomatonClass,
        id: u32,
        ctl: Option<&Rc<dyn AutomataControllerInterface>>,
        timer: f32,
        remove: bool,
        flags: u32,
        sfx_handle: u32,
        b: Option<&tBehaviorTemplate>,
    ) -> bool {
        let empty = this.automaton().state_stack.borrow().is_empty();
        if id == 0 && ctl.is_none() {
            if empty {
                return false;
            }
            this.set_state(0, None, timer, remove, flags, sfx_handle, b);
            return true;
        }
        if !empty && let Some(top) = this.get_state() {
            let t = top.borrow();
            let same_ctl = match (&t.base().controller, ctl) {
                (Some(x), Some(y)) => Rc::ptr_eq(x, y),
                (None, None) => true,
                _ => false,
            };
            if t.base().qword_8.trunc::<u32>() == id && same_ctl {
                return false;
            }
        }
        let top = this.get_state();
        this.handle_exit_state(top.as_ref());
        let s = this.create_automata_state(id);
        this.automaton().state_stack.borrow_mut().push(s.clone());
        {
            let mut st = s.borrow_mut();
            let base = st.base_mut();
            base.qword_8 = u64::from(id);
            base.controller = ctl.cloned();
            base.float_1c = timer;
            base.flag_20 = remove;
            base.dword_28 = flags;
            base.sfx_handle = sfx_handle;
            base.cleared_30 = b.map_or(0, |b| std::ptr::from_ref::<tBehaviorTemplate>(b) as u64);
        }
        let n = this.automaton().state_stack.borrow().len().trunc::<u32>();
        s.borrow_mut().base_mut().dword_18 = n.wrapping_sub(1);
        this.handle_enter_state(&s);
        true
    }

    /// Pops the top state and returns false if the stack is empty. Notifies it of exit, releases its controller and removes it. If it had the keep flag and was not state 1, pushes state 1. Otherwise, unless it is marked for removal or the stack is empty, notifies the new top of entry. Returns true.
    pub fn pop_state(this: &dyn AutomatonClass) -> bool {
        let Some(s) = this.get_state() else { return false };
        this.handle_exit_state(Some(&s));
        let (remove, id) = {
            let b = s.borrow();
            (b.base().flag_20, b.base().qword_8.trunc::<u32>())
        };
        let ctl = s.borrow_mut().base_mut().controller.take();
        drop(ctl);
        this.automaton().state_stack.borrow_mut().pop();
        drop(s);
        if remove && id != 1 {
            this.push_state(1, None, 0.0, false, 0, 0, None);
            return true;
        }
        if this.get_marked_for_remove() {
            return true;
        }
        if let Some(top) = this.get_state() {
            this.handle_enter_state(&top);
        }
        true
    }
}

#[cfg(test)]
mod tests_tween_and_obb;

#[cfg(test)]
mod tests_model_snapshot;

#[cfg(test)]
mod tests_animation_tick_dt;

#[cfg(test)]
mod tests_corrupt_counts;

#[cfg(test)]
mod tests_remove_occupant_counts;

#[cfg(test)]
mod tests_fade_storm_and_cap;

#[cfg(test)]
mod tests_pre_view_filter_change {
    //! Handles the view filter change message by forwarding the old filter (first value) and the new filter (second value) to the filter change handler.
    use super::*;
    use framework::message2::{Message2 as _, StandardMessage};

    use av_iface::*;

    /// A manager that records the (new, old) filter addresses `HandleViewFilterChanged` received.
    struct Mgr {
        seen: Cell<(u64, u64)>,
    }
    impl Object for Mgr {}
    impl FakeAutomataManagerInterface for Mgr {
        fn handle_view_filter_changed(
            &self,
            new: Option<&ViewFilterInformation>,
            old: Option<&ViewFilterInformation>,
        ) -> bool {
            let addr = |f: Option<&ViewFilterInformation>| f.map_or(0, |r| std::ptr::from_ref(r).cast::<()>() as u64);
            self.seen.set((addr(new), addr(old)));
            true
        }
    }

    /// A view filter (`ViewFilterInformation` is the OccupantFilterInterface face); never asked here.
    struct Filter;
    impl Object for Filter {}
    impl OccupantFilterInterface for Filter {
        fn is_occupant_included(&self, _: Option<&Rc<dyn OccupantInterface>>) -> bool {
            unreachable!()
        }
        fn is_occupant_type_included(&self, _: u32) -> bool {
            unreachable!()
        }
        fn is_property_holder_included(&self, _: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
            unreachable!()
        }
    }

    fn thin(f: Option<&Rc<ViewFilterInformation>>) -> u64 {
        f.map_or(0, |r| Rc::as_ptr(r).cast::<()>() as u64)
    }

    /// Behaviour: the manager hands `HandleViewFilterChanged` the new and the old filter the view
    /// sent, so the underground and data views hide the cars, trains and pedestrians they filter out.
    /// Why: the port's sender (`view3_d_win.rs` `set_current_view_filter_info`) writes the address of
    /// each `Option<Rc<ViewFilterInformation>>` with `set_data`, and the handler read the void-object
    /// slots instead, which are empty: both filters arrived as None and nothing was ever hidden.
    #[test]
    fn handle_view_filter_changed_gets_the_sent_filters() {
        let fake = Rc::new(Mgr { seen: Cell::new((u64::MAX, u64::MAX)) });
        let old: Option<Rc<ViewFilterInformation>> = Some(Rc::new(Filter));
        let new: Option<Rc<ViewFilterInformation>> = Some(Rc::new(Filter));
        let m = StandardMessage::with_type(<msg::PreViewFilterChange as MessageId>::ID);
        m.set_data(1, &raw const old as u64);
        m.set_data(2, &raw const new as u64);
        let m: framework::message2::MessageRef = m;
        let mgr = AutomataManager::new();
        assert!(mgr.do_message_2(&*fake, &m));
        assert_eq!(fake.seen.get(), (thin(new.as_ref()), thin(old.as_ref())), "HandleViewFilterChanged(new, old)");
        assert_ne!(thin(new.as_ref()), 0);
    }

    /// Behaviour: a filter slot left at 0 (no filter on that side) arrives as None.
    #[test]
    fn null_filter_slots_are_none() {
        let fake = Rc::new(Mgr { seen: Cell::new((u64::MAX, u64::MAX)) });
        let none: Option<Rc<ViewFilterInformation>> = None;
        let m = StandardMessage::with_type(<msg::PreViewFilterChange as MessageId>::ID);
        m.set_data(1, &raw const none as u64);
        let m: framework::message2::MessageRef = m;
        assert!(AutomataManager::new().do_message_2(&*fake, &m));
        assert_eq!(fake.seen.get(), (0, 0));
    }
}

// =============================================================================================
// AutomataManager, sheet R-O0-02 (Automata-2-redo): CreateAutomatonInternal and the camera
// follow (SetCameraFollow, UpdateCameraFollow) with its statics.
// =============================================================================================

thread_local! {
    /// Camera velocity vector (x, y, z), kept between calls.
    static CAM_VELOCITY: Cell<[f32; 3]> = const { Cell::new([0.0; 3]) };
    /// Camera position recorded by the last follow update.
    static CAM_FOLLOW_LAST_POSITION: Cell<[f32; 3]> = const { Cell::new([0.0; 3]) };
    /// Which nose offset the last camera follow update applied: 1 up, 2 left, 4 down, 8 right of the viewport.
    static CAM_FOLLOW_LAST_ROTATION: Cell<u32> = const { Cell::new(0) };
    /// The `ISCResExemplar` object behind each exemplar data entry (a raw u64 in the av_iface),
    /// keyed by that value; the entry is added when enumerating automaton exemplars, and dropped
    /// when shutdown releases it.
    static EXEMPLAR_OBJECTS: RefCell<framework::collections::HashMap<u64, Rc<dyn av_iface::ResExemplarInterface>>> =
        RefCell::new(framework::collections::HashMap::default());
}

/// Returns the camera velocity.
pub fn cam_velocity() -> [f32; 3] {
    CAM_VELOCITY.with(std::cell::Cell::get)
}
/// Sets the camera velocity.
pub fn set_cam_velocity(v: [f32; 3]) {
    CAM_VELOCITY.with(|c| c.set(v));
}
/// Returns the camera position recorded by the last follow update.
pub fn cam_follow_last_position() -> [f32; 3] {
    CAM_FOLLOW_LAST_POSITION.with(std::cell::Cell::get)
}
/// Sets the camera position recorded by the last follow update.
pub fn set_cam_follow_last_position(v: [f32; 3]) {
    CAM_FOLLOW_LAST_POSITION.with(|c| c.set(v));
}
/// Returns the nose offset bitmask applied by the last follow update (1 up, 2 left, 4 down, 8 right).
pub fn cam_follow_last_rotation() -> u32 {
    CAM_FOLLOW_LAST_ROTATION.with(std::cell::Cell::get)
}
/// Sets the nose offset bitmask applied by the last follow update.
pub fn set_cam_follow_last_rotation(v: u32) {
    CAM_FOLLOW_LAST_ROTATION.with(|c| c.set(v));
}

/// Keeps `ex` for the exemplar data entry that holds its address (added when enumerating
/// automaton exemplars) and returns that address.
pub fn register_exemplar_object(ex: &Rc<dyn av_iface::ResExemplarInterface>) -> u64 {
    let raw = Rc::as_ptr(ex).cast::<()>() as u64;
    EXEMPLAR_OBJECTS.with(|m| m.borrow_mut().insert(raw, ex.clone()));
    raw
}
/// The exemplar of an exemplar data entry (null: none).
pub fn exemplar_object(raw: u64) -> Option<Rc<dyn av_iface::ResExemplarInterface>> {
    if raw == 0 {
        return None;
    }
    EXEMPLAR_OBJECTS.with(|m| m.borrow().get(&raw).cloned())
}
/// Releases the exemplar of an exemplar data entry, as shutdown does.
pub fn release_exemplar_object(raw: u64) {
    let old = EXEMPLAR_OBJECTS.with(|m| m.borrow_mut().remove(&raw));
    drop(old);
}

/// Asks the component manager to create an automaton instance for the class id, requesting the automaton interface. Returns none if creation fails.
fn gzcom_create_automaton(clsid: u32) -> Option<Rc<dyn AutomatonInterface>> {
    ctx().create::<dyn AutomatonInterface>(clsid)
}

/// Per zoom level, the fraction of the viewport size the followed automaton is kept ahead of. The last two entries are 0.
pub const K_NOSE_FRACTION: [f32; 8] = [
    f32::from_bits(0x3daa_aaab),
    f32::from_bits(0x3daa_aaab),
    f32::from_bits(0x3daa_aaab),
    f32::from_bits(0x3dcc_cccd),
    f32::from_bits(0x3e00_0000),
    f32::from_bits(0x3e2a_aaab),
    0.0,
    0.0,
];
/// Flag bit that stops the camera from following the automaton.
pub const AUTOMATA_FLAG_NO_CAMERA_FOLLOW: u32 = 0x0800_0000;
/// Flag bit set on automata created from exemplars carrying a particular marker.
pub const AUTOMATA_FLAG_EXEMPLAR_F50: u32 = 0x0010_0000;

/// CameraControlImpl as the camera follow uses it (`SL::spRenderer`'s `GetCameraControl`, slot 16):
/// the direct calls and the two members it reads. The game's is [`InjAutomataCameraControl`].
pub trait AutomataCameraControl {
    /// The zoom.
    fn zoom(&self) -> i32;
    /// The view target position.
    fn view_target(&self) -> [f32; 3];
    fn set_zoom(&self, zoom: f32) -> bool;
    fn set_view_target_position(&self, p: &Vector3) -> bool;
    fn set_view_target_velocity(&self, v: &Vector3) -> bool;
    fn get_viewport_size(&self, w: &mut i32, h: &mut i32);
}

/// The globals the camera follow reads (`SL::spRenderer`, `SL::spRenderProperties`,
/// `SL::spViewUtilities`); [`SlCameraFollowEnv`] is the game's, tests bring their own.
pub trait CameraFollowEnv {
    /// The renderer's camera control: None when the renderer is null, else the camera control.
    fn camera(&self) -> Option<Option<Rc<dyn AutomataCameraControl>>>;
    /// Bool property 37 of the render properties: None when they are null, else its value.
    fn render_bool_37(&self) -> Option<bool>;
    /// `SL::spViewUtilities` (`ViewUtilities`, direct calls).
    fn view_utilities(&self) -> Rc<dyn av_iface::app::ViewUtilityStatics>;
}

/// The renderer's CameraControlImpl (its av_iface face) as [`AutomataCameraControl`]: each method
/// is the class's function or member read of the same name.
pub struct InjAutomataCameraControl(pub Rc<av_iface::CameraControlImpl>);

impl AutomataCameraControl for InjAutomataCameraControl {
    fn zoom(&self) -> i32 {
        self.0.get_zoom()
    }
    fn view_target(&self) -> [f32; 3] {
        let p = self.0.view_target_position();
        [p.x, p.y, p.z]
    }
    framework::delegate! { to self.0;
        fn set_zoom(&self, zoom: f32) -> bool;
        fn set_view_target_position(&self, p: &Vector3) -> bool;
        fn set_view_target_velocity(&self, v: &Vector3) -> bool;
        fn get_viewport_size(&self, w: &mut i32, h: &mut i32);
    }
}

/// The game's [`CameraFollowEnv`]: the SL globals.
pub struct SlCameraFollowEnv;

impl CameraFollowEnv for SlCameraFollowEnv {
    fn camera(&self) -> Option<Option<Rc<dyn AutomataCameraControl>>> {
        let r = ctx().try_renderer()?;
        let r = r.clone();
        Some(r.get_camera_control().map(|c| Rc::new(InjAutomataCameraControl(c)) as Rc<dyn AutomataCameraControl>))
    }
    fn render_bool_37(&self) -> Option<bool> {
        ctx().try_render_properties().map(|p| p.bool_value(37))
    }
    fn view_utilities(&self) -> Rc<dyn av_iface::app::ViewUtilityStatics> {
        ctx().view_utility_statics()
    }
}

/// `minss a, b`: `a < b ? a : b` (a NaN gives b).
fn minss(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}

/// The `x + 12582912.0f` rounding of the original (0x4b400000): the int in the float's low bits
/// (`movd` + `add 0xb4c00000`), round to nearest even.
fn round_bits(x: f32) -> i32 {
    addss(x, 12582912.0).to_bits().wrapping_add(0xb4c0_0000).cast_signed()
}

impl AutomataManager {
    /// Creates an automaton for the given group, priority, key and exemplar. Priority 0xff skips the capacity checks.
    /// Otherwise, when the city's situation manager offers the group and a tracked count is below the maximum, the priority becomes 0xfe. With priority 0 and the manager inactive, the result is null.
    /// When the count exceeds the limit (unsigned comparison), `AdjustCountForAutomaton` must free a place unless the priority is 0xff or the flags' low byte has bit 7.
    /// The exemplar is the argument if given, else found from the model key when a key instance is present, else chosen randomly from the group. It supplies the group.
    /// The template is the script system's automata group for that group, or for the fallback group. Its class ID is used to create the instance.
    /// The automaton gets the priority and the flag 30 set to true. The key (with an instance) or the exemplar's model key is added as a resource key.
    /// With an exemplar, its holder takes it as the default exemplar, the groups property receives the exemplar's groups, and flag `0x10_0000` is set. Without one, the template's group ID variant is used.
    /// Then the automaton group is set, opacity is set to 0, and opacity is set from the tuning parameter. The caller owns the reference.
    #[allow(clippy::too_many_arguments)]
    pub fn create_automaton_internal(
        &self,
        this: &dyn AutomataManagerInterface,
        group: u32,
        flags: u32,
        key: &PersistResourceKey,
        exemplar: Option<&av_iface::AutomataManagerExemplarData>,
        priority: u8,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        use av_iface::ExemplarPropertyHolderInterface as _;
        let mut prio = priority;
        if prio != 0xff {
            let csm = ctx()
                .try_city()
                .and_then(|c| c.get_city_situation_manager())
                .filter(|m| m.is_situation_available_by_guid(group));
            let below =
                csm.is_some_and(|m| (m.get_tracked_automata_count().cast_unsigned()) < u32::from(m.get_max_csi()));
            if below {
                prio = 0xfe;
            } else if prio == 0 && !self.rd(|s| s.active) {
                return None;
            }
        }
        if (self.rd(|s| s.automata_count).cast_unsigned()) > (self.effective_max_count().cast_unsigned()) {
            let freed = this.adjust_count_for_automaton(prio);
            if prio != 0xff && (flags.trunc::<u8>().cast_signed()) >= 0 && !freed {
                return None;
            }
        }
        let owned;
        let ex = if let Some(e) = exemplar {
            Some(e)
        } else {
            owned = if key.instance_id != 0 {
                this.find_exemplar_from_model_key(key)
            } else {
                this.choose_random_exemplar(group, av_iface::AutomataManager_PopulateLayer(0), -1, -1)
            };
            owned.as_deref()
        };
        let group = ex.map_or(group, |e| e.default_group);
        let ss =
            self.script_system.borrow().clone().expect("cSC4AutomataManager+0xaf8 (the original does not test it)");
        let tmpl =
            ss.get_automata_group_by_id(group).or_else(|| ss.get_automata_group_by_id(self.rd(|s| s.default_group)));
        let clsid = match tmpl.as_ref().map(|t| t.get_class_id()) {
            Some(c) if c != 0 => c,
            _ => self.rd(|s| s.default_clsid),
        };
        let a = gzcom_create_automaton(clsid)?;
        a.set_priority(prio);
        a.set_automata_flag(flags, true);
        let cls = automaton_class(&a);
        let base = cls.automaton();
        if key.instance_id != 0 {
            base.add_model_resource_key(cls.as_class(), key);
        } else if let Some(e) = ex {
            base.add_model_resource_key(cls.as_class(), &e.model_key);
        }
        if let Some(e) = ex {
            // Gets the occupant's property holder through `as_property_holder`, then the holder.
            let holder = base.occ.as_property_holder().expect("cSC4Occupant::AsPropertyHolder");
            base.occ.holder().set_default_exemplar(exemplar_object(e.automaton_param_48).as_ref());
            // The property variant is built from the exemplar's groups and their count; adding the property copies it.
            let v: Rc<dyn av_iface::VariantInterface> = ::av_lib::property::VariantCom::new().into_rc();
            v.set_uint32_values(&e.a58[..usize::from(e.occupant_count)]);
            holder.add_property_variant(PROP_AUTOMATA_GROUPS, Some(&v), false);
            if e.sets_automaton_flag & 0xff != 0 {
                a.set_automata_flag(AUTOMATA_FLAG_EXEMPLAR_F50, true);
            }
        } else if let Some(t) = &tmpl {
            // The ids are kept as a plain list; the group ID variant holds its own copy.
            let ids: Vec<u32> = t.get_group_id_variant().clone();
            let holder = base.occ.as_property_holder().expect("cSC4Occupant::AsPropertyHolder");
            let v: Rc<dyn av_iface::VariantInterface> = ::av_lib::property::VariantCom::new().into_rc();
            v.set_uint32_values(&ids);
            holder.add_property_variant(PROP_AUTOMATA_GROUPS, Some(&v), false);
        }
        cls.set_automata_group_virtual(tmpl.as_ref());
        a.set_opacity(0.0, 0.0);
        let fade = with_tuning_params(|tp| tp.floats_120[5]);
        a.set_opacity(1.0, fade);
        Some(a)
    }

    /// Sets the automaton the camera follows, using the global city state.
    pub fn set_camera_follow(&self, this: &dyn AutomataManagerInterface, a: Option<&Rc<dyn AutomatonInterface>>) {
        self.set_camera_follow_with(this, a, &SlCameraFollowEnv);
    }

    /// Setting the automaton that is already followed does nothing. Otherwise the follow target is replaced, releasing the old one and holding the new one.
    /// With a new target and a renderer while the camera is changing: if render property 37 is set and zoom is at most 2, zoom becomes 4.0. The view target becomes the automaton's occupant position, measured from the origin.
    /// Camera velocity and last position are reset, the last rotation is zeroed, and the camera follow update runs with a time step of 100.0.
    pub fn set_camera_follow_with(
        &self,
        this: &dyn AutomataManagerInterface,
        a: Option<&Rc<dyn AutomatonInterface>>,
        env: &dyn CameraFollowEnv,
    ) {
        let same = match (cam_follow(), a) {
            (Some(c), Some(a)) => std::ptr::addr_eq(Rc::as_ptr(&c), Rc::as_ptr(a)),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        set_sp_cam_follow(a.cloned());
        let Some(a) = a else { return };
        let Some(cam) = env.camera() else { return };
        let cam = cam.expect("GetCameraControl null: the original dereferences it");
        set_camera_changing(true);
        if env.render_bool_37() == Some(true) && cam.zoom() <= 2 {
            cam.set_zoom(f32::from_bits(0x4080_0000));
        }
        let mut p = [SCENE_K_ZERO; 3];
        a.as_occupant().expect("AsOccupant null: the original crashes").get_position(&mut p);
        cam.set_view_target_position(&Vector3 { x: p[0], y: p[1], z: p[2] });
        set_cam_velocity([0.0; 3]);
        set_cam_follow_last_position(p);
        set_cam_follow_last_rotation(0);
        this.update_camera_follow(f32::from_bits(0x42c8_0000));
        set_camera_changing(false);
    }

    /// Advances camera follow by the given time step, using the global city state.
    pub fn update_camera_follow(&self, dt: f32) {
        self.update_camera_follow_with(dt, &SlCameraFollowEnv);
    }

    /// Does nothing without a follow target, when the follow flag is off, or without a renderer and its camera control.
    /// Converts the automaton's position, and its position plus orientation, to view coordinates. The ground beneath is the higher of altitude and water level within bounds, or sea level outside them.
    /// The screen direction of the orientation (normalized; used when |x| or |y| exceeds 0.25, otherwise the last rotation's bits) shifts the position by the nose fraction for the zoom level, scaled by the viewport. The downward shift is at most twice that shift or the height above ground, within bounds. The result is converted back to world coordinates.
    /// The target moves by v = v * (1 - a) + (moved / dt + 0.825 * (point - target)) * a, with a = clamp(2.5 * dt) and dt in seconds. The view target is set to target + v * dt, and the view target velocity to v.
    /// Float operations are performed in a fixed order to match the reference results.
    pub fn update_camera_follow_with(&self, dt: f32, env: &dyn CameraFollowEnv) {
        let Some(a) = cam_follow() else { return };
        if a.check_automata_flag(AUTOMATA_FLAG_NO_CAMERA_FOLLOW) {
            return;
        }
        let Some(Some(cam)) = env.camera() else { return };
        set_camera_changing(true);
        let mut pos = [SCENE_K_ZERO; 3];
        a.get_position(&mut pos);
        let last = cam_follow_last_position();
        let moved = [subss(pos[0], last[0]), subss(pos[1], last[1]), subss(pos[2], last[2])];
        let one = SCENE_K_ONE;
        let mut dir = [SCENE_K_ZERO; 3];
        a.get_orientation(&mut dir);
        let mut ahead = [addss(dir[0], pos[0]), addss(pos[1], dir[1]), addss(dir[2], pos[2])];
        let t = ctx().terrain();
        let in_bounds = t.location_is_in_bounds(pos[0], pos[2]);
        let (ground, water) = if in_bounds {
            let g = t.get_altitude(pos[0], pos[2]);
            (g, t.get_water_level_xz(pos[0], pos[2]))
        } else {
            let g = t.get_sea_level();
            (g, t.get_sea_level())
        };
        let h = if water > ground { water } else { ground };
        let mut floor = [pos[0], h, pos[2]];
        let mut p = pos;
        let vu = env.view_utilities();
        vu.project_point_to_view_coordinates(&mut p);
        vu.project_point_to_view_coordinates(&mut ahead);
        vu.project_point_to_view_coordinates(&mut floor);
        let dx = subss(p[0], ahead[0]);
        let dy = subss(p[1], ahead[1]);
        let len = addss(0.0, addss(mulss(dy, dy), mulss(dx, dx))).sqrt();
        let inv = divss(one, len);
        let nx = mulss(dx, inv);
        let ny = mulss(dy, inv);
        let last_rot = cam_follow_last_rotation();
        let (mut right, mut left) = (nx > 0.25, -0.25 > nx);
        if !right && !left {
            right = (last_rot & 8) >> 3 != 0;
            left = (last_rot & 2) >> 1 != 0;
        }
        let secs = divss(dt, 1000.0);
        let (mut down, mut up) = (-0.25 > ny, ny > 0.25);
        if !down && !up {
            down = last_rot & 1 != 0;
            up = (last_rot & 4) >> 2 != 0;
        }
        let per_sec = divss(one, secs);
        set_cam_follow_last_rotation(0);
        let (mut vw, mut vh) = (0i32, 0i32);
        cam.get_viewport_size(&mut vw, &mut vh);
        let zoom = cam.zoom().to_f32_lossy();
        let r = addss(addss(-0.5, zoom), 12582912.0).to_bits();
        let lo = r.wrapping_sub(0x4b40_0000);
        let hi = r.wrapping_add(0xb4c0_0001);
        let idx = if (hi.cast_signed()).to_f32_lossy() == zoom { hi } else { lo };
        let nose = *K_NOSE_FRACTION.get(idx as usize).expect("kNoseFraction[zoom]: the original reads past the table");
        let shift_x = round_bits(mulss(vw.to_f32_lossy(), nose));
        let shift_y_bits = addss(mulss(vh.to_f32_lossy(), nose), 12582912.0).to_bits();
        vu.project_point_from_view_coordinates_to_viewport_coordinates(&mut p);
        vu.project_point_from_view_coordinates_to_viewport_coordinates(&mut floor);
        let y = p[1];
        let height = subss(y, floor[1]);
        if right {
            p[0] = subss(p[0], shift_x.to_f32_lossy());
            set_cam_follow_last_rotation(cam_follow_last_rotation() | 8);
        } else if left {
            p[0] = addss(shift_x.to_f32_lossy(), p[0]);
            set_cam_follow_last_rotation(cam_follow_last_rotation() | 2);
        }
        let moved = [mulss(moved[0], per_sec), mulss(moved[1], per_sec), mulss(moved[2], per_sec)];
        let mut shift_y = shift_y_bits.wrapping_add(0xb4c0_0000).cast_signed();
        if down {
            let y2 = subss(y, shift_y.to_f32_lossy());
            p[1] = y2;
            if in_bounds {
                let above = round_bits(f32::from_bits(height.to_bits() & 0x7fff_ffff));
                shift_y = shift_y.wrapping_add(shift_y);
                if shift_y > above {
                    shift_y = above;
                }
                p[1] = addss(shift_y.to_f32_lossy(), y2);
            }
            set_cam_follow_last_rotation(cam_follow_last_rotation() | 1);
        } else if up {
            p[1] = addss(shift_y.to_f32_lossy(), y);
            set_cam_follow_last_rotation(cam_follow_last_rotation() | 4);
        }
        vu.unproject_point_from_viewport_coordinates_to_world_coordinates(&mut p);
        let tg = cam.view_target();
        let k = f32::from_bits(0x3f53_3333);
        let pull = [
            addss(moved[0], mulss(subss(p[0], tg[0]), k)),
            addss(moved[1], mulss(subss(p[1], tg[1]), k)),
            addss(moved[2], mulss(subss(p[2], tg[2]), k)),
        ];
        let t = mulss(2.5, secs);
        let m = minss(1.0, t);
        let blend = if t < 0.0 { 0.0 } else { m };
        let pull = [mulss(pull[0], blend), mulss(pull[1], blend), mulss(pull[2], blend)];
        let keep = subss(1.0, blend);
        let anchor = cam_velocity();
        let v = [
            addss(mulss(anchor[0], keep), pull[0]),
            addss(mulss(anchor[1], keep), pull[1]),
            addss(mulss(keep, anchor[2]), pull[2]),
        ];
        set_cam_velocity(v);
        set_cam_follow_last_position(pos);
        let target = Vector3 {
            x: addss(mulss(v[0], secs), tg[0]),
            y: addss(mulss(v[1], secs), tg[1]),
            z: addss(mulss(v[2], secs), tg[2]),
        };
        cam.set_view_target_position(&target);
        cam.set_view_target_velocity(&Vector3 { x: v[0], y: v[1], z: v[2] });
        set_camera_changing(false);
    }
}

#[cfg(test)]
mod tests_choose_random_exemplar;

#[cfg(test)]
mod tests_query_interface_and_gdr;

#[cfg(test)]
mod tests_callback_targets {
    use super::*;
    use crate::automata_leaves::SC4VehicleCom;

    /// Chasing adds the chaser's message target (obtained by interface query) to the chased automaton's callbacks. An automaton holds only one such callback.
    #[test]
    fn an_automaton_is_a_callback_target() {
        let chaser = SC4VehicleCom::new();
        assert!(callback_target(chaser.clone(), None).is_some());
    }

    /// Reading an automaton restores each callback as a serialized message target. A restored callback is the same target as the live object's, so `AddCallback` does not add it twice and `RemoveCallback` finds it.
    #[test]
    fn a_saved_callback_comes_back_as_the_same_target() {
        let chaser = SC4VehicleCom::new();
        let chased = SC4VehicleCom::new();
        let is = av_testkit::ObjectIStream::new(vec![chaser.clone() as Rc<dyn av_iface::Serializable>]);
        let read = read_callback(&*is as &dyn IStream).expect("the saved callback");
        let live = callback_target(chaser.clone(), Some(&(chaser.clone() as Rc<dyn av_iface::Serializable>)))
            .expect("the chaser's target");
        let a = chased.automaton();
        a.add_callback(Some(&read));
        a.add_callback(Some(&live));
        assert_eq!(a.callbacks.borrow().len(), 1);
        a.remove_callback(Some(&live));
        assert!(a.callbacks.borrow().is_empty());
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    const _: fn() = || {
        fn ok<T: Send + Sync>() {}
        ok::<AutomataManagerState>();
        ok::<AutomatonState>();
    };

    #[test]
    fn manager_default_state_is_active() {
        let m = AutomataManager::new();
        assert!(m.rd(|s| s.active));
        assert!(!m.rd(|s| s.paused));
    }

    #[test]
    fn manager_accessor_round_trip() {
        let m = AutomataManager::new();
        m.put_max_count(5);
        m.put_max_count(m.rd(|s| s.max_count) + 1);
        assert_eq!(m.rd(|s| s.max_count), 6);
    }

    #[test]
    fn automaton_accessor_round_trip() {
        let a = Automaton::new(None, PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 });
        a.put_radius(2.5);
        a.put_automata_flags(a.rd(|s| s.automata_flags) | 0x8);
        assert_eq!(a.rd(|s| s.radius), 2.5);
        assert_eq!(a.rd(|s| s.automata_flags) & 0x8, 0x8);
    }
}
