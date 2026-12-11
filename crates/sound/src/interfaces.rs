//! The interfaces of the Sound module that more than one class implements
//! or that cross module boundaries. Method order and meaning follow the
//! original interfaces (slot offsets in the comments are the `fXX` the
//! original code uses when it calls through a pointer of that interface).
//!
//! Return values: the C++ methods return `bool`/`int`; success flags are
//! `bool` here, values keep their integer type. Getters that take output
//! pointers keep `&mut` out-parameters, because several implementations
//! (the Mac Snd3D, cHitControlGroup) leave them untouched.

use std::rc::Rc;

use persist::ResourceKey;

use crate::com::Object;
use crate::gzsound::event::SndEvent;

/// Duplicate flag type: the third argument to `Play`. Callers pass 1.
pub type SndDup = u32;
pub type SndStreamingType = u32;
/// Callback interval selector: `20` selects the fast callback list; any other value selects the 250 ms list. Used when registering a target.
pub type SndCallbackInterval = u32;

/// SndInterface (IID 543193042). Slot offsets of the interface vtable.
pub trait SndInterface: Object {
    /// f18
    fn init(&self) -> bool;
    /// f20
    fn shutdown(&self) -> bool;
    /// f28 Play(int volume, bool loop, `SndDup`)
    fn play(&self, volume: i32, looped: bool, dup: SndDup) -> bool;
    /// f30 Play(int, int, int, int) (`HitMan` tracks: the four play args)
    fn play_args(&self, a: i32, b: i32, c: i32, d: i32) -> bool;
    /// f38
    fn is_playing(&self) -> bool;
    /// f40
    fn stop(&self) -> bool;
    /// f48
    fn kill(&self) -> bool;
    /// f50
    fn stop_all_instances(&self) -> bool;
    /// f58
    fn get_use_count(&self) -> i32;
    /// f60
    fn get_id(&self) -> u32;
    /// f68
    fn set_id(&self, id: u32);
    /// f70
    fn load(&self) -> bool;
    /// f78
    fn unload(&self) -> bool;
    /// f80
    fn is_loaded(&self) -> bool;
    /// f88
    fn pause(&self, b: bool) -> bool;
    /// f90
    fn unpause(&self) -> bool;
    /// f98
    fn is_paused(&self) -> bool;
    /// fa0
    fn get_volume(&self) -> i32;
    /// fa8
    fn set_volume(&self, volume: i32) -> bool;
    /// fb0 FadeVolume(from, to, ms, enable)
    fn fade_volume(&self, from: i32, to: i32, ms: u32, enable: bool) -> bool;
    /// fb8
    fn is_fading(&self) -> bool;
    /// fc0
    fn get_pan(&self) -> i32;
    /// fc8
    fn set_pan(&self, pan: i32) -> bool;
    /// fd0
    fn get_frequency(&self) -> i32;
    /// fd8
    fn set_frequency(&self, freq: i32) -> bool;
    /// fe0
    fn get_original_frequency(&self) -> i32;
    /// fe8
    fn set_effects_type(&self, t: i32, x: u32) -> bool;
    /// ff0
    fn set_effects_level(&self, l: i32, x: u32) -> bool;
    /// ff8
    fn get_sound_priority(&self) -> i32;
    /// f100
    fn set_sound_priority(&self, p: i32);
    /// f108
    fn set_name(&self, name: &str) -> bool;
    /// f110 GetName(StringInterface&): `None` when it returns false.
    fn get_name(&self) -> Option<String>;
    /// f118/f120 `SetSoundFile` (the StringInterface overload forwards to the
    /// `char*` one in every implementation).
    fn set_sound_file(&self, path: &str, streaming: SndStreamingType) -> bool;
    /// This object as the 3D positioning interface, when it is one. Objects that are not answer `None`.
    fn query_snd3d(self: Rc<Self>) -> Option<Rc<dyn Snd3D>> {
        None
    }
    /// This object as the data source holder, when it is one. Objects that are not answer `None`.
    fn query_data_source_holder(self: Rc<Self>) -> Option<Rc<dyn SndDataSourceHolder>> {
        None
    }
    /// This object as the register set, when it is one. Objects that are not answer `None`.
    fn query_register_set(self: Rc<Self>) -> Option<Rc<dyn SndRegisterSet>> {
        None
    }
    /// This object as the update target, when it is one. Objects that are not answer `None`.
    fn query_update_target(self: Rc<Self>) -> Option<Rc<dyn SndUpdateTarget>> {
        None
    }
    /// This object as the track player, when it is one. Objects that are not answer `None`.
    fn query_track_player(self: Rc<Self>) -> Option<Rc<crate::hitman::HitTrackPlayer>> {
        None
    }
    /// This object as the completion notification interface, when it is one. Objects that are not answer `None`.
    fn query_completion_notification(self: Rc<Self>) -> Option<Rc<dyn SndCompletionNotification>> {
        None
    }
}
framework::interface_id!(dyn SndInterface = crate::ids::IID_IGZSND);

/// Snd3D (IID 811628498).
pub trait Snd3D: Object {
    /// f18
    fn as_igzsnd(self: Rc<Self>) -> Option<Rc<dyn SndInterface>>;
    /// f20
    fn get_position(&self, x: &mut f32, y: &mut f32, z: &mut f32);
    /// f28
    fn set_position(&self, x: f32, y: f32, z: f32) -> bool;
    /// f30
    fn get_velocity(&self, x: &mut f32, y: &mut f32, z: &mut f32);
    /// f38
    fn set_velocity(&self, x: f32, y: f32, z: f32) -> bool;
    /// f40
    #[allow(clippy::too_many_arguments)]
    fn get_all(&self, px: &mut f32, py: &mut f32, pz: &mut f32, vx: &mut f32, vy: &mut f32, vz: &mut f32);
    /// f48
    fn set_all(&self, px: f32, py: f32, pz: f32, vx: f32, vy: f32, vz: f32) -> bool;
    /// f50
    fn set_power(&self, power: u32);
    /// f58
    fn get_minimum_distance(&self, d: &mut f32);
    /// f60
    fn set_minimum_distance(&self, d: f32) -> bool;
    /// f68
    fn get_maximum_distance(&self, d: &mut f32);
    /// f70
    fn set_maximum_distance(&self, d: f32) -> bool;
    /// f78
    fn set_head_relative(&self, b: bool) -> bool;
    /// f80
    fn get_head_relative(&self) -> bool;
}
framework::interface_id!(dyn Snd3D = crate::ids::IID_IGZSND3D);

/// SndDataSourceHolder (IID 164627154).
pub trait SndDataSourceHolder: Object {
    /// f18
    fn set_data_source(&self, ds: Option<Rc<dyn SndDataSource>>, streaming: SndStreamingType) -> bool;
    /// f20
    fn get_data_source(&self) -> Option<Rc<dyn SndDataSource>>;
    /// This object as the register set, when it is one. Objects that are not answer `None`.
    fn query_register_set(self: Rc<Self>) -> Option<Rc<dyn SndRegisterSet>> {
        None
    }
}
framework::interface_id!(dyn SndDataSourceHolder = crate::ids::IID_IGZSNDDATASOURCEHOLDER);

/// SndCompletionFunctionObject: called when a sound completes.
pub trait SndCompletionFunctionObject: Object {
    /// f18 DoCompletionFunction(SndInterface*)
    fn do_completion_function(&self, snd: Option<Rc<dyn SndInterface>>);
}
// The IID under which this object answers queries for its only base interface.
framework::interface_id!(dyn SndCompletionFunctionObject = crate::gzsound::mgr::IID_COMPLETIONOBJ);

/// SndCompletionNotification (IID 3922725530).
pub trait SndCompletionNotification: Object {
    /// f18
    fn set_completion_notification(&self, f: Option<Rc<dyn SndCompletionFunctionObject>>) -> bool;
    /// f20
    fn stop_completion_notification(&self) -> bool;
    /// f28
    fn estimate_remaining_play_time(&self) -> i32;
}
framework::interface_id!(dyn SndCompletionNotification = crate::ids::IID_IGZSNDCOMPLETIONNOTIFICATION);

/// SndUpdateTarget (IID 1530196143): what SndSys calls every 20 ms
/// or 250 ms.
pub trait SndUpdateTarget: Object {
    /// f18 Update(int `elapsed_ms`)
    fn update(&self, dt: i32) -> bool;
    /// This object as the playable sound, when it is one. Objects that are not answer `None`.
    fn query_snd(self: Rc<Self>) -> Option<Rc<dyn SndInterface>> {
        None
    }
    /// This object as the track player, when it is one. Objects that are not answer `None`.
    fn query_track_player(self: Rc<Self>) -> Option<Rc<crate::hitman::HitTrackPlayer>> {
        None
    }
    /// This object as the view-update target, when it is one. Objects that are not answer `None`.
    fn query_view_update_target(self: Rc<Self>) -> Option<Rc<dyn crate::hitman::SndViewUpdateTarget>> {
        None
    }
}
framework::interface_id!(dyn SndUpdateTarget = crate::ids::IID_IGZSNDUPDATETARGET);

/// SndRegisterSet (IID -44546969).
pub trait SndRegisterSet: Object {
    /// f18 SetRegisterVal(int id, int value, bool `dont_notify`)
    fn set_register_val(&self, id: i32, value: i32, no_notify: bool) -> bool;
    /// f20
    fn get_register_val(&self, id: i32) -> i32;
    /// f28 ClearRegisterVal(int id, bool `dont_notify`)
    fn clear_register_val(&self, id: i32, no_notify: bool);
    /// f30
    fn has_register_val(&self, id: i32) -> bool;
    /// f38 SetRegisterFloat(uint id, float value, bool `dont_notify`)
    fn set_register_float(&self, id: u32, value: f32, no_notify: bool) -> bool;
    /// f40
    fn get_register_float(&self, id: u32) -> f32;
    /// This object as the playable sound, when it is one. Objects that are not answer `None`.
    fn query_snd(self: Rc<Self>) -> Option<Rc<dyn SndInterface>> {
        None
    }
    /// This object as the data source holder, when it is one. Objects that are not answer `None`.
    fn query_data_source_holder(self: Rc<Self>) -> Option<Rc<dyn SndDataSourceHolder>> {
        None
    }
}
framework::interface_id!(dyn SndRegisterSet = crate::ids::IID_IGZSNDREGISTERSET);

/// WAVEFORMATEX as returned by `GetWaveFormat` on a sound data source.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WaveFormat {
    pub format_tag: u16,
    pub channels: u16,
    pub samples_per_sec: u32,
    pub avg_bytes_per_sec: u32,
    pub block_align: u16,
    pub bits_per_sample: u16,
    pub cb_size: u16,
}

/// SndDataSource (IID 989692511). Slots from the vtable of
/// SndSegmentDataSourceXA.
pub trait SndDataSource: Object {
    /// f28
    fn set_path(&self, path: &str) -> bool;
    /// f30
    fn get_path(&self) -> Option<String>;
    /// f38
    fn set_key(&self, key: ResourceKey) -> bool;
    /// f40
    fn get_key(&self) -> ResourceKey;
    /// f48
    fn open(&self) -> bool;
    /// f50
    fn close(&self) -> bool;
    /// f58
    fn is_open(&self) -> bool;
    /// f60
    fn get_data_size(&self) -> u32;
    /// f68 Lock(&ptr, &size): the locked buffer (shared until Unlock).
    fn lock(&self) -> Option<Rc<[u8]>>;
    /// f70
    fn unlock(&self) -> bool;
    /// f78
    fn is_locked(&self) -> bool;
    /// f80 ReadPart(dst, n): returns the byte count it reports (the
    /// original may report more than it wrote, see the implementations).
    fn read_part(&self, dst: &mut [u8]) -> i32;
    /// f88
    fn read_reset(&self) -> bool;
    /// f90
    fn get_wave_format(&self) -> WaveFormat;
    /// f98
    fn data_is_valid(&self) -> bool;
    /// fa0
    fn set_data_is_valid(&self, valid: bool) -> bool;
    /// fa8
    fn get_position(&self) -> u32;
    /// fb0
    fn set_position(&self, pos: u32) -> bool;
}
framework::interface_id!(dyn SndDataSource = crate::ids::IID_IGZSNDDATASOURCE);

/// `SoundCreator` (IID 989431407): the creators queried by `GetSound`, in registration order, most recent first.
pub trait SoundCreator: Object {
    /// f18 Create(id, a3, variant): the new sound, `None` when this creator has none for `id`.
    fn create(&self, id: u32, group: u32, variant: Option<&framework::VariantValue>) -> Option<Rc<dyn SndInterface>>;
    /// f30 RegisterSoundDef(group, name, a4, variant)
    fn register_sound_def(&self, group: u32, name: &str, kind: u32, variant: Option<&framework::VariantValue>) -> bool;
    /// f38 RegisterTrackDefParser(SndDefParser*)
    fn register_track_def_parser(&self, parser: Option<Rc<dyn Object>>) -> bool;
}
framework::interface_id!(dyn SoundCreator = crate::ids::IID_IGZSOUNDCREATOR);

/// SndDataSourceCreator (IID -1686802274).
pub trait SndDataSourceCreator: Object {
    /// f18 CreateSndDataSource(id, a3, variant): the new data source, `None` when this creator has none for `id`.
    fn create_snd_data_source(
        &self,
        id: u32,
        group: u32,
        variant: Option<&framework::VariantValue>,
    ) -> Option<Rc<dyn SndDataSource>>;
    /// f20 AddSndDataSourceDef(group, StringInterface&)
    fn add_snd_data_source_def(&self, group: u32, def: &str) -> bool;
    /// f28 RemoveSndDataSourceDef(group)
    fn remove_snd_data_source_def(&self, group: u32) -> bool;
}
framework::interface_id!(dyn SndDataSourceCreator = crate::ids::IID_IGZSNDDATASOURCECREATOR);

/// SndEventHandler (IID -1152238670).
pub trait SndEventHandler: Object {
    /// f18 DoEvent(SndEventStd*): true stops the dispatch.
    fn do_event(&self, evt: &Rc<SndEvent>) -> bool;
}
framework::interface_id!(dyn SndEventHandler = crate::ids::IID_IGZSNDEVENTHANDLER);

/// SndRenderer (IID 3386007337).
pub trait SndRenderer: Object {
    /// f18
    fn set_master_volume(&self, v: i32) -> i32;
    /// f20
    fn get_master_volume(&self) -> i32;
    /// f28
    fn pause(&self, b: bool) -> bool;
    /// f30
    fn unpause(&self) -> bool;
    /// f38
    fn is_paused(&self) -> bool;
    /// This object as the 3D listener, when it is one. Objects that are not answer `None`.
    fn query_listener(self: Rc<Self>) -> Option<Rc<dyn Snd3DListenerInterface>> {
        None
    }
    /// This object as the extended 3D listener, when it is one. Objects that are not answer `None`.
    fn query_listener_ex(self: Rc<Self>) -> Option<Rc<dyn Snd3DListenerEx>> {
        None
    }
}
framework::interface_id!(dyn SndRenderer = crate::ids::IID_IGZSNDRENDERER);

/// Snd3DListenerInterface (IID 1080063954).
pub trait Snd3DListenerInterface: Object {
    /// f18
    fn init(&self) -> bool;
    /// f20
    fn shutdown(&self) -> bool;
    /// f28
    fn commit_deferred_settings(&self);
    /// f30
    fn get_position(&self, x: &mut f32, y: &mut f32, z: &mut f32);
    /// f38
    fn set_position(&self, x: f32, y: f32, z: f32) -> bool;
    /// f40
    #[allow(clippy::too_many_arguments)]
    fn get_orientation(&self, fx: &mut f32, fy: &mut f32, fz: &mut f32, tx: &mut f32, ty: &mut f32, tz: &mut f32);
    /// f48
    fn set_orientation(&self, fx: f32, fy: f32, fz: f32, tx: f32, ty: f32, tz: f32) -> bool;
    /// f50
    fn as_ex(self: Rc<Self>) -> Option<Rc<dyn Snd3DListenerEx>>;
}
framework::interface_id!(dyn Snd3DListenerInterface = crate::ids::IID_IGZSND3DLISTENER);

/// Snd3DListenerEx (IID 1529931699).
pub trait Snd3DListenerEx: Object {
    /// f18
    fn get_velocity(&self, x: &mut f32, y: &mut f32, z: &mut f32);
    /// f20
    fn set_velocity(&self, x: f32, y: f32, z: f32) -> bool;
    /// f28 GetAll(12 floats)
    fn get_all(&self, out: &mut [f32; 12]);
    /// f30 SetAll(12 floats)
    fn set_all(&self, v: [f32; 12]) -> bool;
    /// f38
    fn get_doppler_factor(&self, f: &mut f32);
    /// f40
    fn set_doppler_factor(&self, f: f32) -> bool;
    /// f48
    fn get_rolloff_factor(&self, f: &mut f32);
    /// f50
    fn set_rolloff_factor(&self, f: f32) -> bool;
    /// f58
    fn get_distance_factor(&self, f: &mut f32);
    /// f60
    fn set_distance_factor(&self, f: f32) -> bool;
}
framework::interface_id!(dyn Snd3DListenerEx = crate::ids::IID_IGZSND3DLISTENEREX);
