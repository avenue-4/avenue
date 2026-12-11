//! App-side glue for the audio services that depend on the `sound` crate's types. The sound-system event handlers live on their own base type rather than the shared COM base.
//! The ambience layers and the ambience manager look up their sound-system faces through `ctx()` ([`register_ambience_layer_snd_sys`], [`register_ambience_snd_sys`]), and the AEMS event system is provided via [`AemsServices`].
//! Installed by `sound::install_sound_hooks`, with the AEMS service registered in `services`.

use av_iface::prelude::ctx;
use framework::collections::HashMap;
use std::cell::RefCell;
use std::rc::Rc;

use av_audio::audio_aems_event_system::{AemsServices, AemsSndEvent, AudioAEMSEventSystem};
use av_audio::audio_ambience_layer::AmbienceSndSys;
use av_iface::{Object, PersistResourceKey, PropertyHolderInterface};
use sound::gzsound::event::SndEvent;
use sound::interfaces::SndEventHandler;

/// Registers the sound system as the ambience layers see it (`m_pSndSys`, the sound-system service 600755104 that the layers' static init takes) in `ctx()`, backed by the `SndSys` sound system.
pub fn register_ambience_layer_snd_sys(sys: Rc<sound::gzsound::sys::SndSys>) {
    ctx().add_service_face::<dyn AmbienceSndSys>(av_audio::audio_ambience_layer::SID_GZ_SND_SYS, sys);
}

/// The AEMS event system as an event handler of the sound system, registered via `RegisterEventHandler`. `DoEvent` runs over the event's type and first data word.
pub struct AemsHandler(pub Rc<AudioAEMSEventSystem>);

struct EventFace<'a>(&'a SndEvent);

impl AemsSndEvent for EventFace<'_> {
    fn event_type(&self) -> u32 {
        self.0.msg_type()
    }
    fn data_value(&self) -> u64 {
        self.0.data(0)
    }
}

/// The sound system only calls `DoEvent` on the `Rc` it was given; the handler answers no
/// The interface lookup (the trait default).
impl Object for AemsHandler {}

impl SndEventHandler for AemsHandler {
    fn do_event(&self, evt: &Rc<SndEvent>) -> bool {
        self.0.do_event(&EventFace(evt))
    }
}

/// What AudioAEMSEventSystem reads outside the `SND` library.
pub struct AemsServicesFace {
    /// `SysServPtr<SndSysInterface, 274757586, 600755104>`: GetSystemService(600755104) at each call
    /// (null when the audio director did not boot the sound engine: no audio).
    sys: Box<dyn Fn() -> Option<Rc<sound::gzsound::sys::SndSys>>>,
    /// The handler registered for each system (by address), so that Unregister finds it.
    handlers: RefCell<HashMap<usize, Rc<dyn SndEventHandler>>>,
}

impl AemsServicesFace {
    /// Over one sound system (tests).
    pub fn new(sys: Rc<sound::gzsound::sys::SndSys>) -> Self {
        Self::with_lookup(Box::new(move || Some(sys.clone())))
    }

    /// Over the framework's SndSysInterface service (the engine `sound::engine` boots), looked up at
    /// each call as the original's `SysServPtr` does.
    pub fn from_framework() -> Self {
        Self::with_lookup(Box::new(|| super::sound::engine().map(|e| e.sys.clone())))
    }

    fn with_lookup(sys: Box<dyn Fn() -> Option<Rc<sound::gzsound::sys::SndSys>>>) -> Self {
        Self { sys, handlers: RefCell::new(HashMap::default()) }
    }
}

impl AemsServices for AemsServicesFace {
    /// Looks up the sound-system service and, if one is present, registers this handler with it. Registration is skipped when no sound system is available.
    fn register_snd_event_handler(&self, handler: &Rc<AudioAEMSEventSystem>) {
        let Some(sys) = (self.sys)() else { return };
        let h = self
            .handlers
            .borrow_mut()
            .entry(Rc::as_ptr(handler) as usize)
            .or_insert_with(|| Rc::new(AemsHandler(handler.clone())) as Rc<dyn SndEventHandler>)
            .clone();
        sys.register_event_handler(h);
    }
    /// Looks up the sound-system service and, if one is present, unregisters this handler from it.
    fn unregister_snd_event_handler(&self, handler: &Rc<AudioAEMSEventSystem>) {
        let Some(sys) = (self.sys)() else { return };
        if let Some(h) = self.handlers.borrow_mut().remove(&(Rc::as_ptr(handler) as usize)) {
            sys.unregister_event_handler(&h);
        }
    }
    /// Reads the sound-on flag and the volume from the game preferences.
    fn preferences_sound(&self) -> (bool, i32) {
        let p = ctx().preferences();
        let b = p.bytes();
        (b[4] != 0, i32::from_le_bytes(b[8..12].try_into().unwrap()))
    }
    /// `SL::spRM->GetResource(key, 0xa52160f5, ...)` then the exemplar's property holder.
    fn get_tuning_holder(&self, key: &PersistResourceKey) -> Option<Option<Rc<dyn PropertyHolderInterface>>> {
        let rm = ctx().rm();
        av_audio::audio_sound_manager::rm_exemplar_holder(&*rm, key)
    }
}

/// The no-op `Object` of the faces below (they are not COM objects of the original: the refcount
/// is the `Rc`'s).
macro_rules! face_unknown {
    ($t:ty) => {
        // No interface lookup and the `Rc`'s count: the trait defaults.
        impl Object for $t {}
    };
}

/// The ambience manager as an event handler of the sound system.
pub struct AmbienceManagerHandler(pub Rc<av_audio::audio_ambience_manager::AudioAmbienceManager>);

impl Object for AmbienceManagerHandler {}

impl SndEventHandler for AmbienceManagerHandler {
    fn do_event(&self, evt: &Rc<SndEvent>) -> bool {
        self.0.do_event(evt)
    }
}

/// The sound system interface, as the ambience manager uses it.
pub struct AmbienceMgrSndSysFace {
    sys: Rc<sound::gzsound::sys::SndSys>,
    handlers: RefCell<HashMap<usize, Rc<dyn SndEventHandler>>>,
}
face_unknown!(AmbienceMgrSndSysFace);

impl av_audio::audio_ambience_manager::AmbienceMgrSndSys for AmbienceMgrSndSysFace {
    fn post_event_data(&self, id: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> bool {
        self.sys.post_event_data(id, d1, d2, d3, d4)
    }
    fn register_event_handler(&self, m: &av_audio::audio_ambience_manager::AudioAmbienceManager) -> bool {
        let Some(me) = m.rc() else { return false };
        let h = self
            .handlers
            .borrow_mut()
            .entry(std::ptr::from_ref(m) as usize)
            .or_insert_with(|| Rc::new(AmbienceManagerHandler(me)) as Rc<dyn SndEventHandler>)
            .clone();
        self.sys.register_event_handler(h)
    }
    fn unregister_event_handler(&self, m: &av_audio::audio_ambience_manager::AudioAmbienceManager) -> bool {
        let h = self.handlers.borrow_mut().remove(&(std::ptr::from_ref(m) as usize));
        h.is_some_and(|h| self.sys.unregister_event_handler(&h))
    }
    fn event_create(
        &self,
        id: u32,
        d1: u32,
        d2: u32,
        d3: u32,
        d4: u32,
    ) -> Option<Rc<dyn av_audio::audio_ambience_layer::AmbienceSndEvent>> {
        av_audio::audio_ambience_layer::AmbienceSndSys::event_create(&*self.sys, id, d1, d2, d3, d4)
    }
    fn post_event(&self, evt: Option<&Rc<dyn av_audio::audio_ambience_layer::AmbienceSndEvent>>) -> bool {
        av_audio::audio_ambience_layer::AmbienceSndSys::post_event(&*self.sys, evt)
    }
}

/// Registers the ambience manager's view of the sound system (a sound-system service pointer, service 600755104) in `ctx()`, backed by the `SndSys` sound system. This is the face the ambience manager's init looks up.
pub fn register_ambience_snd_sys(sys: Rc<sound::gzsound::sys::SndSys>) {
    let face = Rc::new(AmbienceMgrSndSysFace { sys, handlers: RefCell::new(HashMap::default()) });
    ctx().add_service_face::<dyn av_audio::audio_ambience_manager::AmbienceMgrSndSys>(
        av_audio::audio_ambience_manager::SID_GZ_SND_SYS,
        face,
    );
}

#[cfg(test)]
mod tests;
