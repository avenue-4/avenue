//! The byte layout of everything that crosses between the host and a wasm guest, and of the records the host
//! keeps: events in, answers and commands out, declarations, queries.
//!
//! Rebuilt from the layout the rewrite's `abi_tests.rs` and `tests/fixtures/{echo,imports}.wat` pin (the original
//! file was lost). The rules:
//!
//! - Everything is little-endian and has no padding. `bool` is one byte (0 or 1, anything else does not decode).
//! - `String` and `Vec<T>` and `[u8]` payloads are a `u32` length (bytes, or elements) followed by the content.
//! - `Option<T>` is a tag byte (0 none, 1 some) and then the `T`. Enums are a tag byte, then the fields of the
//!   variant. Structs are their fields in declaration order. Tuples and arrays are their items in order.
//! - A newtype is its content: `Money(258)` is `02 01 00 00 00 00 00 00`.
//!
//! The wire layout is the module's own; names and method shapes follow what the host crate calls: `encode(&mut Vec)`
//! and `decode(&mut &[u8])`, which advances the slice.

use crate::attachment::Holder;
use crate::camera::{CameraLens, CameraLimits, CameraMode, CameraPose, SunPath};
use crate::command::{Command, MAX_BATCH_DEPTH, MAX_BATCH_OPS, command_tag};
use crate::events::{
    CameraInputEvent, CarInstance, CheatCodeEvent, CitySavedEvent, CommuteTripEvent, DayEvent, DemandEvent,
    EdgeDensityEvent, EdgeTableEvent, JobDoneEvent, KeyEvent, LocaleEvent, MonthEvent, MouseAction, MouseButton,
    MouseInputEvent, PlaceLotEvent, RegionConvertedEvent, ReleaseReason, RoadKind, RoadTile, ScriptCommandEvent,
    SystemAgentEvent, SystemMessageEvent, SystemStepEvent, TickEvent, TrafficDrawEvent, TrafficFrameEvent,
    TrafficNetworkEvent, TripGoalCostEvent, UiActionEvent, VehicleDespawnEvent, VehiclePathEvent, VehicleReleaseEvent,
    VehicleSpawnEvent, WeatherEvent, WeekEvent,
};
use crate::ground::{GroundShape, GroundVertex, UvMap};
use crate::hooks::AgentAnswer;
use crate::registrar::SettingValue;
use crate::render::RenderHint;
use crate::sim::{GridData, GridMap, GridValueKind, MAX_GRID_BYTES};
use crate::types::{
    BuildingTypeId, CellRect, CellXZ, Date, Edge, EventAction, Flow, JobId, JobKind, LotConfigId, Money, NetworkType,
    ObjRef, Scope, SystemId, Tgi, VehicleId, VehicleType, ZoneType,
};
use crate::ui::{HudAnchor, HudSpec, KeybindingSpec, MAX_DEPTH, PanelSpec, TabSpec, ToolbarButtonSpec, UiWidget};
use crate::world::{CellGrid, CellInfo, GRID_CELLS, NetworkKind, NetworkSet, ZoneKind};

/// Why bytes did not decode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WireError {
    /// The input ended before the value did.
    Truncated,
    /// A tag byte that no variant has.
    BadTag(u8),
    /// A string that is not UTF-8.
    BadUtf8,
    /// `from_bytes` found bytes after the value.
    Trailing,
    /// A value whose size passes its cap, or does not match its own header.
    TooLarge,
}

impl std::fmt::Display for WireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WireError::Truncated => f.write_str("the bytes end before the value does"),
            WireError::BadTag(tag) => write!(f, "tag {tag} is not a variant"),
            WireError::BadUtf8 => f.write_str("a string is not UTF-8"),
            WireError::Trailing => f.write_str("bytes follow the value"),
            WireError::TooLarge => f.write_str("a value is over its size cap or does not match its header"),
        }
    }
}

impl std::error::Error for WireError {}

/// A value with a byte layout.
pub trait Wire: Sized {
    /// Appends the value's bytes.
    fn encode(&self, out: &mut Vec<u8>);
    /// Reads a value from the front of `input` and advances it past the bytes used.
    ///
    /// # Errors
    /// `WireError` when the bytes are short or name a variant that does not exist.
    fn decode(input: &mut &[u8]) -> Result<Self, WireError>;
}

/// The bytes of a value.
#[must_use]
pub fn to_bytes<T: Wire>(value: &T) -> Vec<u8> {
    let mut out = Vec::new();
    value.encode(&mut out);
    out
}

/// The value the bytes hold, all of them.
///
/// # Errors
/// `WireError` when they do not decode, or when bytes are left after the value.
pub fn from_bytes<T: Wire>(bytes: &[u8]) -> Result<T, WireError> {
    let mut input = bytes;
    let value = T::decode(&mut input)?;
    if input.is_empty() { Ok(value) } else { Err(WireError::Trailing) }
}

fn take<'a>(input: &mut &'a [u8], count: usize) -> Result<&'a [u8], WireError> {
    if input.len() < count {
        return Err(WireError::Truncated);
    }
    let (head, tail) = input.split_at(count);
    *input = tail;
    Ok(head)
}

/// The most items a list decode reserves before it has read them.
const RESERVE_ITEMS: usize = 4096;

impl<T: Wire> Wire for Box<T> {
    fn encode(&self, out: &mut Vec<u8>) {
        (**self).encode(out);
    }
    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        Ok(Box::new(T::decode(input)?))
    }
}

macro_rules! wire_number {
    ($($t:ty),*) => {$(
        impl Wire for $t {
            fn encode(&self, out: &mut Vec<u8>) {
                out.extend_from_slice(&self.to_le_bytes());
            }
            fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
                let bytes = take(input, std::mem::size_of::<$t>())?;
                Ok(<$t>::from_le_bytes(bytes.try_into().map_err(|_| WireError::Truncated)?))
            }
        }
    )*};
}

wire_number!(u8, u16, u32, u64, i8, i16, i32, i64, f32, f64);

impl Wire for bool {
    fn encode(&self, out: &mut Vec<u8>) {
        out.push(u8::from(*self));
    }
    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        match u8::decode(input)? {
            0 => Ok(false),
            1 => Ok(true),
            tag => Err(WireError::BadTag(tag)),
        }
    }
}

/// The length prefix of a string or a list.
fn encode_len(len: usize, out: &mut Vec<u8>) {
    // A list over u32::MAX items cannot be built in a guest's memory; the host never makes one.
    u32::try_from(len).unwrap_or(u32::MAX).encode(out);
}

impl Wire for String {
    fn encode(&self, out: &mut Vec<u8>) {
        encode_len(self.len(), out);
        out.extend_from_slice(self.as_bytes());
    }
    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        let len = u32::decode(input)?;
        let bytes = take(input, usize::try_from(len).map_err(|_| WireError::Truncated)?)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| WireError::BadUtf8)
    }
}

impl<T: Wire> Wire for Vec<T> {
    fn encode(&self, out: &mut Vec<u8>) {
        encode_len(self.len(), out);
        for item in self {
            item.encode(out);
        }
    }
    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        let count = usize::try_from(u32::decode(input)?).map_err(|_| WireError::Truncated)?;
        // Every item takes at least a byte unless it is zero-sized on the wire; do not trust the count for the
        // allocation, and never reserve more than a modest number of (possibly large) items up front.
        let mut items = Vec::with_capacity(count.min(input.len()).min(RESERVE_ITEMS));
        for _ in 0..count {
            items.push(T::decode(input)?);
        }
        Ok(items)
    }
}

impl<T: Wire> Wire for Option<T> {
    fn encode(&self, out: &mut Vec<u8>) {
        match self {
            None => out.push(0),
            Some(value) => {
                out.push(1);
                value.encode(out);
            }
        }
    }
    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        match u8::decode(input)? {
            0 => Ok(None),
            1 => Ok(Some(T::decode(input)?)),
            tag => Err(WireError::BadTag(tag)),
        }
    }
}

impl<T: Wire, const N: usize> Wire for [T; N] {
    fn encode(&self, out: &mut Vec<u8>) {
        for item in self {
            item.encode(out);
        }
    }
    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        let mut items = Vec::with_capacity(N);
        for _ in 0..N {
            items.push(T::decode(input)?);
        }
        items.try_into().map_err(|_| WireError::Truncated)
    }
}

macro_rules! wire_tuple {
    ($($name:ident $index:tt),+) => {
        impl<$($name: Wire),+> Wire for ($($name,)+) {
            fn encode(&self, out: &mut Vec<u8>) {
                $(self.$index.encode(out);)+
            }
            fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
                Ok(($($name::decode(input)?,)+))
            }
        }
    };
}

wire_tuple!(A 0, B 1);
wire_tuple!(A 0, B 1, C 2);

/// A struct with public fields: the fields in declaration order.
macro_rules! wire_struct {
    ($t:ident { $($field:ident),+ $(,)? }) => {
        impl $crate::wire::Wire for $t {
            fn encode(&self, out: &mut Vec<u8>) {
                $($crate::wire::Wire::encode(&self.$field, out);)+
            }
            fn decode(input: &mut &[u8]) -> Result<Self, $crate::wire::WireError> {
                Ok($t { $($field: $crate::wire::Wire::decode(input)?),+ })
            }
        }
    };
}

/// A tuple struct over one wire value: that value.
macro_rules! wire_newtype {
    ($($t:ident($inner:ty)),* $(,)?) => {$(
        impl Wire for $t {
            fn encode(&self, out: &mut Vec<u8>) {
                self.0.encode(out);
            }
            fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
                Ok($t(<$inner>::decode(input)?))
            }
        }
    )*};
}

/// A fieldless enum: one tag byte, the variant's position in the list.
macro_rules! wire_tag {
    ($t:ident { $($variant:ident = $tag:literal),+ $(,)? }) => {
        impl $crate::wire::Wire for $t {
            fn encode(&self, out: &mut Vec<u8>) {
                out.push(match self { $($t::$variant => $tag),+ });
            }
            fn decode(input: &mut &[u8]) -> Result<Self, $crate::wire::WireError> {
                match <u8 as $crate::wire::Wire>::decode(input)? {
                    $($tag => Ok($t::$variant),)+
                    tag => Err($crate::wire::WireError::BadTag(tag)),
                }
            }
        }
    };
}

/// An enum with fields: a tag byte, then the fields of the variant in the order listed here. A variant is written
/// `tag => Name`, `tag => Name(a, b)` or `tag => Name { x, y }`.
macro_rules! wire_enum {
    ($t:ident { $($tag:literal => $variant:ident $(($($item:ident),+))? $({ $($field:ident),+ $(,)? })?),+ $(,)? }) => {
        impl $crate::wire::Wire for $t {
            fn encode(&self, out: &mut Vec<u8>) {
                match self {
                    $($t::$variant $(($($item),+))? $({ $($field),+ })? => {
                        out.push($tag);
                        $($($crate::wire::Wire::encode($item, out);)+)?
                        $($($crate::wire::Wire::encode($field, out);)+)?
                    })+
                }
            }
            fn decode(input: &mut &[u8]) -> Result<Self, $crate::wire::WireError> {
                match <u8 as $crate::wire::Wire>::decode(input)? {
                    $($tag => Ok($t::$variant
                        $(($({
                            let $item = $crate::wire::Wire::decode(input)?;
                            $item
                        }),+))?
                        $({ $($field: $crate::wire::Wire::decode(input)?),+ })?
                    ),)+
                    tag => Err($crate::wire::WireError::BadTag(tag)),
                }
            }
        }
    };
}

pub(crate) use {wire_enum, wire_struct, wire_tag};

wire_struct!(Tgi { type_id, group_id, instance_id });

wire_newtype!(
    Money(i64),
    VehicleId(u64),
    LotConfigId(u32),
    BuildingTypeId(u32),
    VehicleType(u32),
    NetworkType(u32),
    ZoneType(u32),
    SystemId(u32),
    JobKind(u32),
    JobId(u32),
);

impl Wire for ObjRef {
    fn encode(&self, out: &mut Vec<u8>) {
        self.raw().encode(out);
    }
    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        Ok(ObjRef::from_raw(u64::decode(input)?))
    }
}

wire_struct!(CellXZ { x, z });
wire_struct!(GroundVertex { x, z, rgba });
wire_struct!(UvMap { scale_m, turns, offset });
wire_struct!(GroundShape { order, texture, uv, vertices, indices });
wire_struct!(CellRect { x0, z0, x1, z1 });
wire_struct!(Date { day_number, day, month, year });
wire_tag!(Edge { West = 0, North = 1, East = 2, South = 3 });
wire_tag!(Flow { Continue = 0, Cancel = 1 });
wire_tag!(AgentAnswer { Done = 0, More = 1 });
wire_tag!(ReleaseReason { Lifespan = 0, Recall = 1, Offscreen = 2 });
wire_tag!(RoadKind { Street = 0, Road = 1, OneWay = 2, Avenue = 3, Highway = 4, GroundHighway = 5, Ramp = 6 });

impl Wire for SettingValue {
    fn encode(&self, out: &mut Vec<u8>) {
        match self {
            SettingValue::Bool(v) => {
                out.push(0);
                v.encode(out);
            }
            SettingValue::Int(v) => {
                out.push(1);
                v.encode(out);
            }
            SettingValue::Float(v) => {
                out.push(2);
                v.encode(out);
            }
            SettingValue::Text(v) => {
                out.push(3);
                v.encode(out);
            }
        }
    }
    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        match u8::decode(input)? {
            0 => Ok(SettingValue::Bool(bool::decode(input)?)),
            1 => Ok(SettingValue::Int(i64::decode(input)?)),
            2 => Ok(SettingValue::Float(f64::decode(input)?)),
            3 => Ok(SettingValue::Text(String::decode(input)?)),
            tag => Err(WireError::BadTag(tag)),
        }
    }
}

impl Wire for Holder {
    fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Holder::City => out.push(0),
            Holder::Lot(object) => {
                out.push(1);
                object.encode(out);
            }
            Holder::Occupant(object) => {
                out.push(2);
                object.encode(out);
            }
        }
    }
    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        match u8::decode(input)? {
            0 => Ok(Holder::City),
            1 => Ok(Holder::Lot(ObjRef::decode(input)?)),
            2 => Ok(Holder::Occupant(ObjRef::decode(input)?)),
            tag => Err(WireError::BadTag(tag)),
        }
    }
}

/// A string's bytes, as `String` encodes them, without copying it first.
pub(crate) fn encode_str(text: &str, out: &mut Vec<u8>) {
    encode_len(text.len(), out);
    out.extend_from_slice(text.as_bytes());
}

impl Wire for RenderHint {
    fn encode(&self, out: &mut Vec<u8>) {
        match self {
            RenderHint::VehicleFadeDistance(metres) => {
                out.push(0);
                metres.encode(out);
            }
            RenderHint::MaxAutomataVehicles(count) => {
                out.push(1);
                count.encode(out);
            }
            RenderHint::TexturePoolMb(mib) => {
                out.push(2);
                mib.encode(out);
            }
            RenderHint::LabelCacheMb(mib) => {
                out.push(3);
                mib.encode(out);
            }
            RenderHint::PauseSimOnScroll(on) => {
                out.push(4);
                on.encode(out);
            }
            RenderHint::ZoomLodBias(bias) => {
                out.push(5);
                bias.encode(out);
            }
            RenderHint::CasStrength(percent) => {
                out.push(6);
                percent.encode(out);
            }
            RenderHint::Anisotropy(level) => {
                out.push(7);
                level.encode(out);
            }
        }
    }
    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        match u8::decode(input)? {
            0 => Ok(RenderHint::VehicleFadeDistance(f32::decode(input)?)),
            1 => Ok(RenderHint::MaxAutomataVehicles(u32::decode(input)?)),
            2 => Ok(RenderHint::TexturePoolMb(u32::decode(input)?)),
            3 => Ok(RenderHint::LabelCacheMb(u32::decode(input)?)),
            4 => Ok(RenderHint::PauseSimOnScroll(bool::decode(input)?)),
            5 => Ok(RenderHint::ZoomLodBias(i8::decode(input)?)),
            6 => Ok(RenderHint::CasStrength(u8::decode(input)?)),
            7 => Ok(RenderHint::Anisotropy(u8::decode(input)?)),
            tag => Err(WireError::BadTag(tag)),
        }
    }
}

impl Wire for Command {
    fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Command::Batch(commands) => {
                out.push(command_tag::BATCH);
                commands.encode(out);
            }
            Command::Lots(command) => tagged(command_tag::LOTS, command, out),
            Command::Network(command) => tagged(command_tag::NETWORK, command, out),
            Command::Terrain(command) => tagged(command_tag::TERRAIN, command, out),
            Command::Ground(command) => tagged(command_tag::GROUND, command, out),
            Command::Overlay(command) => tagged(command_tag::OVERLAY, command, out),
            Command::Economy(command) => tagged(command_tag::ECONOMY, command, out),
            Command::Camera(command) => tagged(command_tag::CAMERA, command, out),
            Command::Ui(command) => tagged(command_tag::UI, command, out),
            Command::Env(command) => tagged(command_tag::ENV, command, out),
            Command::Audio(command) => tagged(command_tag::AUDIO, command, out),
            Command::Tool(command) => tagged(command_tag::TOOL, command, out),
            Command::Cheat(command) => tagged(command_tag::CHEAT, command, out),
            Command::Region(command) => tagged(command_tag::REGION, command, out),
            Command::Resources(command) => tagged(command_tag::RESOURCES, command, out),
            Command::Export(command) => tagged(command_tag::EXPORT, command, out),
            Command::Storage(command) => tagged(command_tag::STORAGE, command, out),
            Command::Log(command) => tagged(command_tag::LOG, command, out),
            Command::System { system, command, arguments } => {
                out.push(command_tag::SYSTEM);
                system.encode(out);
                command.encode(out);
                arguments.encode(out);
            }
            Command::Rules(command) => tagged(command_tag::RULES, command, out),
            Command::WorldEdit(command) => tagged(command_tag::WORLD_EDIT, command, out),
            Command::Job(command) => tagged(command_tag::JOB, command, out),
            Command::Interface(command) => tagged(command_tag::INTERFACE, command, out),
        }
    }
    /// A [`Command::Batch`] decodes only within [`MAX_BATCH_DEPTH`] and [`MAX_BATCH_OPS`] (`TooLarge` past them),
    /// so a guest cannot make the host recurse or allocate without bound.
    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        decode_command(input, 0, &mut 0)
    }
}

/// A command group: its top-level tag, then the group's own tag and fields.
fn tagged<T: Wire>(tag: u8, command: &T, out: &mut Vec<u8>) {
    out.push(tag);
    command.encode(out);
}

/// One command at `depth` batches deep; `ops` counts the commands inside batches so far.
fn decode_command(input: &mut &[u8], depth: usize, ops: &mut usize) -> Result<Command, WireError> {
    match u8::decode(input)? {
        command_tag::BATCH => {
            if depth >= MAX_BATCH_DEPTH {
                return Err(WireError::TooLarge);
            }
            let count = usize::try_from(u32::decode(input)?).map_err(|_| WireError::Truncated)?;
            *ops = ops.saturating_add(count);
            if *ops > MAX_BATCH_OPS {
                return Err(WireError::TooLarge);
            }
            let mut commands = Vec::with_capacity(count.min(input.len()).min(RESERVE_ITEMS));
            for _ in 0..count {
                commands.push(decode_command(input, depth + 1, ops)?);
            }
            Ok(Command::Batch(commands))
        }
        command_tag::LOTS => Ok(Command::Lots(Wire::decode(input)?)),
        command_tag::NETWORK => Ok(Command::Network(Wire::decode(input)?)),
        command_tag::TERRAIN => Ok(Command::Terrain(Wire::decode(input)?)),
        command_tag::GROUND => Ok(Command::Ground(Wire::decode(input)?)),
        command_tag::OVERLAY => Ok(Command::Overlay(Wire::decode(input)?)),
        command_tag::ECONOMY => Ok(Command::Economy(Wire::decode(input)?)),
        command_tag::CAMERA => Ok(Command::Camera(Wire::decode(input)?)),
        command_tag::UI => Ok(Command::Ui(Wire::decode(input)?)),
        command_tag::ENV => Ok(Command::Env(Wire::decode(input)?)),
        command_tag::AUDIO => Ok(Command::Audio(Wire::decode(input)?)),
        command_tag::TOOL => Ok(Command::Tool(Wire::decode(input)?)),
        command_tag::CHEAT => Ok(Command::Cheat(Wire::decode(input)?)),
        command_tag::REGION => Ok(Command::Region(Wire::decode(input)?)),
        command_tag::RESOURCES => Ok(Command::Resources(Wire::decode(input)?)),
        command_tag::EXPORT => Ok(Command::Export(Wire::decode(input)?)),
        command_tag::STORAGE => Ok(Command::Storage(Wire::decode(input)?)),
        command_tag::LOG => Ok(Command::Log(Wire::decode(input)?)),
        command_tag::SYSTEM => Ok(Command::System {
            system: SystemId::decode(input)?,
            command: u32::decode(input)?,
            arguments: Vec::decode(input)?,
        }),
        command_tag::RULES => Ok(Command::Rules(Wire::decode(input)?)),
        command_tag::WORLD_EDIT => Ok(Command::WorldEdit(Wire::decode(input)?)),
        command_tag::JOB => Ok(Command::Job(Wire::decode(input)?)),
        command_tag::INTERFACE => Ok(Command::Interface(Wire::decode(input)?)),
        tag => Err(WireError::BadTag(tag)),
    }
}

wire_tag!(GridMap {
    LandValue = 0,
    Crime = 1,
    AirPollution = 2,
    WaterPollution = 3,
    GarbagePollution = 4,
    RadiationPollution = 5,
    Traffic = 6,
    Flammability = 7,
    Power = 8,
    Water = 9,
    FireCoverage = 10,
    PoliceCoverage = 11,
});
wire_tag!(GridValueKind { U8 = 0, I8 = 1, I16 = 2, U16 = 3, F32 = 4 });
wire_tag!(CameraMode { Classic = 0, Free = 1, Orthographic = 2 });
wire_struct!(CameraPose { target, distance, yaw, pitch, roll, zoom_stage, zoom_mult });
wire_struct!(CameraLens { fov_y_deg, near, far });
wire_struct!(SunPath { sunrise, noon, sunset, twilight_hours, peak_elevation_deg, rise_heading_deg });
wire_struct!(CameraLimits { pitch_min_deg, pitch_max_deg, dist_min, dist_max, target_bounds });
wire_tag!(EventAction { Pass = 0, Consume = 1 });
wire_tag!(Scope { City = 0, Region = 1 });
wire_tag!(MouseButton { Left = 0, Right = 1, Middle = 2, X1 = 3, X2 = 4 });
wire_tag!(MouseAction { Down = 0, Up = 1, Move = 2, Wheel = 3 });
wire_tag!(HudAnchor { TopLeft = 0, Top = 1, TopRight = 2, BottomLeft = 3, Bottom = 4, BottomRight = 5 });

/// A tag byte, then the variant's fields; a `Row` is its widgets as a `Vec`. Rows nested deeper than
/// [`MAX_DEPTH`] do not decode (`TooLarge`), so a guest cannot make the host recurse without bound.
impl Wire for UiWidget {
    fn encode(&self, out: &mut Vec<u8>) {
        match self {
            UiWidget::Label { id, text } => {
                out.push(0);
                id.encode(out);
                text.encode(out);
            }
            UiWidget::Button { id, label } => {
                out.push(1);
                id.encode(out);
                label.encode(out);
            }
            UiWidget::Toggle { id, label, value } => {
                out.push(2);
                id.encode(out);
                label.encode(out);
                value.encode(out);
            }
            UiWidget::Slider { id, label, min, max, step, value } => {
                out.push(3);
                id.encode(out);
                label.encode(out);
                min.encode(out);
                max.encode(out);
                step.encode(out);
                value.encode(out);
            }
            UiWidget::Separator => out.push(4),
            UiWidget::Row(children) => {
                out.push(5);
                children.encode(out);
            }
            UiWidget::TextInput { id, label, value, max_len } => {
                out.push(6);
                id.encode(out);
                label.encode(out);
                value.encode(out);
                max_len.encode(out);
            }
            UiWidget::Choice { id, label, options, selected } => {
                out.push(7);
                id.encode(out);
                label.encode(out);
                options.encode(out);
                selected.encode(out);
            }
            UiWidget::Progress { id, label, value } => {
                out.push(8);
                id.encode(out);
                label.encode(out);
                value.encode(out);
            }
            UiWidget::Table { id, columns, rows } => {
                out.push(9);
                id.encode(out);
                columns.encode(out);
                rows.encode(out);
            }
            UiWidget::Icon { id, icon, tooltip } => {
                out.push(10);
                id.encode(out);
                icon.encode(out);
                tooltip.encode(out);
            }
            UiWidget::Swatch { id, label, rgba } => {
                out.push(11);
                id.encode(out);
                label.encode(out);
                rgba.encode(out);
            }
        }
    }
    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        decode_widget(input, 0)
    }
}

fn decode_widget(input: &mut &[u8], depth: usize) -> Result<UiWidget, WireError> {
    match u8::decode(input)? {
        0 => Ok(UiWidget::Label { id: String::decode(input)?, text: String::decode(input)? }),
        1 => Ok(UiWidget::Button { id: String::decode(input)?, label: String::decode(input)? }),
        2 => Ok(UiWidget::Toggle {
            id: String::decode(input)?,
            label: String::decode(input)?,
            value: bool::decode(input)?,
        }),
        3 => Ok(UiWidget::Slider {
            id: String::decode(input)?,
            label: String::decode(input)?,
            min: f32::decode(input)?,
            max: f32::decode(input)?,
            step: f32::decode(input)?,
            value: f32::decode(input)?,
        }),
        4 => Ok(UiWidget::Separator),
        5 => {
            if depth >= MAX_DEPTH {
                return Err(WireError::TooLarge);
            }
            let count = usize::try_from(u32::decode(input)?).map_err(|_| WireError::Truncated)?;
            let mut children = Vec::with_capacity(count.min(input.len()));
            for _ in 0..count {
                children.push(decode_widget(input, depth + 1)?);
            }
            Ok(UiWidget::Row(children))
        }
        6 => Ok(UiWidget::TextInput {
            id: String::decode(input)?,
            label: String::decode(input)?,
            value: String::decode(input)?,
            max_len: u16::decode(input)?,
        }),
        7 => Ok(UiWidget::Choice {
            id: String::decode(input)?,
            label: String::decode(input)?,
            options: Vec::decode(input)?,
            selected: u16::decode(input)?,
        }),
        8 => Ok(UiWidget::Progress {
            id: String::decode(input)?,
            label: String::decode(input)?,
            value: f32::decode(input)?,
        }),
        9 => {
            Ok(UiWidget::Table { id: String::decode(input)?, columns: Vec::decode(input)?, rows: Vec::decode(input)? })
        }
        10 => Ok(UiWidget::Icon {
            id: String::decode(input)?,
            icon: Tgi::decode(input)?,
            tooltip: String::decode(input)?,
        }),
        11 => Ok(UiWidget::Swatch {
            id: String::decode(input)?,
            label: String::decode(input)?,
            rgba: <[u8; 4]>::decode(input)?,
        }),
        tag => Err(WireError::BadTag(tag)),
    }
}

wire_struct!(TabSpec { id, title, widgets });
wire_struct!(PanelSpec { id, title, tabs, width, height, open });
wire_struct!(HudSpec { id, anchor, widgets });
wire_struct!(ToolbarButtonSpec { id, label, tooltip, icon_tgi });
wire_struct!(KeybindingSpec { id, key, modifiers, label });

/// `width`, `height`, `tract_shift`, `kind`, then the bytes as a `Vec<u8>`. The decode checks the length the
/// header implies against [`MAX_GRID_BYTES`] and against the bytes' own prefix before it copies anything.
impl Wire for GridData {
    fn encode(&self, out: &mut Vec<u8>) {
        self.width().encode(out);
        self.height().encode(out);
        self.tract_shift().encode(out);
        self.kind().encode(out);
        encode_len(self.bytes().len(), out);
        out.extend_from_slice(self.bytes());
    }
    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        let width = u32::decode(input)?;
        let height = u32::decode(input)?;
        let tract_shift = u8::decode(input)?;
        let kind = GridValueKind::decode(input)?;
        let len = usize::try_from(u32::decode(input)?).map_err(|_| WireError::Truncated)?;
        // The per-kind cap is `GridData::new`'s; this one stops the copy of anything no kind may hold.
        if len > MAX_GRID_BYTES {
            return Err(WireError::TooLarge);
        }
        let bytes = take(input, len)?.to_vec();
        GridData::new(width, height, tract_shift, kind, bytes).ok_or(WireError::TooLarge)
    }
}

/// A fieldless enum with an `index` / `from_index` pair: one tag byte, its index.
macro_rules! wire_indexed {
    ($($t:ident),+ $(,)?) => {$(
        impl Wire for $t {
            fn encode(&self, out: &mut Vec<u8>) {
                out.push(self.index());
            }
            fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
                let tag = u8::decode(input)?;
                $t::from_index(tag).ok_or(WireError::BadTag(tag))
            }
        }
    )+};
}

wire_indexed!(NetworkKind, ZoneKind);

/// The set's bits as a `u16`; bits past the last network do not decode.
impl Wire for NetworkSet {
    fn encode(&self, out: &mut Vec<u8>) {
        self.bits().encode(out);
    }
    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        let bits = u16::decode(input)?;
        let set = NetworkSet::from_bits(bits);
        if set.bits() == bits { Ok(set) } else { Err(WireError::TooLarge) }
    }
}

/// The byte of [`CellInfo`]'s flags: bit 0 water, bit 1 a lot.
const CELL_WATER: u8 = 1;
const CELL_LOT: u8 = 2;

/// Four bytes: the networks (`u16`), the zone's tag and a flags byte (bit 0 water, bit 1 a lot; any other bit does
/// not decode).
impl Wire for CellInfo {
    fn encode(&self, out: &mut Vec<u8>) {
        self.networks.encode(out);
        self.zone.encode(out);
        out.push(if self.is_water { CELL_WATER } else { 0 } | if self.is_occupied_lot { CELL_LOT } else { 0 });
    }
    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        let networks = NetworkSet::decode(input)?;
        let zone = ZoneKind::decode(input)?;
        let flags = u8::decode(input)?;
        if flags & !(CELL_WATER | CELL_LOT) != 0 {
            return Err(WireError::BadTag(flags));
        }
        Ok(CellInfo { networks, zone, is_water: flags & CELL_WATER != 0, is_occupied_lot: flags & CELL_LOT != 0 })
    }
}

/// `origin`, `width`, `height`, then the cells as a `Vec<CellInfo>`. The decode checks the count the header
/// implies against [`GRID_CELLS`] and against the list's own prefix before it reads a cell.
impl Wire for CellGrid {
    fn encode(&self, out: &mut Vec<u8>) {
        self.origin().encode(out);
        self.width().encode(out);
        self.height().encode(out);
        encode_len(self.cells().len(), out);
        for cell in self.cells() {
            cell.encode(out);
        }
    }
    fn decode(input: &mut &[u8]) -> Result<Self, WireError> {
        let origin = CellXZ::decode(input)?;
        let width = u32::decode(input)?;
        let height = u32::decode(input)?;
        let count = usize::try_from(u32::decode(input)?).map_err(|_| WireError::Truncated)?;
        if count > GRID_CELLS || crate::world::cell_count(width, height) != Some(count) {
            return Err(WireError::TooLarge);
        }
        let mut cells = Vec::with_capacity(count.min(input.len()));
        for _ in 0..count {
            cells.push(CellInfo::decode(input)?);
        }
        CellGrid::new(origin, width, height, cells).ok_or(WireError::TooLarge)
    }
}

wire_struct!(RoadTile { cell, kind, turns, elevated });
wire_struct!(CarInstance { id, x, z, lift, heading, style, parked, tint });

wire_struct!(TickEvent { date, speed });
wire_struct!(DayEvent { date });
wire_struct!(MonthEvent { date });
wire_struct!(PlaceLotEvent { lot, cell, zone });
wire_struct!(VehicleSpawnEvent { cell, layer, path_type, edge, lane, density });
wire_struct!(VehiclePathEvent { vehicle, cell, path_type, entry, key });
wire_struct!(VehicleReleaseEvent { vehicle, cell, layer, path_type, reason });
wire_struct!(VehicleDespawnEvent { vehicle, cell, path_type, immediate });
wire_struct!(CommuteTripEvent { origin, destination, found, route, modes, commuters, cost });
wire_struct!(TripGoalCostEvent { origin, destination, route, modes, commuters, cost });
wire_struct!(EdgeDensityEvent { cell, from, to, travel, both });
wire_struct!(TrafficNetworkEvent { cells, tiles, connections });
wire_struct!(TrafficFrameEvent { seconds, view });
wire_struct!(TrafficDrawEvent { view });
wire_struct!(ScriptCommandEvent { name, arguments });
wire_struct!(JobDoneEvent { job, kind, output, late_ticks });
wire_struct!(SystemStepEvent { system, date });
wire_struct!(SystemAgentEvent { system, agent });
wire_struct!(SystemMessageEvent { system, message });
wire_struct!(CameraInputEvent { seconds, paused, scope });
wire_struct!(KeyEvent { code, modifiers, pressed, held, repeat, scope });
wire_struct!(UiActionEvent { action, id, value, scope });
wire_struct!(MouseInputEvent { button, action, x, y, dx, dy, wheel_delta, modifiers, scope });
wire_struct!(CheatCodeEvent { code, args });
wire_struct!(WeekEvent { date });
wire_struct!(CitySavedEvent { ok });
wire_struct!(RegionConvertedEvent { tiles, ok });
wire_struct!(WeatherEvent { date, season, temperature, humidity, wind });
wire_struct!(DemandEvent { date });
wire_struct!(LocaleEvent { tag });
wire_struct!(EdgeTableEvent { cell, travel });

#[cfg(test)]
mod world_tests {
    use super::*;
    use crate::command::{CameraCommand, GroundCommand, LotCommand, NetworkCommand, StorageCommand};

    fn round_trip<T: Wire + PartialEq + std::fmt::Debug>(value: &T) -> Vec<u8> {
        let bytes = to_bytes(value);
        assert_eq!(from_bytes::<T>(&bytes).as_ref(), Ok(value));
        bytes
    }

    /// Behaviour: the two build commands cross the wire unchanged, under their group tags.
    /// Why: port-only; a wasm mod's command is decoded by the host from exactly these bytes.
    #[test]
    fn the_build_commands_round_trip() {
        let drag = Command::Network(NetworkCommand::Drag {
            kind: NetworkKind::OneWayRoad,
            from: CellXZ { x: 1, z: -2 },
            to: CellXZ { x: 258, z: 3 },
        });
        let bytes = round_trip(&drag);
        assert_eq!(bytes, [2, 0, 10, 1, 0, 0, 0, 0xfe, 0xff, 0xff, 0xff, 2, 1, 0, 0, 3, 0, 0, 0]);
        let zone = Command::Lots(LotCommand::PlaceZoneCells {
            zone: ZoneKind::ResidentialMedium,
            cells: vec![CellXZ { x: 4, z: 5 }, CellXZ { x: 4, z: 6 }],
            auto_streets: false,
        });
        let bytes = round_trip(&zone);
        assert_eq!(bytes[..6], [1, 8, 2, 2, 0, 0]);
        assert_eq!(bytes.last(), Some(&0));
        round_trip(&Command::Lots(LotCommand::PlaceZoneCells {
            zone: ZoneKind::None,
            cells: Vec::new(),
            auto_streets: true,
        }));
    }

    /// Behaviour: a sun path and the game's sun back (`None`) survive the wire with their tag.
    #[test]
    fn sun_paths_cross_the_wire() {
        let path = SunPath {
            sunrise: 6.0,
            noon: 11.0,
            sunset: 18.5,
            twilight_hours: 1.0,
            peak_elevation_deg: 55.0,
            rise_heading_deg: 30.0,
        };
        let bytes = round_trip(&Command::Camera(CameraCommand::SetSunPath(Some(path))));
        assert_eq!(bytes[..3], [7, 6, 1]);
        assert_eq!(bytes.len(), 3 + 24);
        assert_eq!(round_trip(&Command::Camera(CameraCommand::SetSunPath(None))), [7, 6, 0]);
    }

    /// Behaviour: the ground shape commands keep their group and tags, and a shape is its fields in order.
    /// Why: port-only; a wasm mod's command is decoded by the host from exactly these bytes.
    #[test]
    fn the_ground_shape_commands_round_trip() {
        let shape = GroundShape {
            order: -1,
            texture: Some((1, 2, 3)),
            uv: UvMap { scale_m: 16.0, turns: 0.25, offset: [0.5, 1.0] },
            vertices: vec![GroundVertex { x: 1.0, z: 2.0, rgba: [10, 20, 30, 40] }],
            indices: vec![0, 0, 258],
        };
        let bytes = round_trip(&Command::Ground(GroundCommand::SetShape { id: 7, shape: shape.clone() }));
        #[rustfmt::skip]
        let pinned = [
            4, 0, 7, 0, 0, 0, // group, tag, id
            0xff, 0xff, 0xff, 0xff, // order
            1, 1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0, // texture
            0, 0, 0x80, 0x41, 0, 0, 0x80, 0x3e, 0, 0, 0, 0x3f, 0, 0, 0x80, 0x3f, // scale, turns, offset
            1, 0, 0, 0, 0, 0, 0x80, 0x3f, 0, 0, 0, 0x40, 10, 20, 30, 40, // vertices
            3, 0, 0, 0, 0, 0, 0, 0, 2, 1, // indices
        ];
        assert_eq!(bytes, pinned);
        round_trip(&Command::Ground(GroundCommand::SetShape {
            id: u32::MAX,
            shape: GroundShape { texture: None, ..shape },
        }));
        assert_eq!(round_trip(&Command::Ground(GroundCommand::ClearShape { id: 258 })), [4, 1, 2, 1, 0, 0]);
        assert_eq!(round_trip(&Command::Ground(GroundCommand::ClearShapes)), [4, 2]);
        assert_eq!(from_bytes::<Command>(&bytes[..bytes.len() - 1]), Err(WireError::Truncated));
    }

    /// Behaviour: the lot zone and auto save commands keep their group tags.
    /// Why: port-only; a wasm mod's command is decoded by the host from exactly these bytes.
    #[test]
    fn the_lot_zone_and_auto_save_commands_round_trip() {
        let lot = Command::Lots(LotCommand::SetZone {
            cell_x: 258,
            cell_z: -2,
            zone: ZoneKind::Plopped.index(),
            historical: true,
        });
        assert_eq!(round_trip(&lot), [1, 7, 2, 1, 0, 0, 0xfe, 0xff, 0xff, 0xff, 15, 1]);
        assert_eq!(round_trip(&Command::Storage(StorageCommand::RequestAutoSave)), [16, 2]);
        assert_eq!(from_bytes::<Command>(&[1, 7, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2]), Err(WireError::BadTag(2)));
        assert_eq!(from_bytes::<Command>(&[16, 2, 0]), Err(WireError::Trailing));
    }

    /// Behaviour: a kind or zone tag past the list, and a command cut short, do not decode.
    #[test]
    fn bad_build_commands_do_not_decode() {
        assert_eq!(from_bytes::<NetworkKind>(&[13]), Err(WireError::BadTag(13)));
        assert_eq!(from_bytes::<ZoneKind>(&[16]), Err(WireError::BadTag(16)));
        assert_eq!(from_bytes::<Command>(&[2, 0, 0, 1, 0, 0, 0]), Err(WireError::Truncated));
        assert_eq!(from_bytes::<Command>(&[1, 8, 1, 9, 0, 0, 0, 0]), Err(WireError::Truncated));
        assert_eq!(from_bytes::<Command>(&[23]), Err(WireError::BadTag(23)));
    }

    /// Behaviour: a cell is four bytes and a grid is its header and its cells; both round trip.
    #[test]
    fn a_cell_grid_round_trips() {
        let road = CellInfo {
            networks: NetworkSet::EMPTY.with(NetworkKind::Road).with(NetworkKind::Pipe),
            zone: ZoneKind::CommercialHigh,
            is_water: false,
            is_occupied_lot: true,
        };
        assert_eq!(round_trip(&road), [0x11, 0, 6, 2]);
        let water = CellInfo { is_water: true, ..CellInfo::default() };
        let grid = CellGrid::new(CellXZ { x: 7, z: 9 }, 2, 1, vec![road, water]).expect("two cells");
        let bytes = round_trip(&grid);
        assert_eq!(bytes.len(), 8 + 4 + 4 + 4 + 2 * 4);
        round_trip(&Some(grid));
        round_trip(&None::<CellGrid>);
        round_trip(&Some(CellXZ { x: -1, z: 4 }));
    }

    /// Behaviour: a grid whose header does not match its cells, or passes the cap, fails before it allocates; a
    /// cell with unknown flag or network bits fails.
    #[test]
    fn a_bad_cell_grid_does_not_decode() {
        let mut bytes = Vec::new();
        CellXZ::default().encode(&mut bytes);
        2u32.encode(&mut bytes);
        2u32.encode(&mut bytes);
        3u32.encode(&mut bytes);
        assert_eq!(from_bytes::<CellGrid>(&bytes), Err(WireError::TooLarge));
        let mut huge = Vec::new();
        CellXZ::default().encode(&mut huge);
        u32::MAX.encode(&mut huge);
        u32::MAX.encode(&mut huge);
        u32::MAX.encode(&mut huge);
        assert_eq!(from_bytes::<CellGrid>(&huge), Err(WireError::TooLarge));
        assert_eq!(from_bytes::<CellInfo>(&[0, 0, 0, 4]), Err(WireError::BadTag(4)));
        assert_eq!(from_bytes::<CellInfo>(&[0, 0x20, 0, 0]), Err(WireError::TooLarge));
        let mut short = Vec::new();
        CellXZ::default().encode(&mut short);
        1u32.encode(&mut short);
        1u32.encode(&mut short);
        1u32.encode(&mut short);
        assert_eq!(from_bytes::<CellGrid>(&short), Err(WireError::Truncated));
    }
}
