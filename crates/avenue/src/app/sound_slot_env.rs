//! The app's side of `av_audio::audio_event_handler::AudioEventHandlerEnv` and
//! `av_audio::audio_preferences::AudioPrefsEnv` (the two environments that reach the game's objects
//! through their interface calls). Installed by `sound::install_sound_hooks`.
//!
//! Unlike the original game, each global is a slot adapter ([`HObj`]/[`ComObj`]) over the port's
//! object. Only the calls whose callee exists in the port are mapped: the framework's
//! `GetSystemService`, the sound system's `PostEvent`, the message server's `MessagePost`, the
//! message objects. A call no caller in av_audio uses is `unreachable!`; the dialog's windows are
//! in `sound_prefs_slots`. The resource-manager service has no call face (null); the radio's is
//! [`RadioSlots`] (B0392). Unlike the original game, `A::Me` (the handler as a target) carries only
//! the subobject offset: the handler's faces are installed with
//! [`AudioEventHandlerEnvFace::set_handler_targets`] by whoever creates it. Unlike the original
//! game, `SL::spPreferences + 4` (the audio block) is a byte range inside the preferences record;
//! [`AudioPrefsEnvFace::audio_prefs`] hands out one shared `AudioPreferences` and copies it back
//! into the record when it differs from the last copy read, then reloads it.

use framework::object::RoleLookup as _;

use av_iface::prelude::ctx;
use std::cell::RefCell;
use std::rc::Rc;

use super::sound_prefs_slots::{GsObj, WinLocationSaverObj, WinMgrObj};
use av_audio::audio_event_handler::faces::ScapeManagerObj;
use av_audio::audio_event_handler::{
    A, AudioEventHandlerEnv, ENUM_FUNC_UPDATE_MIN_MAX_DISTANCES, HObj, MessageObj, R, SID_MESSAGE_SERVER2, SID_RADIO,
    SID_SCAPE_MANAGER, SID_SND_SYS, enum_func_update_min_max_distances,
};
use av_audio::audio_preferences::{AudioPreferences, AudioPrefsEnv, ComObj, VArg, VRet};
#[cfg(test)]
use av_iface::PreferencesBytesInterface;
use framework::cast::*;
use framework::message2::TargetRef;
use framework::message2::{MessageRef, MessageServer2Interface, StandardMessage};

fn int(args: &[A], i: usize) -> u64 {
    match args.get(i) {
        Some(A::I(v)) => *v,
        _ => 0,
    }
}

/// The handler itself as the targets the services register (`A::Me`): the sound event handler
/// interface and the message target 2 interface. Unlike the original game, `A::Me` carries only the
/// subobject offset; whoever creates the audio event handler installs its two faces here
/// ([`AudioEventHandlerEnvFace::set_handler_targets`]).
#[derive(Clone, Default)]
pub struct HandlerTargets {
    pub snd_event_handler: Option<Rc<dyn sound::interfaces::SndEventHandler>>,
    pub message_target2: Option<TargetRef>,
    /// A message target, the old server's target (`SL::spMS`).
    pub message_target: Option<Rc<dyn av_win::rz::MessageTarget>>,
}

thread_local! {
    static HANDLER_TARGETS: RefCell<HandlerTargets> = RefCell::new(HandlerTargets::default());
}

fn handler_targets() -> HandlerTargets {
    HANDLER_TARGETS.with(|t| t.borrow().clone())
}

/// The handler as MessageTarget2Interface (`A::Me(0x10)`). `None` while no handler is installed.
fn me_target2(self_arg: Option<&A>) -> Option<TargetRef> {
    match self_arg {
        Some(A::Me(0x10)) => handler_targets().message_target2,
        Some(A::Me(off)) => panic!("cIGZMessageServer2: the handler at +{off:#x} is not a cIGZMessageTarget2"),
        _ => None,
    }
}

/// The handler as MessageTarget (`A::Me(0x8)`). `None` while no handler is installed.
fn me_target1(self_arg: Option<&A>) -> Option<Rc<dyn av_win::rz::MessageTarget>> {
    match self_arg {
        Some(A::Me(0x8)) => handler_targets().message_target,
        Some(A::Me(off)) => panic!("cIGZMessageServer: the handler at +{off:#x} is not a cIGZMessageTarget"),
        _ => None,
    }
}

/// A sound event returned by event creation, as the slot object the handler hands back to
/// `PostEvent` and releases.
pub struct SndEventSlots(pub Rc<sound::gzsound::event::SndEvent>);

impl HObj for SndEventSlots {
    fn snd_event(&self) -> Option<Rc<sound::gzsound::event::SndEvent>> {
        Some(self.0.clone())
    }
    fn vcall(&self, off: u16, _args: &[A]) -> R {
        let mut r = R::default();
        match off {
            0x8 | 0x10 => r.i = 1,
            _ => unreachable!("cIGZSndEventStd +{off:#x}: the handler only posts and releases the events it creates"),
        }
        r
    }
}

/// The property cache as a slot object: `SetGlobalProperty(prop, u32)`.
pub struct SndPropertyCacheSlots(pub Rc<sound::gzsound::property_cache::SndPropertyCache>);

impl HObj for SndPropertyCacheSlots {
    fn vcall(&self, off: u16, args: &[A]) -> R {
        let mut r = R::default();
        match off {
            0x8 | 0x10 => r.i = 1,
            0x78 => {
                r.i =
                    u64::from(self.0.set_global_property_u32(int(args, 0).trunc::<u32>(), int(args, 1).trunc::<u32>()));
            }
            _ => unreachable!("cIGZSndPropertyCache +{off:#x}: the handler only calls SetGlobalProperty"),
        }
        r
    }
}

/// The update target that `EnumerateTargets` passes to the min/max distance update callback. It answers the interface lookup for the register-set interface.
pub struct SndUpdateTargetSlots(pub Rc<dyn sound::interfaces::SndUpdateTarget>);

impl HObj for SndUpdateTargetSlots {
    fn vcall(&self, off: u16, args: &[A]) -> R {
        let mut r = R::default();
        match off {
            0x0 => {
                let rs = self
                    .0
                    .clone()
                    .by_id(int(args, 0).trunc::<u32>())
                    .and_then(|f| f.role::<dyn sound::SndRegisterSet>());
                r.obj = rs.map(|s| Rc::new(SndRegisterSetSlots(s)) as Rc<dyn HObj>);
                r.i = u64::from(r.obj.is_some());
            }
            0x8 | 0x10 => r.i = 1,
            _ => unreachable!("cIGZSndUpdateTarget +{off:#x}: the enum callback only asks for cIGZSndRegisterSet"),
        }
        r
    }
}

/// The sound register set as a slot object: the `SetRegisterVal` and `GetRegisterVal` calls.
pub struct SndRegisterSetSlots(pub Rc<dyn sound::interfaces::SndRegisterSet>);

impl HObj for SndRegisterSetSlots {
    fn vcall(&self, off: u16, args: &[A]) -> R {
        let mut r = R::default();
        match off {
            0x8 | 0x10 => r.i = 1,
            0x18 => {
                r.i = u64::from(self.0.set_register_val(
                    int(args, 0).trunc::<i32>(),
                    (int(args, 1).trunc::<u32>()).cast_signed(),
                    int(args, 2).trunc::<u8>() != 0,
                ));
            }
            0x20 => r.i = u64::from(self.0.get_register_val(int(args, 0).trunc::<i32>()).cast_unsigned()),
            _ => unreachable!("cIGZSndRegisterSet +{off:#x}: the enum callback only reads and writes a register"),
        }
        r
    }
}

/// The sound system as a slot object: the calls the audio event handler makes.
pub struct SndSysSlots(pub Rc<sound::gzsound::sys::SndSys>);

impl HObj for SndSysSlots {
    fn vcall(&self, off: u16, args: &[A]) -> R {
        let mut r = R::default();
        match off {
            0x8 | 0x10 => r.i = 1,
            // `DoEvent(id, d1, d2, d3, d4)`: the synchronous event used for sim speed.
            0x30 => {
                let ok = self.0.do_event_data(
                    int(args, 0).trunc::<u32>(),
                    int(args, 1).trunc::<u32>(),
                    int(args, 2).trunc::<u32>(),
                    int(args, 3).trunc::<u32>(),
                    int(args, 4).trunc::<u32>(),
                );
                r.i = u64::from(ok);
            }
            // `PostEvent` taking an event object.
            0x48 => {
                let Some(A::Obj(Some(e))) = args.first() else { return r };
                let e = e.snd_event().unwrap_or_else(|| panic!("cIGZSndSys +0x48: not an event of +0x70"));
                r.i = u64::from(self.0.post_event(e));
            }
            // `PostEvent(id, d1, d2, d3, d4)`.
            0x50 => {
                let ok = self.0.post_event_data(
                    int(args, 0).trunc::<u32>(),
                    int(args, 1).trunc::<u32>(),
                    int(args, 2).trunc::<u32>(),
                    int(args, 3).trunc::<u32>(),
                    int(args, 4).trunc::<u32>(),
                );
                r.i = u64::from(ok);
            }
            // `EventCreate(id, iid, out, d1, d2, d3, d4)`.
            0x70 => {
                let e = self.0.event_create(
                    int(args, 0).trunc::<u32>(),
                    int(args, 3).trunc::<u32>(),
                    int(args, 4).trunc::<u32>(),
                    int(args, 5).trunc::<u32>(),
                    int(args, 6).trunc::<u32>(),
                );
                r.obj = Some(Rc::new(SndEventSlots(e)));
                r.i = 1;
            }
            // `RegisterEventHandler`: the handler's init registers it.
            0x78 => {
                r.i = match (args.first(), handler_targets().snd_event_handler) {
                    (Some(A::Me(0)), Some(h)) => u64::from(self.0.register_event_handler(h)),
                    (Some(A::Me(0)), None) => {
                        panic!("cIGZSndSys +0x78: the handler's cIGZSndEventHandler is not installed")
                    }
                    _ => panic!("cIGZSndSys +0x78: only the handler registers itself"),
                };
            }
            // `UnregisterEventHandler`: a handler that was never installed was never registered either.
            0x80 => {
                r.i = match (args.first(), handler_targets().snd_event_handler) {
                    (Some(A::Me(0)), Some(h)) => u64::from(self.0.unregister_event_handler(&h)),
                    (Some(A::Me(0)), None) => 0,
                    _ => panic!("cIGZSndSys +0x80: only the handler unregisters itself"),
                };
            }
            // `EnumerateTargets(func, a1, data)`: the handler only ever passes the min/max distance update callback.
            0x100 => {
                assert_eq!(
                    int(args, 0),
                    ENUM_FUNC_UPDATE_MIN_MAX_DISTANCES,
                    "cIGZSndSys +0x100: unknown enum function"
                );
                let a1 = int(args, 1).trunc::<u32>();
                let data = int(args, 2).wrap::<usize>();
                let mut f = |t: &Rc<dyn sound::interfaces::SndUpdateTarget>| {
                    let t: Rc<dyn HObj> = Rc::new(SndUpdateTargetSlots(t.clone()));
                    enum_func_update_min_max_distances(&*t, a1, data)
                };
                r.i = u64::from(self.0.enumerate_targets(&mut f));
            }
            // `GetSndPropertyCache(out)`: hands out the property cache.
            0x150 => {
                r.obj = self.0.get_snd_property_cache().map(|c| Rc::new(SndPropertyCacheSlots(c)) as Rc<dyn HObj>);
                r.i = u64::from(r.obj.is_some());
            }
            _ => unreachable!("cIGZSndSys +{off:#x}: not called by cSC4AudioEventHandler"),
        }
        r
    }
}

/// `SL::spMS2` as a slot object: `MessagePost`, `AddNotification` and `RemoveNotification` with the
/// handler as target.
pub struct Ms2Slots(pub Rc<dyn MessageServer2Interface>);

impl HObj for Ms2Slots {
    fn vcall(&self, off: u16, args: &[A]) -> R {
        let mut r = R::default();
        match off {
            0x8 | 0x10 => r.i = 1,
            0x20 => {
                let Some(A::Obj(Some(m))) = args.first() else { return r };
                let msg = m.message().unwrap_or_else(|| panic!("cIGZMessageServer2 +0x20: not a message object"));
                r.i = u64::from(self.0.message_post(&(msg as MessageRef), int(args, 1) != 0));
            }
            // `AddNotification(target, type)`: the call the handler makes to register its message target.
            0x28 => {
                let t = me_target2(args.first())
                    .expect("cIGZMessageServer2 +0x28: the handler's cIGZMessageTarget2 is not installed");
                r.i = u64::from(self.0.add_notification(&t, int(args, 1).trunc::<u32>()));
            }
            // RemoveNotification(MessageTarget2Interface*, type): nothing to remove without the handler.
            0x30 => {
                r.i = match me_target2(args.first()) {
                    Some(t) => u64::from(self.0.remove_notification(&t, int(args, 1).trunc::<u32>())),
                    None => 0,
                };
            }
            _ => unreachable!("cIGZMessageServer2 +{off:#x}: not called by cSC4AudioEventHandler"),
        }
        r
    }
}

/// `SL::spMS` (the old message server, `av_win::rz::MessageServer`) as a slot object:
/// `AddNotification` and `RemoveNotification` with the handler (`message_target`) as target.
pub struct Ms1Slots(pub Rc<av_win::rz::MessageServer>);

impl HObj for Ms1Slots {
    fn vcall(&self, off: u16, args: &[A]) -> R {
        let mut r = R::default();
        match off {
            0x8 | 0x10 => r.i = 1,
            0x28 => {
                let t = me_target1(args.first())
                    .expect("cIGZMessageServer +0x28: the handler's cIGZMessageTarget is not installed");
                r.i = u64::from(self.0.add_notification(&t, int(args, 1).trunc::<u32>()));
            }
            0x30 => {
                r.i = match me_target1(args.first()) {
                    Some(t) => u64::from(self.0.remove_notification(&t, int(args, 1).trunc::<u32>())),
                    None => 0,
                };
            }
            _ => unreachable!("cIGZMessageServer +{off:#x}: not called by cSC4AudioEventHandler"),
        }
        r
    }
}

/// The city as a slot object: `GetEstablished` is read by the city init/shutdown message handler when a city opens.
pub struct CitySlots(pub Rc<dyn av_iface::CityInterface>);

impl HObj for CitySlots {
    fn vcall(&self, off: u16, _args: &[A]) -> R {
        match off {
            0x8 | 0x10 => R { i: 1, ..Default::default() },
            0xb0 => R { i: u64::from(self.0.get_established()), ..Default::default() },
            _ => unreachable!("SL::spCity +{off:#x}: cSC4AudioEventHandler only asks GetEstablished"),
        }
    }
}

/// The graphics system as a slot object: `GetCanvas` is what the modal message handler asks for the canvas' mouse notification.
/// Incomplete: this canvas has no message-server notification face, so `GetCanvas` returns `None`, and a click outside a modal window makes no sound.
pub struct GsSlots;

impl HObj for GsSlots {
    fn vcall(&self, off: u16, _args: &[A]) -> R {
        match off {
            0x8 | 0x10 | 0x78 => R::default(),
            _ => unreachable!("RZ::GS() +{off:#x}: cSC4AudioEventHandler only asks GetCanvas"),
        }
    }
}

/// The framework's `GetSystemService` call serves the sound system, the message server 2, the scape
/// manager and the radio ([`RadioSlots`]). The file system answers "no service": avenue's
/// `sound::post_app_init` sets the radio directory itself, before the handler exists.
pub struct FrameworkSlots {
    sys: Rc<sound::gzsound::sys::SndSys>,
}

impl HObj for FrameworkSlots {
    fn vcall(&self, off: u16, args: &[A]) -> R {
        let mut r = R::default();
        match off {
            0x8 | 0x10 => r.i = 1,
            0x28 => {
                let sid = int(args, 0).trunc::<u32>();
                r.obj = match sid {
                    SID_SND_SYS => Some(Rc::new(SndSysSlots(self.sys.clone())) as Rc<dyn HObj>),
                    SID_MESSAGE_SERVER2 => ctx().try_ms2().map(|m| Rc::new(Ms2Slots(m)) as Rc<dyn HObj>),
                    SID_RADIO => super::sound::engine()
                        .and_then(|e| e.radio.clone())
                        .map(|r| Rc::new(RadioSlots(r)) as Rc<dyn HObj>),
                    SID_SCAPE_MANAGER => {
                        ctx().try_audio_scape_manager().map(|m| Rc::new(ScapeManagerObj(m)) as Rc<dyn HObj>)
                    }
                    _ => None,
                };
                r.i = u64::from(r.obj.is_some());
            }
            _ => unreachable!("RZGetFramework() +{off:#x}: cSC4AudioEventHandler only calls GetSystemService"),
        }
        r
    }
}

/// The radio service as the handler's radio pointer: the slots the audio event handler calls, over `sound::radio::Radio`.
/// B0392: without it every radio call of the handler was skipped, so entering a city never switched to the mayor station ("kmay"): the region's tracks kept playing in the city. The audio preferences' song lists and the music volume, on/off, play and stop messages never reached the stations either.
pub struct RadioSlots(pub Rc<sound::radio::radio::Radio>);

impl HObj for RadioSlots {
    fn identity(&self) -> usize {
        Rc::as_ptr(&self.0).cast::<()>() as usize
    }
    fn vcall(&self, off: u16, args: &[A]) -> R {
        let r0 = &self.0;
        let mut r = R::default();
        let name = |i: usize| match args.get(i) {
            Some(A::Str(s)) => Some(s.clone()),
            _ => None,
        };
        let station = |st: Option<Rc<sound::radio::station::DiskRadioStation>>| {
            st.map(|s| Rc::new(StationSlots(s)) as Rc<dyn HObj>)
        };
        match off {
            0x8 | 0x10 => r.i = 1,
            // `PlaySong` (takes a path string): the message's Void1 is the path.
            0x38 => {
                let path = match args.first() {
                    Some(A::Obj(Some(o))) => o
                        .unknown()
                        .and_then(|u| framework::object::role::<dyn framework::string::StringInterface, _>(&u))
                        .map(|s| s.to_char()),
                    _ => None,
                };
                if let Some(p) = path {
                    r.i = u64::from(r0.play_song(&p));
                }
            }
            // `PlayNextSong(bool)`.
            0x40 => r0.play_next_song(int(args, 0) != 0),
            // `GetCurrentStation`: the index is returned in `out[0]`.
            0x48 => {
                let mut i = 0u32;
                r.i = u64::from(r0.get_current_station(&mut i));
                r.out[0] = i;
            }
            // `GetStation` by index and by name.
            0x58 => r.obj = station(r0.get_station(int(args, 0).trunc::<u32>())),
            0x68 => r.obj = station(name(0).and_then(|n| r0.get_station_by_name(&n))),
            // `SetStation(name, fade)`: the fade options carry the target volume and the duration in ms.
            0x70 => {
                let fade = match args.get(1) {
                    Some(A::Data(Some(v))) => Some(sound::radio::radio::FadeOptions {
                        target_volume: v.first().copied().unwrap_or(0).cast_signed(),
                        duration_ms: v.get(1).copied().unwrap_or(0).cast_signed(),
                    }),
                    _ => None,
                };
                if let Some(n) = name(0) {
                    r.i = u64::from(r0.set_station_by_name(&n, fade));
                    // Port log (B0392): the station the handler switches to (city "kmay", region "krgn").
                    framework::av_debug!(
                        "audio",
                        "radio SetStation {n} (fade {:?}): {}",
                        fade.map(|f| f.duration_ms),
                        r.i != 0
                    );
                }
            }
            // `SetVolume(int)`, `TurnOn(bool)`, `IsOn`.
            0x80 => r.i = u64::from(r0.set_volume(int(args, 0).trunc::<i32>())),
            0xb8 => r.i = u64::from(r0.turn_on(int(args, 0) != 0)),
            0xc0 => r.i = u64::from(r0.is_on()),
            // `SetRadioDirectory`, `SetOnDemandState(bool)`, `StopPlayback`.
            0xe8 => {
                if let Some(d) = name(0) {
                    r0.set_radio_directory(&d);
                }
            }
            0xf0 => r0.set_on_demand_state(int(args, 0) != 0),
            0xf8 => r0.stop_playback(),
            _ => unreachable!("cIGZRadio +{off:#x}: cSC4AudioEventHandler does not call it"),
        }
        r
    }
}

/// The disk radio station that the radio's `GetStation` returns: `SetPlaylistMode` and `SetModifierList` are called from the audio preferences song-list update.
/// Its identity is the station's, so `GetStation` by index and by name for the same station compare equal.
pub struct StationSlots(pub Rc<sound::radio::station::DiskRadioStation>);

impl HObj for StationSlots {
    fn identity(&self) -> usize {
        Rc::as_ptr(&self.0).cast::<()>() as usize
    }
    fn vcall(&self, off: u16, args: &[A]) -> R {
        let mut r = R::default();
        match off {
            0x8 | 0x10 => r.i = 1,
            0x60 => self.0.set_playlist_mode(int(args, 0).trunc::<i32>()),
            // The list is the message's Void2: the mode's song list (av_api AudioExclusionList).
            0x70 => {
                let list = match args.first() {
                    Some(A::Obj(Some(o))) => o
                        .unknown()
                        .and_then(|u| framework::object::role::<dyn av_iface::AudioExclusionListInterface, _>(&u))
                        .map(|l| l.songs().clone()),
                    _ => None,
                };
                // Port log (B0392): which songs the audio preferences hand each station.
                match &list {
                    Some(l) => framework::av_debug!(
                        "audio",
                        "radio {}: preferences' song list ({} songs): {}",
                        self.0.call_sign_string(),
                        l.len(),
                        l.join(", ")
                    ),
                    None => framework::av_debug!(
                        "audio",
                        "radio {}: preferences' song list: none",
                        self.0.call_sign_string()
                    ),
                }
                self.0.set_modifier_list(list.as_deref());
            }
            _ => unreachable!("cIGZRadioStation +{off:#x}: cSC4AudioEventHandler does not call it"),
        }
        r
    }
}

/// The handler's globals (see the module doc).
pub struct AudioEventHandlerEnvFace {
    sys: Rc<sound::gzsound::sys::SndSys>,
}

impl AudioEventHandlerEnvFace {
    pub fn new(sys: Rc<sound::gzsound::sys::SndSys>) -> Self {
        Self { sys }
    }

    /// Installs (or clears) the handler as the targets `A::Me` stands for (see [`HandlerTargets`]).
    pub fn set_handler_targets(t: HandlerTargets) {
        HANDLER_TARGETS.with(|h| *h.borrow_mut() = t);
    }
}

impl AudioEventHandlerEnv for AudioEventHandlerEnvFace {
    fn framework(&self) -> Option<Rc<dyn HObj>> {
        Some(Rc::new(FrameworkSlots { sys: self.sys.clone() }))
    }
    /// `SL::spMS` (the old MessageServer, [`Ms1Slots`]).
    fn ms(&self) -> Option<Rc<dyn HObj>> {
        ctx().try_ms().map(|m| Rc::new(Ms1Slots(m)) as Rc<dyn HObj>)
    }
    fn ms2(&self) -> Option<Rc<dyn HObj>> {
        ctx().try_ms2().map(|m| Rc::new(Ms2Slots(m)) as Rc<dyn HObj>)
    }
    fn ss(&self) -> Option<Rc<dyn HObj>> {
        Some(Rc::new(SndSysSlots(self.sys.clone())))
    }
    /// `SL::spCity` ([`CitySlots`]); null before the city exists.
    fn city(&self) -> Option<Rc<dyn HObj>> {
        ctx().try_city().map(|c| Rc::new(CitySlots(c)) as Rc<dyn HObj>)
    }
    /// `SL::spViewUtilities` (the viewport size); `[0, 0]` once `View3DShutdown` has emptied the slot.
    fn view_utilities_f30(&self) -> [u32; 2] {
        let Some(v) = ctx().try_view_utilities() else { return [0, 0] };
        let (w, h) = v.view_size();
        [w.cast_unsigned(), h.cast_unsigned()]
    }
    /// `GS()` ([`GsSlots`]).
    fn gs(&self) -> Option<Rc<dyn HObj>> {
        Some(Rc::new(GsSlots))
    }
    fn sound_system(&self) -> Option<Rc<dyn HObj>> {
        Some(Rc::new(SndSysSlots(self.sys.clone())))
    }
    fn new_message2_standard(&self) -> Rc<dyn HObj> {
        Rc::new(MessageObj(StandardMessage::new()))
    }
}

// ---------------------------------------------------------------------------------------------
// AudioPrefsEnv
// ---------------------------------------------------------------------------------------------

/// `SL::spMS2` as the dialog's slot object: `MessagePost` of a `VArg::Msg`.
pub struct Ms2ComSlots(pub Rc<dyn MessageServer2Interface>);

impl ComObj for Ms2ComSlots {
    fn vcall(&self, off: u16, args: &[VArg]) -> VRet {
        let mut r = VRet::default();
        match off {
            0x8 | 0x10 => r.i = 1,
            0x20 => {
                let Some(VArg::Msg(m)) = args.first() else { panic!("cIGZMessageServer2 +0x20 without a message") };
                let flag = matches!(args.get(1), Some(VArg::I(v)) if *v != 0);
                r.i = u64::from(self.0.message_post(&(m.clone() as MessageRef), flag));
            }
            _ => unreachable!("cIGZMessageServer2 +{off:#x}: cSC4AudioPreferencesWinProc only calls MessagePost"),
        }
        r
    }
}

/// `SL::spRM` as the dialog's slot object: `GetResource` for the exemplar interface.
pub struct RmObj(pub Rc<dyn ::av_res::exemplar_cache::PersistResourceManagerSlots>);

impl ComObj for RmObj {
    fn vcall(&self, off: u16, args: &[VArg]) -> VRet {
        match off {
            0x18 => {
                let (Some(VArg::I(tg)), Some(VArg::I(inst)), Some(VArg::I(iid))) =
                    (args.first(), args.get(1), args.get(2))
                else {
                    panic!("cIGZPersistResourceManager +0x18 without (type|group, instance, iid)")
                };
                let key = av_iface::PersistResourceKey {
                    type_id: (*tg).trunc::<u32>(),
                    group_id: (*tg >> 32) as u32,
                    instance_id: (*inst).trunc::<u32>(),
                };
                let ex = self
                    .0
                    .get_resource(&key, (*iid).trunc::<u32>())
                    .and_then(|b| b.role::<dyn av_iface::ResExemplarInterface>());
                match ex {
                    Some(ex) => VRet { i: 1, obj: Some(Rc::new(ExemplarObj(ex))), ..Default::default() },
                    None => VRet::default(),
                }
            }
            _ => unreachable!("cIGZPersistResourceManager +{off:#x}: the audio dialog only calls GetResource"),
        }
    }
}

/// The exemplar interface: release and `AsISCPropertyHolder`.
pub struct ExemplarObj(Rc<dyn av_iface::ResExemplarInterface>);

impl ComObj for ExemplarObj {
    fn vcall(&self, off: u16, _: &[VArg]) -> VRet {
        match off {
            0x10 => VRet { i: 1, ..Default::default() },
            0x30 => VRet {
                i: 1,
                obj: self.0.as_isc_property_holder().map(|h| Rc::new(HolderObj(h)) as Rc<dyn ComObj>),
                ..Default::default()
            },
            _ => unreachable!("cISCResExemplar +{off:#x}: the audio dialog only calls AsPropertyHolder"),
        }
    }
}

/// The property holder interface: `GetProperty`.
struct HolderObj(Rc<dyn av_iface::PropertyHolderInterface>);

impl ComObj for HolderObj {
    fn vcall(&self, off: u16, args: &[VArg]) -> VRet {
        match off {
            0x28 => {
                let Some(VArg::I(id)) = args.first() else { panic!("GetProperty without an id") };
                VRet {
                    i: 1,
                    obj: self.0.get_property((*id).trunc::<u32>()).map(|p| Rc::new(PropObj(p)) as Rc<dyn ComObj>),
                    ..Default::default()
                }
            }
            _ => unreachable!("cISCPropertyHolder +{off:#x}: the audio dialog only calls GetProperty"),
        }
    }
}

/// The property interface: `GetPropertyValue`.
struct PropObj(Rc<dyn av_iface::PropertyInterface>);

impl ComObj for PropObj {
    fn vcall(&self, off: u16, _: &[VArg]) -> VRet {
        match off {
            0x30 => {
                VRet { i: 1, obj: Some(Rc::new(VariantObj(self.0.get_property_value_mut()))), ..Default::default() }
            }
            _ => unreachable!("cISCProperty +{off:#x}: the audio dialog only calls GetPropertyValue"),
        }
    }
}

/// The variant interface: `GetCount`, `GetValUint32`, and `RefUint32` (as the u32 cells).
struct VariantObj(Rc<dyn av_iface::VariantInterface>);

impl ComObj for VariantObj {
    fn vcall(&self, off: u16, _: &[VArg]) -> VRet {
        match off {
            0x20 => VRet { i: u64::from(self.0.get_count()), ..Default::default() },
            0xc0 => {
                let mut v = 0u32;
                let ok = self.0.get_val_uint32(&mut v);
                VRet { i: u64::from(ok.trunc::<u8>()), words: vec![v], ..Default::default() }
            }
            0x358 => {
                let words = self.0.uint32_values();
                VRet { words, ..Default::default() }
            }
            _ => {
                unreachable!("cIGZVariant +{off:#x}: the audio dialog only calls GetCount, GetValUint32 and RefUint32")
            }
        }
    }
}

/// The dialog's services (see the module doc).
pub struct AudioPrefsEnvFace {
    data_dir: String,
    /// The shared audio block and the bytes it had when last read from the record.
    cell: Rc<RefCell<AudioPreferences>>,
    snapshot: RefCell<Option<AudioPreferences>>,
}

impl AudioPrefsEnvFace {
    /// `data_dir`: the data directory as reported by the file system's `DataDirectory()`.
    pub fn new(data_dir: String) -> Self {
        Self { data_dir, cell: Rc::new(RefCell::new(AudioPreferences::default())), snapshot: RefCell::new(None) }
    }

    /// Copies the shared block into `bytes` (the record's audio part, prefs+4) when it changed
    /// since the last read or flush, and remembers it as the new last copy.
    fn flush_into(&self, bytes: &mut [u8]) {
        let mut snap = self.snapshot.borrow_mut();
        let cur = self.cell.borrow();
        if snap.as_ref().is_some_and(|old| *old != *cur) {
            bytes[4..4 + 0x68].copy_from_slice(&cur.raw);
            *snap = Some(cur.clone());
        }
    }
}

/// The sound system as the dialog's service pointer: only `DoEvent(id, d1, d2, d3, d4)`, the effects-volume event sent when sound settings update, plus AddRef/Release.
struct SndSysCom(Rc<sound::gzsound::sys::SndSys>);

impl ComObj for SndSysCom {
    fn vcall(&self, off: u16, args: &[VArg]) -> VRet {
        let a = |i: usize| match args.get(i) {
            Some(VArg::I(v)) => v.trunc::<u32>(),
            _ => 0,
        };
        let mut r = VRet::default();
        match off {
            0x8 | 0x10 => r.i = 1,
            0x30 => r.i = u64::from(self.0.do_event_data(a(0), a(1), a(2), a(3), a(4))),
            _ => unreachable!("cIGZSndSys +{off:#x}: the audio dialog only calls DoEvent"),
        }
        r
    }
}

/// The radio as the dialog's service pointer: `GetCurrentSong(out)`, used by the OK button, plus AddRef/Release.
struct RadioCom(Rc<sound::radio::radio::Radio>);

impl ComObj for RadioCom {
    fn vcall(&self, off: u16, _args: &[VArg]) -> VRet {
        let mut r = VRet::default();
        match off {
            0x8 | 0x10 => r.i = 1,
            0x100 => {
                let mut song = String::new();
                r.i = u64::from(self.0.get_current_song(&mut song));
                r.text = Some(song);
            }
            _ => unreachable!("cIGZRadio +{off:#x}: the audio dialog only calls GetCurrentSong"),
        }
        r
    }
}

/// The the game app as the OK button sees it: `SavePreferences`, plus AddRef/Release.
struct Com(Rc<super::Application>);

impl ComObj for Com {
    fn vcall(&self, off: u16, _args: &[VArg]) -> VRet {
        let mut r = VRet::default();
        match off {
            0x8 | 0x10 => r.i = 1,
            0x88 => {
                self.0.save_preferences();
            }
            _ => unreachable!("cISC4App +{off:#x}: the audio dialog only calls SavePreferences"),
        }
        r
    }
}

impl AudioPrefsEnv for AudioPrefsEnvFace {
    /// The window manager (`DoModalWin`).
    fn win_mgr(&self) -> Option<Rc<dyn ComObj>> {
        av_win::services::wm().map(|m| Rc::new(WinMgrObj(m)) as Rc<dyn ComObj>)
    }
    /// The sound system (`UpdateSoundSys`: the effects volume and sound on/off take effect while
    /// the dialog is open). Without the sound engine (muted runs, tests) it is null, as an
    /// unregistered service is in the original.
    fn sound_system(&self) -> Option<Rc<dyn ComObj>> {
        super::sound::engine().map(|e| Rc::new(SndSysCom(e.sys.clone())) as Rc<dyn ComObj>)
    }
    /// The radio (OK stops the current song when it was disabled); null without the sound engine
    /// or when the engine has no radio.
    fn radio_service(&self) -> Option<Rc<dyn ComObj>> {
        super::sound::engine().and_then(|e| e.radio.clone()).map(|r| Rc::new(RadioCom(r)) as Rc<dyn ComObj>)
    }
    /// `SL::spSC4`: OK's `SavePreferences`.
    fn sc4(&self) -> Option<Rc<dyn ComObj>> {
        crate::sl::sc4().map(|a| Rc::new(Com(a)) as Rc<dyn ComObj>)
    }
    /// Flushes the shared block into the record (see [`AudioPrefsEnv::commit_audio_prefs`]).
    fn commit_audio_prefs(&self) {
        let p = ctx().preferences();
        self.flush_into(&mut p.bytes_mut());
    }
    fn ms2(&self) -> Option<Rc<dyn ComObj>> {
        ctx().try_ms2().map(|m| Rc::new(Ms2ComSlots(m)) as Rc<dyn ComObj>)
    }
    /// The game's resource manager: `GetResource` hands out the exemplars through the slot faces below. Playlist info and tuner variables are read from these exemplars.
    fn rm(&self) -> Option<Rc<dyn ComObj>> {
        ::av_res::exemplar_cache::sp_rm_slots().map(|r| Rc::new(RmObj(r)) as Rc<dyn ComObj>)
    }
    fn win_location_saver(&self) -> Option<Rc<dyn ComObj>> {
        ctx().try_win_location_saver().map(|s| Rc::new(WinLocationSaverObj(s)) as Rc<dyn ComObj>)
    }
    fn data_dir(&self) -> String {
        self.data_dir.clone()
    }
    fn audio_prefs(&self) -> Rc<RefCell<AudioPreferences>> {
        let p = ctx().preferences();
        self.flush_into(&mut p.bytes_mut());
        let mut snap = self.snapshot.borrow_mut();
        let mut fresh = AudioPreferences::default();
        fresh.raw.copy_from_slice(&p.bytes()[4..4 + 0x68]);
        *self.cell.borrow_mut() = fresh.clone();
        *snap = Some(fresh);
        self.cell.clone()
    }
    /// `GS()`: `ConvertRGBValueToNative`.
    fn gs(&self) -> Rc<dyn ComObj> {
        Rc::new(GsObj(crate::sl::gs().or_else(av_win::services::gs).expect("RZ::GS()")))
    }
    fn sl_string(&self, group: u32, instance: u32) -> String {
        crate::sl::sl_string(group, instance).unwrap_or_default()
    }
    fn file_exists(&self, path: &str) -> bool {
        std::path::Path::new(path).exists()
    }
    fn sl_buffer_image(&self, ty: u32, group: u32, instance: u32) -> u64 {
        super::sound_prefs_slots::sl_buffer_image(ty, group, instance)
    }
    fn new_win_btn(&self) -> Rc<dyn ComObj> {
        super::sound_prefs_slots::new_win_btn()
    }
    fn get_property_u32(&self, holder: &Rc<dyn ComObj>, id: u32, out: &mut u32) -> bool {
        super::sound_prefs_slots::get_property_value_u32(&**holder, id, out)
    }
    fn create_window_from_script(
        &self,
        ty: u32,
        group: u32,
        instance: u32,
        parent: Option<&Rc<dyn ComObj>>,
        id: u32,
        iid: u32,
    ) -> Option<Rc<dyn ComObj>> {
        super::sound_prefs_slots::create_window_from_script(ty, group, instance, parent, id, iid)
    }
    /// Game pause, with separate flags for graphics, animation, simulation and clock.
    fn game_pause(&self, on: bool, graphics: bool, animation: bool, simulation: bool, clock: bool) {
        ::av_lib::utility::pause_game(
            on,
            graphics,
            animation,
            simulation,
            clock,
            &::av_lib::utility::UtilityServices::default(),
        );
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_audio_dialog_wiring {
    //! The audio options dialog's live services (sound updates and OK) and the Cancel flush.
    //! Before the fix, the sound system and radio lookups returned `None`, and `sc4()` returned the trait's `None`, so the sliders did nothing until restart and OK never saved. Cancel restored only the copy, so the cancelled edit stayed in the global preferences for the next save.
    use super::*;

    /// With the engine booted (muted, no data files), the sound system service is available and its `DoEvent` reaches the sound system. The radio answers only when the engine has one; otherwise nothing answers.
    #[test]
    fn sound_system_and_radio_service_resolve_to_the_engine() {
        let e = AudioPrefsEnvFace::new(String::new());
        assert!(e.sound_system().is_none(), "no engine: null");
        assert!(e.radio_service().is_none(), "no engine: null");

        crate::platform::set_audio_output_muted(true);
        let dir = tempfile::tempdir().expect("temp dir");
        let cfg = super::super::sound::AudioConfig {
            data_directory: format!("{}/", dir.path().display()),
            language: 0,
            music_on: false,
            music_volume: 0,
        };
        assert!(super::super::sound::boot_engine(&cfg), "the muted engine boots without data files");
        let eng = super::super::sound::engine().expect("engine installed");

        let snd = e.sound_system().expect("the sound system");
        assert_eq!(snd.vcall(0x8, &[]).i, 1, "AddRef");
        // DoEvent(0x2a5b69c0, volume, 0, 0, 0): UpdateSoundSys's effects volume event.
        let want = eng.sys.do_event_data(0x2a5b_69c0, 0, 0, 0, 0);
        let got = snd.vcall(0x30, &[VArg::I(0x2a5b_69c0), VArg::I(0), VArg::I(0), VArg::I(0), VArg::I(0)]);
        assert_eq!(got.i, u64::from(want), "DoEvent is cGZSndSys's");
        assert_eq!(snd.vcall(0x10, &[]).i, 1, "Release");

        let radio = e.radio_service();
        assert_eq!(radio.is_some(), eng.radio.is_some(), "the radio service is the engine's radio");
        if let (Some(r), Some(er)) = (radio, eng.radio.as_ref()) {
            let mut want = String::new();
            let ok = er.get_current_song(&mut want);
            let got = r.vcall(0x100, &[VArg::Out]);
            assert_eq!((got.i, got.text.unwrap_or_default()), (u64::from(ok), want));
        }
    }

    /// `SL::spSC4` as the OK button's `SavePreferences` target: null without the app, the app's
    /// face once `SL::OnAppCreate` set it.
    #[test]
    fn is_the_app_once_created() {
        crate::sl::clear();
        let e = AudioPrefsEnvFace::new(String::new());
        assert!(e.sc4().is_none());
        let app = crate::app::Application::new("t");
        crate::sl::update(|g| g.sc4 = Some(app.clone()));
        let s = e.sc4().expect("SL::spSC4");
        assert_eq!(s.vcall(0x8, &[]).i, 1, "AddRef");
        assert_eq!(s.vcall(0x10, &[]).i, 1, "Release");
        crate::sl::clear();
    }

    /// The face's flush: an edit made to the shared block reaches the record (prefs+4) on
    /// `commit_audio_prefs`; Cancel's restore of the backup is flushed the same way, so the
    /// record goes back to the backup and not to the cancelled edit. Bytes outside the audio part
    /// are never touched.
    #[test]
    fn cancel_restore_is_flushed_into_the_record() {
        let e = AudioPrefsEnvFace::new(String::new());
        let mut record: Vec<u8> = (0..0x80u32).map(|i| (i * 3).trunc::<u8>()).collect();
        let original = record.clone();
        // What `audio_prefs()` does on the dialog's first read.
        let mut backup = AudioPreferences::default();
        backup.raw.copy_from_slice(&record[4..4 + 0x68]);
        *e.cell.borrow_mut() = backup.clone();
        *e.snapshot.borrow_mut() = Some(backup.clone());

        // No change: nothing is written.
        e.flush_into(&mut record);
        assert_eq!(record, original);

        // The effects volume slider (a u32 in the preferences record, within the audio block)
        // moved.
        e.cell.borrow_mut().set_u32(0x8, 0x1234_5678);
        e.flush_into(&mut record);
        assert_eq!(record[4 + 0x8..4 + 0xc], 0x1234_5678u32.to_le_bytes());

        // Cancel: the dialog copies the backup over the block, then commits.
        *e.cell.borrow_mut() = backup.clone();
        e.flush_into(&mut record);
        assert_eq!(record, original, "the record holds the backup again, not the cancelled edit");
        assert_eq!(record[..4], original[..4]);
        assert_eq!(record[4 + 0x68..], original[4 + 0x68..]);
    }

    /// Before the dialog read the record there is no last copy: a flush never writes a default
    /// (all-zero) block over the player's preferences.
    #[test]
    fn flush_before_the_first_read_writes_nothing() {
        let e = AudioPrefsEnvFace::new(String::new());
        let mut record = vec![0xabu8; 0x80];
        e.cell.borrow_mut().raw[0] = 1;
        e.flush_into(&mut record);
        assert!(record.iter().all(|&b| b == 0xab));
    }
}

#[cfg(test)]
mod tests_view_shutdown {
    //! The audio event handler's viewport read once the 3D view has shut down.
    use super::*;

    /// Behaviour: with no view utilities (the slot `View3DShutdown` empties when a city or the
    /// process closes), the handler reads a `[0, 0]` viewport. Why: the audio event handler still
    /// ran after the view shut down, and reading the empty slot panicked at exit.
    #[test]
    fn viewport_without_view_utilities_is_empty() {
        use av_iface::prelude::{Ctx, enter};
        let _ctx = enter(Rc::new(Ctx::new()));
        assert!(ctx().try_view_utilities().is_none(), "the view is shut down");
        let e = AudioEventHandlerEnvFace::new(sound::gzsound::sys::SndSys::new());
        assert_eq!(e.view_utilities_f30(), [0, 0]);
    }
}
