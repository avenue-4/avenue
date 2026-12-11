//! Director for the audio subsystem. This module provides the two static factories for the radio classes, `GetDirectorID`, and the Release sequence run on drop.
//! The constructor attaches the framework director base and registers 92 classes. `OnStart` and `PostAppInit` are implemented elsewhere.
//! The service members hold the services created in `PostAppInit`, typed by the class stored in each. The member at slot 0xa8 is never set by `PostAppInit` and remains a plain `Object`. Drop releases them in order.
//! Each create returns the Rust object as an `Rc<T>`. An adapter ([`ComEventHandler`]) answers the interface lookup for `GetClassObject`, since the radio classes are framework COM classes themselves. The base is an `Rc` so the caller can register it with `add_shared_director`.

use std::cell::{OnceCell, RefCell};
use std::rc::Rc;

use av_iface::{AudioScapeManagerInterface, Object};
use framework::class_registry::COMDllDirector;
use sound::radio::{DiskRadioStation, Radio};

use crate::audio_event_handler::AudioEventHandler;
use crate::audio_event_handler_disaster_fire::AudioEventHandlerDisasterFire;

use crate::audio_ambience_manager::AudioAmbienceManager;
use crate::audio_emanation_model::{AudioSemManager, InitShutdown};
use crate::audio_listener::AudioListener;
use crate::audio_scape_manager::AudioScapeManager;
use crate::audio_sound_manager::AudioSoundManager;

/// `AddCls(clsid, Create)` once per entry, in order; each factory boxes the object in its adapter.
macro_rules! add_cls {
    ($d:ident; $($clsid:literal => $make:expr;)*) => {
        $($d.add_class_rc($clsid, || -> Rc<dyn Object> { $make });)*
    };
}

/// Returns the director's identifier, `0xfdb5ca17`.
pub const DIRECTOR_ID: u32 = 0xfdb5ca17;

/// Creates a new `Radio` in a 240-byte allocation and returns it as a shared `Rc`.
pub fn create_rz_radio() -> Rc<Radio> {
    Radio::new()
}

/// Creates a new `DiskRadioStation` in a 536-byte allocation and returns it as a shared `Rc`.
pub fn create_rz_disk_radio_station() -> Rc<DiskRadioStation> {
    DiskRadioStation::new()
}

/// `AudioCOMDirector`. The base COM DLL director.
#[derive(Default)]
pub struct AudioCOMDirector {
    /// The COM DLL director, holding its vtable pointers, reference count, path, COM, children,
    /// and class table.
    pub base: Rc<COMDllDirector>,
    /// The sound event handler (CLSID 0xbdb6171e), held as its COM adapter ([`ComEventHandler`]);
    /// created and Initialised by avenue's `PostAppInit` (app/sound.rs `create_game_services`).
    pub event_handler: RefCell<Option<Rc<dyn InitShutdown>>>,
    /// The disaster fire event handler (CLSID 0x69e500bc).
    pub disaster_fire_handler: RefCell<Option<Rc<AudioEventHandlerDisasterFire>>>,
    /// The ambience manager (CLSID 0x6a12f51c).
    pub ambience_manager: RefCell<Option<Rc<AudioAmbienceManager>>>,
    /// No `PostAppInit` store of this in the port.
    pub unused_service_a8: RefCell<Option<Rc<dyn Object>>>,
    /// The SEM manager (CLSID 0xaa355871).
    pub sem_manager: RefCell<Option<Rc<AudioSemManager>>>,
    /// The sound manager (CLSID 0x4a47dc0d).
    pub sound_manager: RefCell<Option<Rc<AudioSoundManager>>>,
    /// The audio listener (CLSID 0xca4a66b9).
    pub listener: RefCell<Option<Rc<AudioListener>>>,
    /// The scape manager (CLSID 0x29e2797f).
    pub scape_manager: RefCell<Option<Rc<AudioScapeManager>>>,
}

impl AudioCOMDirector {
    /// Builds the director. It initialises the framework director base, zeroes the eight service slots (64 bytes), then registers 92 classes in order: the audio services, the two radio classes, and the ambience filters. The CLSIDs are literal values.
    pub fn new() -> Self {
        let mut base = COMDllDirector::new();
        // The seven audio services and the ambience filters are crate::CLASSES, in the ctor's
        // order; the two radio classes sit between them (after the listener). The order is
        // behaviour: EnumClassObjects walks the class table's unordered_map in insertion order.
        let (services, filters) = crate::CLASSES.split_at(7);
        base.add_classes(services);
        add_cls! { base;
        0x5cfbdbbf => create_rz_radio() as Rc<dyn Object>; // _ZL14CreateRadiov
        0x5cfbdbd5 => create_rz_disk_radio_station() as Rc<dyn Object>; // _ZL25CreateDiskRadioStationv
        }
        base.add_classes(filters);
        Self {
            base: Rc::new(base),
            event_handler: RefCell::new(None),
            disaster_fire_handler: RefCell::new(None),
            ambience_manager: RefCell::new(None),
            unused_service_a8: RefCell::new(None),
            sem_manager: RefCell::new(None),
            sound_manager: RefCell::new(None),
            listener: RefCell::new(None),
            scape_manager: RefCell::new(None),
        }
    }

    /// Returns the director's identifier, `0xfdb5ca17`.
    pub fn get_director_id(&self) -> u32 {
        DIRECTOR_ID
    }

    /// Shuts the director's services down in order and always returns `true`.
    /// The two init/shutdown service slots are each taken as their shutdown interface into one local, releasing the previous handle before the second one. `Shutdown` is called, then the slot is released and cleared.
    /// Next, the semaphore manager, listener, sound manager, ambience manager (via its shutdown routine), and scape manager are each shut down, released, and cleared. The local handle is released last.
    pub fn pre_app_shutdown(&self) -> bool {
        let mut l40: Option<Rc<dyn InitShutdown>> = None;
        let handler_clone = self.disaster_fire_handler.borrow().clone();
        if let Some(handler_clone) = handler_clone {
            let handler: Rc<dyn InitShutdown> = handler_clone;
            l40 = Some(handler);
            if let Some(l) = &l40 {
                l.shutdown();
            }
            take_release(&self.disaster_fire_handler);
        }
        let event_clone = self.event_handler.borrow().clone();
        if let Some(event_clone) = event_clone {
            if let Some(prev_handle) = l40.take() {
                framework::refcount::release(&*prev_handle); // Releases the interface handle obtained during shutdown.
            }
            l40 = Some(event_clone);
            if let Some(l) = &l40 {
                l.shutdown();
            }
            take_release(&self.event_handler);
        }
        let member = self.sem_manager.borrow().clone();
        if let Some(v) = member {
            v.shutdown();
            take_release(&self.sem_manager);
        }
        let member = self.listener.borrow().clone();
        if let Some(v) = member {
            v.shutdown();
            take_release(&self.listener);
        }
        let member = self.sound_manager.borrow().clone();
        if let Some(v) = member {
            v.shutdown();
            take_release(&self.sound_manager);
        }
        let member = self.ambience_manager.borrow().clone();
        if let Some(v) = member {
            v.shutdown();
            take_release(&self.ambience_manager);
        }
        let member = self.scape_manager.borrow().clone();
        if let Some(v) = member {
            AudioScapeManagerInterface::shutdown(&*v);
            take_release(&self.scape_manager);
        }
        if let Some(l) = l40 {
            framework::refcount::release(&*l); // Releases the local interface handle obtained during shutdown.
        }
        true
    }
}

/// `ComEventHandler` acts as a COM object. Its interface answers the base identity with the adapter itself, and `AddRef`/`Release` delegate to the handler.
/// The init/shutdown interface is typed here, for use in `PostAppInit` (query and `Init`) and `PreAppShutdown` (`Shutdown`). The message target and sound event handler interfaces are the handler's own implementations, which its environment installs as the servers' targets.
pub struct ComEventHandler {
    pub handler: Rc<AudioEventHandler>,
}

impl ComEventHandler {
    /// Wraps the given handler in the adapter.
    pub fn create(handler: Rc<AudioEventHandler>) -> Rc<Self> {
        Rc::new(ComEventHandler { handler })
    }
}

impl Object for ComEventHandler {
    // Lists the interfaces this adapter exposes. Only the base identity interface is typed (see the struct).
    framework::interfaces! { ComEventHandler {
        dyn InitShutdown,
        dyn Object,
    } }
    // AddRef / Release / RefCount: the count is behaviour (its last Release acts)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Adds a reference by delegating to the handler.
            framework::refcount::Op::AddRef => self.handler.add_ref(),
            // Releases a reference by delegating to the handler.
            framework::refcount::Op::Release => self.handler.release(),
            framework::refcount::Op::Get => self.handler.ref_count.get().cast_unsigned(),
        }
    }
}

impl InitShutdown for ComEventHandler {
    /// Initialises the event handler.
    fn init(&self) -> bool {
        self.handler.init()
    }
    /// Shuts down the event handler.
    fn shutdown(&self) -> bool {
        self.handler.shutdown()
    }
}

/// `if (m) { f = 0; m->Release(); }`. Kept as a real count (observable): the audio managers keep
/// their own counts (the listener's, the sound and Sem managers', the ambience manager's), which
/// the fixtures record.
fn take_release<T: Object + ?Sized>(f: &RefCell<Option<Rc<T>>>) {
    let v = f.borrow_mut().take();
    if let Some(v) = v {
        framework::refcount::release(&*v); // Releases the reference taken during shutdown.
    }
}

/// Releases the services held in the director's slots, each only if set, in descending slot order (0xc8 down to 0x90). The base director is dropped afterwards.
impl Drop for AudioCOMDirector {
    fn drop(&mut self) {
        take_release(&self.scape_manager);
        take_release(&self.listener);
        take_release(&self.sound_manager);
        take_release(&self.sem_manager);
        take_release(&self.unused_service_a8);
        take_release(&self.ambience_manager);
        take_release(&self.disaster_fire_handler);
        take_release(&self.event_handler);
    }
}

thread_local! {
    /// `GetAudioCOMDirector()::gDirector` and its guard (`_ZGVZ22GetAudioCOMDirectorvE9gDirector`).
    static DIRECTOR: OnceCell<Rc<AudioCOMDirector>> = const { OnceCell::new() };
}

/// Returns the shared director, built on the first call. It is a thread-local `Rc` because the director holds `Rc`s and is not `Sync`. It is dropped when the thread's locals are torn down, rather than at process exit.
pub fn get_audio_com_director() -> Rc<AudioCOMDirector> {
    DIRECTOR.with(|g| g.get_or_init(|| Rc::new(AudioCOMDirector::new())).clone())
}
