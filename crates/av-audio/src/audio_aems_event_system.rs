//! Vehicle engine sound event service over the SND/AEMS library, exposed through the AEMS events service interface.
//! Library calls go through [`EaSnd`], so tests can install a double with [`set_easnd`]. The game installs [`crate::easnd_link::EaSndLink`] at boot via `easnd_link::install`; without an installed one, the same link over the process-wide instance is used.
//! Other services (the sound system, the tuning exemplar from the resource manager, and preferences, which av_iface keeps as `dyn Any`) are reached through [`AemsServices`] ([`set_aems_services`]).
//! Multiple interfaces are one struct with one typed face per IID; the trait impls forward to the same state.
//! The bank list is a `Vec` in list order: `AddBank` pushes at the back, `RemoveAllBanks` pops the front. Module bank memory is the bank's own `Vec`.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::types::{GridPoint, Percentage, ResponseCurve};
use av_iface::*;
use framework::message2::{MessageRef, MessageServer2Interface, MessageTarget2Interface, TargetRef};
use framework::system_service::SystemService;

use crate::audio_aems_sound_bank::{AEMSFile, AudioAEMSSoundBank};
use av_api::msg::{self, MessageId, MessageServer2Ext, match_msg};
use av_api::prelude::ctx;

/// Stub of the AEMS stream layer; does nothing.
pub fn stream_kill() {}

/// Interface ID for the AEMS events face, returned by the interface lookup.
pub const IID_AEMS_EVENTS_LOCAL: u32 = 0x8c1f_aeb7;
/// Interface ID for the message target face (`MessageTarget2Interface`).
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// Interface ID for the sound event handler face.
pub const IID_IGZ_SND_EVENT_HANDLER: u32 = 0xbb52_3bb2;
/// Interface ID for the system service face.
pub const IID_IGZ_SYSTEM_SERVICE: u32 = 0x287f_b697;
/// Interface ID for the base unknown interface.
pub const IID_IGZUNKNOWN: u32 = 1;
/// Service ID the service registers under; its registration priority is 0x80000000.
pub const SERVICE_ID: u32 = 0xac1f_ae31;
/// Service priority (same call).
pub const SERVICE_PRIORITY: i32 = i32::MIN;
/// Zoom-change message: subscribed to at init and handled when received.
pub const MSG_ZOOM: u32 = <msg::ViewChanged as MessageId>::ID;
/// Sound event type used when setting the master volume.
pub const SND_EVENT_MASTER_VOLUME: u32 = 0x2a5b_69c0;
/// Number of AEMS event types; the per-event int vector is created with this length.
pub const EVENT_COUNT: usize = 21;
/// Size of the library heap allocated at init.
pub const HEAP_SIZE: usize = 200_000;
/// Flags passed as the third argument to library system init.
pub const SNDSYSI_INIT_FLAGS: i32 = 469_760;
/// Resource key of the tuning exemplar holding engine tuning values.
pub const TUNING_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0x6534_284a, group_id: 0xca25_875d, instance_id: 0x6a35_9c5c };
/// The AEMS system resource (Init: 0x8a5971c500000000, 0x6b955c37).
pub const SYSTEM_KEY: PersistResourceKey =
    PersistResourceKey { type_id: 0, group_id: 0x8a59_71c5, instance_id: 0x6b95_5c37 };
/// Default bank instance ID used when loading and unloading a sound bank (also `-336310793` as i32).
pub const DEFAULT_BANK_INSTANCE: u32 = 0xebf4_4df7;
/// Property ID for engine volume, read when loading tuning values.
pub const PROP_ENGINE_VOLUME: u32 = 0xcbfb_03fa;
pub const PROP_FX_BUS: u32 = 0xcbfb_03ff;
pub const PROP_FX_BUS_ARG: u32 = 0xebfb_0404;
pub const PROP_RESPONSE_CURVE: u32 = 0x4bfd_d955;
pub const PROP_ZOOM_VOLUMES: u32 = 0x8c37_6d4f;
/// Engine volume for each of the five zoom levels.
pub const K_AEMS_ZOOM_LEVEL_VOLUMES: [f32; 5] = [0.0, 0.0, 0.0, 0.5, 1.0];

/// The SND/AEMS C library entry points this class calls.
pub trait EaSnd {
    /// Enters the sound library's critical section.
    fn entercritical(&self);
    /// Leaves the sound library's critical section.
    fn leavecritical(&self);
    /// Fills the caller's buffer with the library's current options block.
    fn getopts(&self, opts: &mut [u8]) -> i32;
    /// Writes the options block back to the library.
    fn setopts(&self, opts: &[u8]) -> i32;
    /// Initializes the library system with the given heap, size and flags.
    fn sysi_init(&self, heap: &mut [u8], size: i32, flags: i32) -> i32;
    /// Initializes a library effects bus.
    fn fxinitbus(&self, bus: i32, a: i32, b: i32, c: i32, d: i32) -> i32;
    /// Sets the library master volume.
    fn mastervol(&self, vol: i32) -> i32;
    /// Restores the library system state.
    fn restore(&self) -> i32;
    /// Adds a system to the library from a data blob.
    fn aems_addsystem(&self, system_data: &[u8]) -> i32;
    /// Removes the AEMS system from the library.
    fn aems_removesystem(&self);
    /// Begins an event of the type given by reference.
    fn aems_beginevent(&self, event: &mut i32) -> i32;
    /// Ends the event identified by the handle.
    fn aems_endevent(&self, handle: i32, event: &mut i32);
    /// Sets a global parameter at the index to the value.
    fn aems_setglobal(&self, index: i32, value: i32) -> i32;
    /// Registers a sound bank with the library as a module bank; its memory comes from the bank's own allocation.
    fn aems_addmodulebank(&self, bank: &AudioAEMSSoundBank, a: i32, b: i32) -> i32;
    /// Removes a module bank by handle.
    fn aems_removemodulebank(&self, handle: i32);
}

/// The services outside the `SND` library (see the module doc).
pub trait AemsServices {
    /// Gets the sound system service, then registers this system as its event handler.
    fn register_snd_event_handler(&self, handler: &Rc<AudioAEMSEventSystem>);
    /// Gets the sound system service, then unregisters this system as its event handler.
    fn unregister_snd_event_handler(&self, handler: &Rc<AudioAEMSEventSystem>);
    /// Reads the game preferences for whether sound is on and the volume.
    fn preferences_sound(&self) -> (bool, i32);
    /// Fetches the resource for the key and type id `0xa52160f5` from the resource manager, then
    /// the exemplar's property holder, with its reference count increased. `None` when the fetch
    /// fails.
    fn get_tuning_holder(&self, key: &PersistResourceKey) -> Option<Option<Rc<dyn PropertyHolderInterface>>>;
}

/// SndEventStd as `DoEvent` reads it.
pub trait AemsSndEvent {
    /// Returns the event type.
    fn event_type(&self) -> u32;
    /// Gets the event's data object, then its data value as an unsigned integer.
    fn data_value(&self) -> u64;
}

thread_local! {
    static EASND: RefCell<Option<Rc<dyn EaSnd>>> = const { RefCell::new(None) };
    static SERVICES: RefCell<Option<Rc<dyn AemsServices>>> = const { RefCell::new(None) };
}

/// Installs the `SND` library (see the module doc).
pub fn set_easnd(v: Option<Rc<dyn EaSnd>>) {
    let old = EASND.with(|e| std::mem::replace(&mut *e.borrow_mut(), v));
    drop(old);
}

/// Installs the outer services (see the module doc).
pub fn set_aems_services(v: Option<Rc<dyn AemsServices>>) {
    let old = SERVICES.with(|e| std::mem::replace(&mut *e.borrow_mut(), v));
    drop(old);
}

/// Returns whether the sound system has been initialized.
pub fn sb_initialized() -> bool {
    THREAD_STATE.with(|tls| Cell::get(&tls.sb_initialized))
}

/// Sets `sbInitialized` (tests and the director's reset).
pub fn set_sb_initialized(v: bool) {
    THREAD_STATE.with(|tls| tls.sb_initialized.set(v));
}

/// The library for the call at `_entry` (the original's entry point, kept for the reader): the
/// installed one, else the statically linked [`crate::easnd_link::EaSndLink`] over
/// `av_sndcodec::state::SND`.
fn easnd(_entry: &str) -> Rc<dyn EaSnd> {
    EASND.with(|e| {
        e.borrow_mut()
            .get_or_insert_with(|| {
                Rc::new(crate::easnd_link::EaSndLink::new(&av_sndcodec::state::SND)) as Rc<dyn EaSnd>
            })
            .clone()
    })
}

fn services() -> Option<Rc<dyn AemsServices>> {
    SERVICES.with(|e| e.borrow().clone())
}

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86::cvttss2si;

/// Maps a parameter to 0..=127: negative values give 0, otherwise clamp to 1, scale by 127 and truncate to int. NaN reaches the conversion unchanged.
fn param_to_int(x: f32) -> i32 {
    if x < 0.0 { 0 } else { cvttss2si((if 1.0 < x { 1.0 } else { x }) * 127.0 + 0.0) }
}

/// Reads a float property value from a property holder; `None` when the read failed.
fn property_value_float(h: &Rc<dyn PropertyHolderInterface>, id: u32) -> Option<f32> {
    let mut v = 0.0f32;
    ::av_lib::property::PropertyHelp::get_property_value_float32(&**h, id, &mut v).then_some(v)
}
/// Reads a u32 property from an optional holder into `out`; returns whether the read succeeded.
fn get_property_value_u32(h: Option<&Rc<dyn PropertyHolderInterface>>, id: u32, out: &mut u32) -> bool {
    ::av_lib::property::PropertyHelp::get_property_value_uint32(
        &**h.expect("cSCPropertyHelp::GetPropertyValue with a null holder (the original crashes)"),
        id,
        out,
    )
}
/// Reads a float list property from a holder into `out`; returns whether the read succeeded.
fn get_property_value_vec_f32(h: &Rc<dyn PropertyHolderInterface>, id: u32, out: &mut Vec<f32>) -> bool {
    ::av_lib::property::PropertyHelp::get_property_value_float32_array(&**h, id, out)
}
/// Evaluates the response curve at x.
fn response_curve_output(c: &ResponseCurve, x: f32) -> f32 {
    c.get_output_value(x)
}

/// Dropping the system frees its vectors and bank list; banks are not explicitly released.
pub struct AudioAEMSEventSystem {
    /// Self handle: `&self` methods hand the object out (service registration, message
    /// targets, callbacks), where no `Rc` reaches them.
    me: Weak<Self>,
    /// The system service, with its reference count, id, priorities and running state.
    pub service: RefCell<SystemService>,
    /// A list of integers, one per event type: the AEMS handle + 1 (0 = not playing).
    pub events: RefCell<Vec<i32>>,
    /// A byte buffer for the sound library's working memory.
    pub heap: RefCell<Vec<u8>>,
    /// The sound library's options block.
    pub opts: RefCell<[u8; 0x100]>,
    /// Level set for the engine, from tuning 0xcbfb03fa.
    pub engine_volume: Cell<f32>,
    /// Argument for initialising the effects bus (tuning 0xcbfb03ff).
    pub fx_bus: Cell<f32>,
    /// Argument for initialising the effects bus (tuning 0xebfb0404).
    pub fx_bus_arg: Cell<u32>,
    pub response_curve: RefCell<ResponseCurve>,
    /// A byte buffer holding the AEMS system file.
    pub system_data: RefCell<Vec<u8>>,
    /// A list of sound banks.
    pub banks: RefCell<Vec<Rc<AudioAEMSSoundBank>>>,
    /// Set from the preferences volume divided by 1024.
    pub master_volume: Cell<f32>,
    /// The volume for the current zoom level.
    pub zoom_volume: Cell<f32>,
    /// A list of volumes, one per zoom level.
    pub zoom_volumes: RefCell<Vec<f32>>,
}

impl AudioAEMSEventSystem {
    /// Creates the system with its state zeroed: engine volume 0, fx bus 1, fx bus argument 37, empty curve, vector and list, master volume 0 and zoom volume 1. The event table holds 21 entries, all 0.
    pub fn new() -> Rc<Self> {
        Rc::new_cyclic(|me| Self {
            me: me.clone(),
            service: RefCell::new(SystemService::new(SERVICE_ID, SERVICE_PRIORITY)),
            events: RefCell::new(vec![0; EVENT_COUNT]),
            heap: RefCell::new(Vec::new()),
            opts: RefCell::new([0; 0x100]),
            engine_volume: Cell::new(0.0),
            fx_bus: Cell::new(1.0),
            fx_bus_arg: Cell::new(37),
            response_curve: RefCell::new(ResponseCurve::new()),
            system_data: RefCell::new(Vec::new()),
            banks: RefCell::new(Vec::new()),
            master_volume: Cell::new(0.0),
            zoom_volume: Cell::new(1.0),
            zoom_volumes: RefCell::new(Vec::new()),
        })
    }

    fn clear_events(&self) {
        self.events.borrow_mut().iter_mut().for_each(|e| *e = 0);
    }

    fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
        ctx().try_ms2()
    }

    /// Reads the tuning values from the `TUNING_KEY` resource: three scalars, then a one-point curve (0, 1) followed by the curve property. Zoom volumes start from the built-in defaults, and the property overrides them. Logs an error and returns false on failure.
    pub fn read_tuning_values(&self) -> bool {
        let Some(holder) = services().and_then(|s| s.get_tuning_holder(&TUNING_KEY)) else {
            // Error: failed to read tuning values.
            return false;
        };
        let h = holder.as_ref().expect("null cISCPropertyHolder (the original crashes)");
        if let Some(v) = property_value_float(h, PROP_ENGINE_VOLUME) {
            self.engine_volume.set(v);
        }
        if let Some(v) = property_value_float(h, PROP_FX_BUS) {
            self.fx_bus.set(v);
        }
        let mut u = self.fx_bus_arg.get();
        get_property_value_u32(Some(h), PROP_FX_BUS_ARG, &mut u);
        self.fx_bus_arg.set(u);
        let points = vec![GridPoint { x: 0.0f32, y: 1.0f32 }];
        let mut curve = self.response_curve.borrow_mut();
        curve.set_response_curve_data(&points);
        curve.set_response_curve_data_from_key(&TUNING_KEY, PROP_RESPONSE_CURVE);
        drop(curve);
        let mut z = self.zoom_volumes.borrow_mut();
        z.clear();
        z.extend_from_slice(&K_AEMS_ZOOM_LEVEL_VOLUMES);
        get_property_value_vec_f32(h, PROP_ZOOM_VOLUMES, &mut z);
        true
    }

    /// Computes the output volume as master × zoom × engine volume, passes it through the curve, and sets the sound master volume to that value scaled to 0..=127.
    pub fn update_volume(&self) -> i32 {
        let x = self.master_volume.get() * self.zoom_volume.get() * self.engine_volume.get();
        let out = response_curve_output(&self.response_curve.borrow(), x);
        easnd("SNDmastervol").mastervol(cvttss2si(out * 127.0))
    }

    /// Returns false for a missing file. Resizes the buffer to the file's length and reads the whole file into it. Then, in a critical section, removes and re-adds the system; returns true when adding succeeds (returns 0).
    pub fn load_from_file(&self, file: Option<&Rc<dyn AEMSFile>>) -> bool {
        let Some(f) = file else { return false };
        let n = f.length() as usize;
        self.system_data.borrow_mut().resize(n, 0);
        let len = f.length();
        if !f.read(&mut self.system_data.borrow_mut(), len) {
            return false;
        }
        let s = easnd("SNDAEMS_addsystem");
        s.entercritical();
        s.aems_removesystem();
        let r = s.aems_addsystem(&self.system_data.borrow());
        s.leavecritical();
        r == 0
    }

    /// Opens the resource as a file and loads it with `load_from_file`. On success the file is closed and true is returned; on failure it is closed and false is returned. The file is released in both cases.
    pub fn load_from_resource(&self, key: &PersistResourceKey) -> bool {
        let Some(f) = crate::audio_aems_sound_bank::get_resource_as_file(key) else { return false };
        let ok = self.load_from_file(Some(&f));
        if !ok {
            f.close();
            return false;
        }
        f.close()
    }

    /// Ends sound events 0 through 14, then 17, 18, 20 and 19.
    pub fn stop_all_sounds(&self) -> bool {
        for t in [0u32, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 17, 18, 20] {
            self.end_sound(AEMSEvents_AEMSEventType(t));
        }
        self.end_sound(AEMSEvents_AEMSEventType(19))
    }

    /// Pops the front bank, removes its module bank by handle, and releases it twice: once for the extra reference taken while reading and once for the list's reference.
    pub fn remove_all_banks(&self) {
        loop {
            let bank = {
                let mut b = self.banks.borrow_mut();
                if b.is_empty() {
                    break;
                }
                b.remove(0)
            };
            // the AddRef and both Releases are the bank's Unknown count (no side effect): the
            // `Rc` taken out of the list is the reference
            easnd("SNDAEMS_removemodulebank").aems_removemodulebank(bank.get_module_bank_handle());
        }
    }

    /// Returns false for a null bank. Returns false if registering the bank's data with the sound module fails. Otherwise clears the handle to 0, takes a reference and pushes the bank to the back of the list.
    pub fn add_bank(&self, bank: Option<&Rc<AudioAEMSSoundBank>>) -> bool {
        let Some(b) = bank else { return false };
        if easnd("SNDAEMS_addmodulebank").aems_addmodulebank(b, 0, 0) != 0 {
            return false;
        }
        b.set_module_bank_handle(0);
        self.banks.borrow_mut().push(b.clone());
        true
    }

    /// Creates a new bank, takes a reference, loads it from the resource, adds it on success, then releases the reference.
    pub fn load_bank_from_resource(&self, key: &PersistResourceKey) -> bool {
        let bank = AudioAEMSSoundBank::new();
        if bank.load_from_resource(key) { self.add_bank(Some(&bank)) } else { false }
    }

    /// Removes the first bank whose key instance matches `instance`: removes its module bank, releases it, unlinks it and releases it again. Returns true.
    pub fn remove_bank(&self, instance: u32) -> bool {
        let mut i = 0;
        loop {
            let bank = match self.banks.borrow().get(i) {
                Some(b) => b.clone(),
                None => return false,
            };
            let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
            bank.get_key(&mut key);
            if key.instance_id == instance {
                easnd("SNDAEMS_removemodulebank").aems_removemodulebank(bank.get_module_bank_handle());
                self.banks.borrow_mut().remove(i);
                return true;
            }
            i += 1;
        }
    }

    /// Returns true without doing anything if already initialised. Clears the events, sets the three parameters to 0, and sets the master volume from preferences (scaled by 1/1024, or 0 when sound is off). Reads the tuning values, sets the heap to 200000 bytes, and runs the option get/set calls, sound system init and bus init. If any of these returns a negative value, shuts down and returns false. Then updates the volume, registers the event handler, adds the system resource and subscribes to the zoom message.
    pub fn init(&self) -> bool {
        if sb_initialized() {
            return true;
        }
        set_sb_initialized(true);
        self.clear_events();
        self.set_param_velocity(Percentage(0.0));
        self.set_param_throttle(Percentage(0.0));
        self.set_param_wobble(Percentage(0.0));
        let (on, vol) = services().map(|s| s.preferences_sound()).expect("SL::spSC4 (the original crashes)");
        self.master_volume.set(if on { vol.to_f32_lossy() * 0.000_976_562_5 } else { 0.0 });
        self.read_tuning_values();
        self.heap.borrow_mut().resize(HEAP_SIZE, 0);
        let s = easnd("SNDSYS_getopts");
        let ok = s.getopts(&mut *self.opts.borrow_mut()) >= 0
            && s.setopts(&*self.opts.borrow()) >= 0
            && {
                let mut heap = self.heap.borrow_mut();
                let n = heap.len().trunc::<i32>();
                s.sysi_init(&mut heap, n, SNDSYSI_INIT_FLAGS) >= 0
            }
            && s.fxinitbus(0, cvttss2si(self.fx_bus.get()), self.fx_bus_arg.get().cast_signed(), 0, 0) >= 0;
        if !ok {
            self.shutdown();
            return false;
        }
        self.update_volume();
        let me = self.me.upgrade().expect("live service");
        if let Some(sv) = services() {
            sv.register_snd_event_handler(&me);
        }
        self.load_from_resource(&SYSTEM_KEY);
        if let Some(ms2) = Self::ms2() {
            ms2.subscribe::<msg::ViewChanged>(&(me as TargetRef));
        }
        true
    }

    /// Only runs if initialised. Stops all sounds, clears the events, removes all banks, removes the system in a critical section, restores the sound system, empties the heap, unregisters the event handler and unsubscribes from the zoom message. Always returns true.
    pub fn shutdown(&self) -> bool {
        if !sb_initialized() {
            return true;
        }
        set_sb_initialized(false);
        self.stop_all_sounds();
        self.clear_events();
        self.remove_all_banks();
        let s = easnd("SNDAEMS_removesystem");
        s.entercritical();
        s.aems_removesystem();
        s.leavecritical();
        s.restore();
        self.heap.borrow_mut().clear();
        let me = self.me.upgrade().expect("live service");
        if let Some(sv) = services() {
            sv.unregister_snd_event_handler(&me);
        }
        if let Some(ms2) = Self::ms2() {
            ms2.unsubscribe::<msg::ViewChanged>(&(me as TargetRef));
        }
        true
    }

    /// Only handles the master volume event: sets master volume to the value scaled by 1/1024, then updates the volume. Always returns false.
    pub fn do_event(&self, evt: &dyn AemsSndEvent) -> bool {
        if evt.event_type() != SND_EVENT_MASTER_VOLUME {
            return false;
        }
        let v = evt.data_value().to_f32_lossy();
        self.master_volume.set(v * 0.000_976_562_5);
        self.update_volume();
        false
    }

    /// Increments the reference count via the embedded service.
    pub fn add_ref(&self) -> u32 {
        self.service.borrow().add_ref()
    }

    /// Decrements the reference count via the embedded service.
    pub fn release(&self) -> u32 {
        self.service.borrow().release()
    }
}

impl MessageTarget2Interface for AudioAEMSEventSystem {
    /// On the zoom message, sets `zoom_volume` to the volume for the current zoom level from the view utilities, updates the volume and returns true. The zoom level index is not bounds-checked.
    fn do_message(&self, msg: &MessageRef) -> bool {
        if !match_msg!(msg { msg::ViewChanged(_) => true, _ => false }) {
            return false;
        }
        let zoom = ctx().view_utilities().zoom();
        let v = self.zoom_volumes.borrow()[zoom.wrap::<usize>()];
        self.zoom_volume.set(v);
        self.update_volume();
        true
    }
}

/// Exposes the system service interface. Its service slots are those of the embedded service subobject, which here is this class itself. This is the concrete form of the type-safe seams described in ARCHITECTURE.md, "Type-safe seams".
impl framework::object::InterfaceId for AudioAEMSEventSystem {
    const IID: u32 = IID_IGZ_SYSTEM_SERVICE;
}
framework::role_slot!(AudioAEMSEventSystem);

/// What `DoEvent` reads of a sound event (the type, then the first data word).
struct SndEventFace<'a>(&'a sound::gzsound::event::SndEvent);

impl AemsSndEvent for SndEventFace<'_> {
    fn event_type(&self) -> u32 {
        self.0.msg_type()
    }
    fn data_value(&self) -> u64 {
        self.0.data(0)
    }
}

impl sound::SndEventHandler for AudioAEMSEventSystem {
    /// Event handler entry point for the sound-event interface, with the same behaviour as the master-volume handling in `do_event`.
    fn do_event(&self, evt: &Rc<sound::gzsound::event::SndEvent>) -> bool {
        AudioAEMSEventSystem::do_event(self, &SndEventFace(evt))
    }
}

impl Object for AudioAEMSEventSystem {
    // Resolves the interface IDs 0x8c1faeb7, 0x452294aa and 0xbb523bb2 to this class's own faces. Other IDs are delegated to the embedded service, which answers the system service ID (0x287fb697) and ID 1 with its subobjects. Adds a reference on a hit. The count is forwarded to the embedded service.
    framework::interfaces! { AudioAEMSEventSystem {
        dyn AEMSEvents,
        dyn MessageTarget2Interface,
        dyn sound::SndEventHandler,
        struct AudioAEMSEventSystem,
        dyn Object,
    } }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            // Increments the reference count via `add_ref`.
            framework::refcount::Op::AddRef => AudioAEMSEventSystem::add_ref(self),
            // Decrements the reference count via `release`.
            framework::refcount::Op::Release => AudioAEMSEventSystem::release(self),
            framework::refcount::Op::Get => {
                let s = self.service.borrow();
                let n = s.add_ref();
                s.release();
                n - 1
            }
        }
    }
}

impl AEMSEvents for AudioAEMSEventSystem {
    /// Gets the bank instance from the `id` property, defaulting to 0xebf44df7 when absent. Stops all sounds, clears the events, and loads the bank from the resource key (group 0, type 0x8a5971c5, that instance).
    fn load_sound_bank(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>, id: u32) -> bool {
        let mut inst = DEFAULT_BANK_INSTANCE;
        get_property_value_u32(holder, id, &mut inst);
        self.stop_all_sounds();
        self.clear_events();
        self.load_bank_from_resource(&PersistResourceKey { type_id: 0, group_id: 0x8a59_71c5, instance_id: inst })
    }

    /// Gets the bank instance the same way, stops all sounds, clears the events, and removes the bank with that instance.
    fn unload_sound_bank(&self, holder: Option<&Rc<dyn PropertyHolderInterface>>, id: u32) -> bool {
        let mut inst = DEFAULT_BANK_INSTANCE;
        get_property_value_u32(holder, id, &mut inst);
        self.stop_all_sounds();
        self.clear_events();
        self.remove_bank(inst)
    }

    /// Returns false if this event type is already playing. Otherwise begins the event in a critical section and stores its slot as `r < 0 ? 0 : r + 1`. Returns true.
    fn start_sound(&self, t: AEMSEvents_AEMSEventType) -> bool {
        let i = (t.0.cast_signed() as isize).cast_unsigned();
        if self.events.borrow()[i] != 0 {
            return false;
        }
        let mut ev = t.0.cast_signed();
        let s = easnd("SNDAEMS_beginevent");
        s.entercritical();
        let r = s.aems_beginevent(&mut ev);
        s.leavecritical();
        self.events.borrow_mut()[i] = if r < 0 { 0 } else { r.wrapping_add(1) };
        true
    }

    /// Returns false if the event type is not playing. Otherwise ends the event at slot − 1 in a critical section, clears the slot to 0 and returns true.
    fn end_sound(&self, t: AEMSEvents_AEMSEventType) -> bool {
        let i = (t.0.cast_signed() as isize).cast_unsigned();
        let h = self.events.borrow()[i];
        if h == 0 {
            return false;
        }
        let mut ev = t.0.cast_signed();
        let s = easnd("SNDAEMS_endevent");
        s.entercritical();
        s.aems_endevent(h.wrapping_sub(1), &mut ev);
        s.leavecritical();
        self.events.borrow_mut()[i] = 0;
        true
    }

    /// Sets the velocity global parameter (index 0). Returns true when the call succeeds (result ≥ 0).
    fn set_param_velocity(&self, p: Percentage) -> bool {
        let v = param_to_int(p.0);
        let s = easnd("SNDAEMS_setglobal");
        s.entercritical();
        let r = s.aems_setglobal(0, v);
        s.leavecritical();
        r >= 0
    }

    /// Sets the throttle global parameter (index 1). Returns true when the call succeeds (result ≥ 0).
    fn set_param_throttle(&self, p: Percentage) -> bool {
        let v = param_to_int(p.0);
        let s = easnd("SNDAEMS_setglobal");
        s.entercritical();
        let r = s.aems_setglobal(1, v);
        s.leavecritical();
        r >= 0
    }

    /// Sets the wobble global parameter (index 2). Returns true when the call succeeds (result ≥ 0).
    fn set_param_wobble(&self, p: Percentage) -> bool {
        let v = param_to_int(p.0);
        let s = easnd("SNDAEMS_setglobal");
        s.entercritical();
        let r = s.aems_setglobal(2, v);
        s.leavecritical();
        r >= 0
    }
}
