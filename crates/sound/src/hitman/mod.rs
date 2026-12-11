//! `HitMan`: the scripting layer of
//! the sound module.
//!
//! - [`hitman::HitMan`] (cHitMan, service 455927409): track data blocks
//!   (.hit bytecode), sems, duck map, sequence and control groups, DB
//!   segments, type → group associations, random numbers, the track flow
//!   error handler.
//! - [`track::HitTrackPlayer`] (cHitTrackPlayer): the bytecode VM (97 opcode
//!   slots, see [`opcodes`]), its register sets, fades, waits, sources.
//! - [`channel::HitChannel`] (cHitChannel): one playable SndInterface driven by
//!   registers.
//! - [`sem`] (cHitSem2dDefault / cHitSem3dDefault), [`hit_list`] (cHitList),
//!   [`control_group`] (cHitControlGroup), [`data_block`]
//!   (cHitTrackDataBlock), [`creators`] (cHitSegmentTrackCreator,
//!   cHitSegmentDataSourceChannelCreator), [`resource`] (cHitResourceFactory
//!   and the resource wrappers), [`ini`] (cHitIniFile and the IniFile
//!   subset it uses), [`debug`] (cHitDebugInfo), [`director`]
//!   (cHitManCOMDirector).
//!
//! Property sets store Any object images ([`any`]); a read through a
//! wrapper of another type fails, as Any<T>`::CopyFrom` does.

pub mod any;
pub mod channel;
pub mod control_group;
pub mod creators;
pub mod data_block;
pub mod debug;
pub mod director;
pub mod hit_list;
// The module keeps the name of its class file; the parent re-exports it.
#[allow(clippy::module_inception)]
pub mod hitman;
pub mod ini;
pub mod opcodes;
pub mod regs;
pub mod resource;
pub mod sem;
pub mod track;

pub use hitman::HitMan;
pub use track::HitTrackPlayer;

use std::rc::Rc;

use crate::com;
use crate::ids;

// ---------------------------------------------------------------------------
// Interface IDs used only by the HitMan module.
/// cIHitControlGroup: the interface lookup -82050992.
pub const IID_IHITCONTROLGROUP: u32 = (-82050992i32).cast_unsigned();
/// cIHitSem: the interface lookup -573621289.
pub const IID_IHITSEM: u32 = (-573621289i32).cast_unsigned();
/// PersistResourceFactory: the interface lookup -1519677673.
pub const IID_IGZPERSISTRESOURCEFACTORY: u32 = (-1519677673i32).cast_unsigned();
/// PersistResourceInterface: the resource wrappers' the interface lookup 1164676893.
pub const IID_IGZPERSISTRESOURCE: u32 = 1164676893;
/// The second persist-resource IID the wrappers answer (999540199): the
/// same sub-object as 1164676893.
pub const IID_IGZPERSISTRESOURCE_2: u32 = 999540199;
/// SndUpdateViewTarget (UpdateView): cHitTrackPlayer / cHitChannel QI
/// -1441683889 (= 2853283407).
pub const IID_IGZSNDUPDATEVIEW: u32 = (-1441683889i32).cast_unsigned();

/// `SndViewUpdateTarget` interface (IID `0xaa11a64f`): the view-update enumerator asks every update target for this interface, then calls its update-view method.
pub trait SndViewUpdateTarget: crate::com::Object {
    /// `UpdateView()` updates the view and returns nothing.
    fn update_view(&self);
}
framework::interface_id!(dyn SndViewUpdateTarget = IID_IGZSNDUPDATEVIEW);
/// SndMultipleSources: the interface lookup -581419475.
pub const IID_IGZSNDMULTIPLESOURCES: u32 = (-581419475i32).cast_unsigned();
/// cIHitIniFile: the interface lookup -578802349.
pub const IID_IHITINIFILE: u32 = (-578802349i32).cast_unsigned();
/// IID of the persist DB segment interface: `-2056483593`.
pub const IID_IGZPERSISTDBSEGMENT: u32 = (-2056483593i32).cast_unsigned();
/// The DB segment interface cHitIniFile asks for before Init (1701547788).
pub const IID_IGZPERSISTDBSEGMENT_2: u32 = 1701547788;
/// SoundCreator's second interface (`RegisterSoundDef` sub-object, 460098328).
pub const IID_IGZSNDDEFLIST: u32 = 460098328;
/// SoundCreator's third interface (`RegisterTrackDefParser`, 1535972124).
pub const IID_IGZSNDDEFPARSERHOLDER: u32 = 1535972124;
/// SndDefParser asked by `RegisterTrackDefParser` (2072773412).
pub const IID_IGZSNDDEFPARSER: u32 = 2072773412;

/// `HM()`: the `HitMan` service.
pub fn hm() -> Option<Rc<HitMan>> {
    com::get_service::<Rc<HitMan>>(ids::SERVICE_HITMAN)
}

/// The cHitDebugInfo service.
pub fn hit_debug_info() -> Option<Rc<debug::HitDebugInfo>> {
    com::get_service::<Rc<debug::HitDebugInfo>>(ids::SERVICE_HITDEBUGINFO)
}
