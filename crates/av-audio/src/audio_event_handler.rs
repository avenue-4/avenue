//! Audio event handler for the radio, modal windows, construction, city, dispatch and the disaster torch.
//! The COM objects it touches (the message, radio, sound system, scape manager, message servers, windows, occupants) arrive as [`HObj`], one call per vtable slot: `obj.vcall(off, args)`, like the `ComObj` of `audio_preferences`. The interfaces do not exist as traits with those slots, and the per-slot adapter keeps the call order, arguments and explicit AddRef/Release of each call. The type is separate from `ComObj` because it carries float arguments and vectors. [`MessageObj`] adapts the framework's message.
//! Globals (framework, message and city services, view utilities, graphics and sound services, the new message object) come in through [`AudioEventHandlerEnv`] ([`set_env`]).
//! Passing `this` to another object uses [`A::Me`] with the subobject's offset (0 = the handler, 0x8 = message target, 0x10 = second message target).
//! The instance id passed to the scape manager is the pointer truncated to 32 bits; here [`id32`] (the `Rc`'s address).
//! The modal windows list is a `Vec` (`push_back`, pop from the end). Reading the end of an empty list panics here. Null pointers that are dereferenced without a test also panic, with a message saying so.
//! When the count drops below 2, Release calls the destructor that frees the object. The memory belongs to the owner, so only the return of 0 is kept. The destructor is the `Drop`.

use av_api::msg::{self, MessageId};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

// ---------------------------------------------------------------------------------------------
// IDs and constants (from the binary)
// ---------------------------------------------------------------------------------------------

/// Object.
pub const IID_IGZUNKNOWN: u32 = 0x0000_0001;
/// Returned by the interface lookup for the sound event handler interface, at the handler's start.
pub const IID_IGZ_SND_EVENT_HANDLER: u32 = 0xbb52_3bb2;
/// Returned by the interface lookup for the init/shutdown interface, at offset 0x18.
pub const IID_IGZ_INIT_SHUTDOWN: u32 = 0x89e5_1472;
/// Message target 2 interface id, returned by the interface lookup at offset 0x10.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x4522_94aa;
/// Class id of the handler.
pub const CLSID_AUDIO_EVENT_HANDLER: u32 = 0xbdb6_171e;

/// SysServPtr<Radio, 3763405408, 487043999>: GetSystemService(sid, iid).
pub const SID_RADIO: u32 = 0x1d07_b39f;
pub const IID_IGZ_RADIO: u32 = 0xe051_0260;
/// SysServPtr<SndSysInterface, 274757586, 600755104>.
pub const SID_SND_SYS: u32 = 0x23ce_cba0;
pub const IID_IGZ_SND_SYS: u32 = 0x1060_77d2;
/// SysServPtr<MessageServer2Interface, 1696765127, 83526747>.
pub const SID_MESSAGE_SERVER2: u32 = 0x04fa_845b;
pub const IID_IGZ_MESSAGE_SERVER2: u32 = 0x6522_94c7;
/// Message2StandardInterface (the interface lookup on the message).
pub const IID_IGZ_MESSAGE2_STANDARD: u32 = 0x6529_7976;
/// OccupantInterface (the interface lookup on the message's `Object`).
pub const IID_OCCUPANT: u32 = 0xa821_ef94;
/// What the `Object` of the messages 0x49e7b1e2/0xc9e7b1e8 answers (it gives the position).
pub const IID_POSITIONED: u32 = 0x26bb_767e;
/// The dispatch-messages test (the interface lookup 0xc9b6d7d6).
pub const IID_DISPATCH_TEST: u32 = 0xc9b6_d7d6;
/// The mouse message (`HandleMouseMessagesForModalWindow`, 0x1a0c615f).
pub const IID_MOUSE_MESSAGE: u32 = 0x1a0c_615f;
/// What `GS()->f78()` answers (`HandleModalMessages`, 0x3ac7a210).
pub const IID_MODAL_NOTIFIER: u32 = 0x3ac7_a210;
/// SndRegisterSet (`EnumFunc_UpdateMinMaxDistances`, 0xfd584467).
pub const IID_IGZ_SND_REGISTER_SET: u32 = 0xfd58_4467;

/// The messages that Shutdown removes from the second message server, in the original's order.
pub const SHUTDOWN_MS2_MESSAGES: [u32; 13] = [
    <msg::AppFocus as MessageId>::ID,
    <msg::RadioStation as MessageId>::ID,
    <msg::ExclusionList as MessageId>::ID,
    <msg::StopMusic as MessageId>::ID,
    <msg::PlaySong as MessageId>::ID,
    <msg::AudioPrefsChanged as MessageId>::ID,
    <msg::RadioOnDemand as MessageId>::ID,
    <msg::SimSpeed as MessageId>::ID,
    <msg::CityPostInit as MessageId>::ID,
    <msg::CityPreShutdown as MessageId>::ID,
    <msg::ExemplarChanged as MessageId>::ID,
    <msg::AdvisorSystemB as MessageId>::ID,
    <msg::SeedingOn as MessageId>::ID,
];
/// The 13 messages Init subscribes to on the second message server, in subscription order.
pub const INIT_MS2_MESSAGES: [u32; 13] = [
    <msg::CityPostInit as MessageId>::ID,
    <msg::CityPreShutdown as MessageId>::ID,
    <msg::ExemplarChanged as MessageId>::ID,
    <msg::AdvisorSystemB as MessageId>::ID,
    <msg::SeedingOn as MessageId>::ID,
    <msg::SimSpeed as MessageId>::ID,
    <msg::RadioStation as MessageId>::ID,
    <msg::ExclusionList as MessageId>::ID,
    <msg::StopMusic as MessageId>::ID,
    <msg::PlaySong as MessageId>::ID,
    <msg::AudioPrefsChanged as MessageId>::ID,
    <msg::RadioOnDemand as MessageId>::ID,
    <msg::AppFocus as MessageId>::ID,
];
/// SysServPtr<AudioScapeManagerInterface, 702782900, 1239747489> (Init).
pub const SID_SCAPE_MANAGER: u32 = 0x49e5_0ba1;
pub const IID_SCAPE_MANAGER: u32 = 0x29e3_9db4;
/// SysServPtr<FileSystem, 3760207456, 544416093> (Init).
pub const SID_FILE_SYSTEM: u32 = 0x2073_215d;
pub const IID_IGZ_FILE_SYSTEM: u32 = 0xe020_3660;
/// Base directory for radio files: 'Radio' plus a slash.
pub const RADIO_BASE_DIR: &str = "Radio/";
/// The radio's first-run music volume and the sound volume (GetVolumeFromSliderValue(720, 1) and
/// (1024, 0) in Init).
pub const INIT_MUSIC_SLIDER: u32 = 720;
pub const INIT_SOUND_SLIDER: u32 = 1024;
/// The `SimSpeed` sound event, sent synchronously through the sound service's event and message paths.
pub const SND_SIM_SPEED: u32 = 0x0baa_b7a4;
/// The automata message `DoMessage` routes without subscribing it (0x49e64801, `case 1239828481`).
pub const MSG_AUTOMATA_UNSUBSCRIBED: u32 = 0x49e6_4801;
/// The modal messages of the old message server: open and close modal window.
pub const MSG_MODAL_BEGIN: u32 = 0x62ba_7b42;
pub const MSG_MODAL_END: u32 = 0x62ba_7b43;
/// The notification that the modal turns on and off.
pub const MSG_MODAL_NOTIFY: u32 = <msg::TypeMouse as MessageId>::ID;
/// The sound that the click outside the modal window plays (`SL::spSS->f50(1`, 0xaa62c9d5, 0, 0, 0)).
pub const SND_MODAL_CLICK_OUTSIDE: u32 = 0xaa62_c9d5;

/// City messages (`HandleCityInitShutdownMessages`).
pub const MSG_CITY_INIT: u32 = <msg::CityPostInit as MessageId>::ID;
pub const MSG_CITY_SHUTDOWN: u32 = <msg::CityPreShutdown as MessageId>::ID;
/// The construction/dispatch messages that the city turns on and off, in order.
pub const CITY_MS2_MESSAGES: [u32; 11] = [
    <msg::DispatchBegun as MessageId>::ID,
    <msg::DispatchDeactivated as MessageId>::ID,
    <msg::DispatchEnded as MessageId>::ID,
    <msg::CrowdReactionResult as MessageId>::ID,
    <msg::AutomatonSound as MessageId>::ID,
    <msg::AutomatonStop as MessageId>::ID,
    <msg::DispatchMsgFollow as MessageId>::ID,
    <msg::DispatchMsgPickup as MessageId>::ID,
    <msg::AutomatonDispatch as MessageId>::ID,
    <msg::ConstructionToggle as MessageId>::ID,
    <msg::ConstructionUpdate as MessageId>::ID,
];
/// The radio message (`HandleRadioMessages`; the city posts it with data1 = 0).
pub const MSG_RADIO_STATION: u32 = <msg::RadioStation as MessageId>::ID;

/// Construction messages (`HandleConstructionMessages`).
pub const MSG_CONSTRUCTION_UPDATE: u32 = <msg::ConstructionUpdate as MessageId>::ID;
pub const MSG_CONSTRUCTION_INSERT: u32 = <msg::ConstructionStage as MessageId>::ID;
pub const MSG_CONSTRUCTION_TOGGLE: u32 = <msg::ConstructionToggle as MessageId>::ID;
pub const MSG_CONSTRUCTION_POSITIONED: u32 = <msg::ConstructionShutdown as MessageId>::ID;
/// The layers of the scape manager: bit 2 of data3 chooses between the first two.
pub const LAYER_CONSTRUCTION: u32 = 0xaa62_c82a;
pub const LAYER_CONSTRUCTION_ALT: u32 = 0xea62_c800;
pub const LAYER_INSERT: u32 = 0xc9dc_0a61;
pub const LAYER_POSITIONED: u32 = 0x49e7_b4b0;

/// Dispatch messages (`HandleDispatchManagerMessages`).
pub const MSG_DISPATCH_A: u32 = <msg::DispatchMsgPickup as MessageId>::ID;
pub const MSG_DISPATCH_B: u32 = <msg::DispatchMsgFollow as MessageId>::ID;
pub const MSG_DISPATCH_SOUND_1: u32 = <msg::DispatchEnded as MessageId>::ID;
pub const MSG_DISPATCH_SOUND_2: u32 = <msg::DispatchBegun as MessageId>::ID;
/// The sounds of the two cases (v14).
pub const DISPATCH_SOUND_1: u32 = 0x09c6_6951;
pub const DISPATCH_SOUND_2: u32 = 0x29d9_9e9e;
/// The bitmask of the data1 < 7 that play (99 = bits 0, 1, 5, 6).
pub const DISPATCH_SOUND_MASK: u64 = 99;
/// The class and IID for creating events on the sound system.
pub const SND_EVENT_CLASS: u32 = 0xea45_1903;
pub const IID_SND_EVENT: u32 = 0x5b52_3ba4;

/// Torch events, handled when the torch control messages arrive.
pub const TORCH_MOVE: u32 = 0xaa96_fe8f;
pub const TORCH_DRAG: u32 = 0x4a10_6126;
pub const TORCH_STOP: u32 = 0x8a10_611a;
pub const TORCH_MOUSE_UP: u32 = 0x0a10_6122;
pub const TORCH_MOUSE_DOWN: u32 = 0x8a10_611d;
pub const TORCH_END: u32 = 0x2a10_6113;
/// The ids that the torch posts to the sound system.
pub const SND_STOP: u32 = 0x6a45_1908;
pub const SND_SET_VOLUME: u32 = 0x4a45_1915;
pub const SND_FLARE_OFF: u32 = 0x6a10_ac51;
pub const SND_FLARE_ON: u32 = 0x6a10_abcf;
pub const SND_TORCH_A: u32 = 0x0a10_ad41;
pub const SND_TORCH_B: u32 = 0x2aa7_3c50;

/// Torch constants: 100.0 (ms per speed step), 60.0 (speed cap), 0.5 (blend with the previous speed), 424.0 (volume scale).
const TORCH_MS_PER_SPEED: f32 = 100.0;
const TORCH_MAX_SPEED: f32 = 60.0;
const TORCH_HALF: f32 = 0.5;
const TORCH_VOLUME_SPAN: f32 = 424.0;

// ---------------------------------------------------------------------------------------------
// Slot calls
// ---------------------------------------------------------------------------------------------

/// An argument of a slot call.
#[derive(Clone)]
pub enum A {
    /// Integer or bool (integer register).
    I(u64),
    /// Float (xmm).
    F(f32),
    /// Interface pointer (may be null).
    Obj(Option<Rc<dyn HObj>>),
    /// The handler itself, on the subobject at the given offset (0x0, 0x8, 0x10, 0x18).
    Me(u8),
    /// Pointer to an input Vector3.
    V3([f32; 3]),
    /// `char const*` (C string).
    Str(String),
    /// Pointer to an input struct of u32 (or null).
    Data(Option<Vec<u32>>),
    /// Output parameter (the address on the original's stack): the result comes back in the [`R`].
    Out,
}

/// What a slot returns: `i` is the rax, `obj` the interface pointer returned (in rax or in the output
/// parameter), `out` what the slot wrote into an output data parameter (Vector3 in f32 bits, or
/// the 4-int rectangle).
#[derive(Clone, Default)]
pub struct R {
    pub i: u64,
    pub obj: Option<Rc<dyn HObj>>,
    pub out: [u32; 4],
    /// The string a file-system lookup returns (the data directory).
    pub s: Option<String>,
}

impl R {
    /// O `al` (retorno bool).
    pub fn b(&self) -> bool {
        self.i.trunc::<u8>() != 0
    }
}

/// A COM object of the original seen through the vtable's slots (see the module doc).
pub trait HObj: Any {
    /// `(*this)->f<off>(this, args...)`.
    fn vcall(&self, off: u16, args: &[A]) -> R;
    /// The object's address, what the original uses as an id when it truncates the pointer
    /// ([`id32`]). A face over a port object answers the wrapped object's address, so the same
    /// object gives the same id whatever face carries it.
    fn identity(&self) -> usize {
        std::ptr::from_ref::<Self>(self).cast::<()>() as usize
    }
    /// The COM object behind an [`UnknownObj`](faces::UnknownObj) (a message's Object/void slot
    /// that was no slot object); None for the other objects.
    fn unknown(&self) -> Option<Rc<dyn framework::Object>> {
        None
    }
    /// The framework message behind a [`MessageObj`] (what the message post call sends); None for
    /// the other objects.
    fn message(&self) -> Option<Rc<framework::message2::StandardMessage>> {
        None
    }
    /// The sound event behind an event slot object (what event creation made and the post call
    /// sends); None for the other objects.
    fn snd_event(&self) -> Option<Rc<sound::gzsound::event::SndEvent>> {
        None
    }
}

/// `(*o)->f8(o)`: `AddRef`.
fn add_ref(o: &dyn HObj) {
    o.vcall(0x8, &[]);
}

/// `(*o)->f10(o)`: Release.
fn release(o: &Rc<dyn HObj>) {
    o.vcall(0x10, &[]);
}

/// `(*o)->f0(o, iid, &p)`: the interface lookup; the bool and the pointer.
fn qi(o: &dyn HObj, iid: u32) -> (bool, Option<Rc<dyn HObj>>) {
    let r = o.vcall(0x0, &[A::I(u64::from(iid)), A::Out]);
    (r.b(), r.obj)
}

/// Looks up a system service on the framework by service id and interface id.
fn get_service(fw: &dyn HObj, sid: u32, iid: u32) -> Option<Rc<dyn HObj>> {
    fw.vcall(0x28, &[A::I(u64::from(sid)), A::I(u64::from(iid)), A::Out]).obj
}

/// The pointer truncated to 32 bits that the original uses as an id (see the module doc).
pub fn id32(o: &Rc<dyn HObj>) -> u32 {
    o.identity().trunc::<u32>()
}

/// `Vector3` written by a slot (`out[0..3]` as f32 bits).
fn vec3(r: &R) -> [f32; 3] {
    [f32::from_bits(r.out[0]), f32::from_bits(r.out[1]), f32::from_bits(r.out[2])]
}

use crate::thread_state::THREAD_STATE;
use framework::cast::*;
use framework::x86::cvttss2si64;

/// The globals that the handler uses (see the module doc).
pub trait AudioEventHandlerEnv {
    /// The framework, found through the service lookup; `None` = nulo.
    fn framework(&self) -> Option<Rc<dyn HObj>>;
    /// `SL::spMS` (MessageServer).
    fn ms(&self) -> Option<Rc<dyn HObj>>;
    /// `SL::spMS2` (MessageServer2Interface).
    fn ms2(&self) -> Option<Rc<dyn HObj>>;
    /// `SL::spSS` (the UI sound).
    fn ss(&self) -> Option<Rc<dyn HObj>>;
    /// `SL::spCity`.
    fn city(&self) -> Option<Rc<dyn HObj>>;
    /// Two values read from the view utilities, without checking for null.
    fn view_utilities_f30(&self) -> [u32; 2];
    /// `GS()`.
    fn gs(&self) -> Option<Rc<dyn HObj>>;
    /// `SS()`.
    fn sound_system(&self) -> Option<Rc<dyn HObj>>;
    /// `new StandardMessage()` (refcount 0).
    fn new_message2_standard(&self) -> Rc<dyn HObj>;
}

thread_local! {
    static ENV: RefCell<Option<Rc<dyn AudioEventHandlerEnv>>> = const { RefCell::new(None) };
}

/// Installs the globals (what `SL::On`* and the framework do in the original).
pub fn set_env(env: Option<Rc<dyn AudioEventHandlerEnv>>) {
    let old = ENV.with(|e| std::mem::replace(&mut *e.borrow_mut(), env));
    drop(old);
}

fn env() -> Rc<dyn AudioEventHandlerEnv> {
    ENV.with(|e| e.borrow().clone()).expect("AudioEventHandlerEnv not installed (set_env)")
}

// ---------------------------------------------------------------------------------------------
// Torch statics
// ---------------------------------------------------------------------------------------------

/// State kept between torch events: last x and y, last time, mouse-pressed flag, flared flag, last velocity.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TorchStatics {
    pub last_x: i32,
    pub last_y: i32,
    pub last_time: u32,
    pub mouse_pressed: u8,
    pub flared: u8,
    pub last_velocity: f32,
}

/// The torch statics.
pub fn torch_statics() -> TorchStatics {
    THREAD_STATE.with(|tls| std::cell::Cell::get(&tls.torch))
}

/// Swaps the torch statics (tests).
pub fn set_torch_statics(s: TorchStatics) {
    THREAD_STATE.with(|tls| tls.torch.set(s));
}

// ---------------------------------------------------------------------------------------------
// AudioEventHandler
// ---------------------------------------------------------------------------------------------

/// The timer, constructed with unit 4 (ms); whoever uses it is `handle_automata_messages`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HandlerTimer {
    pub units: u32,
    /// The `SDL_GetTicks()` of the start (0: stopped).
    pub start: u64,
    /// The accumulated time of the stops.
    pub accumulated: u64,
}

impl HandlerTimer {
    /// Creates a stopped timer in the given units.
    pub fn new(units: u32) -> Self {
        Self { units, start: 0, accumulated: 0 }
    }
    /// Whether the timer is running.
    pub fn is_timer_running(&self) -> bool {
        self.start != 0
    }
    /// Restarts the timer: the start time is now (SDL ticks) and the accumulated time is reset to 0.
    pub fn restart(&mut self) {
        self.start = u64::from(av_win::rz::ticks_ms() as u32);
        self.accumulated = 0;
    }
    /// Elapsed time since start plus accumulated, in milliseconds: multiplied by 1000 for unit 3, unchanged for unit 4, divided by 1000 for unit 5 and by 60000 for unit 6; 0 for other units.
    pub fn get_elapsed_time(&self) -> u32 {
        let mut total = self.accumulated;
        if self.start != 0 {
            total = total.wrapping_sub(self.start).wrapping_add(u64::from(av_win::rz::ticks_ms() as u32));
        }
        match self.units {
            3 => (total.trunc::<u32>()).wrapping_mul(1000),
            4 => total.trunc::<u32>(),
            5 => (total / 1000).trunc::<u32>(),
            6 => (total / 60000).trunc::<u32>(),
            _ => 0,
        }
    }
}

/// The message of the old message target, only what the modal message handling reads: the type
/// and the window.
pub struct Message {
    pub msg_type: u32,
    pub win: Option<Rc<dyn HObj>>,
}

/// AudioEventHandler.
pub struct AudioEventHandler {
    /// A system service pointer to the radio interface.
    pub radio: RefCell<Option<Rc<dyn HObj>>>,
    /// A system service pointer to the sound system.
    pub snd_sys: RefCell<Option<Rc<dyn HObj>>>,
    /// A pointer to the audio scape manager.
    pub scape_manager: RefCell<Option<Rc<dyn HObj>>>,
    pub initialized: Cell<bool>,
    pub ref_count: Cell<i32>,
    pub occupant_manager: Cell<[u32; 2]>,
    /// A list of window pointers (its size is the `len`).
    pub modal_windows: RefCell<Vec<Rc<dyn HObj>>>,
    pub timer: Cell<HandlerTimer>,
    pub timer_delay: Cell<u32>,
    /// Exists only in Avenue: the `Rc` that [`Self::create`] made, for the faces the handler
    /// hands out as itself.
    /// Self handle: `&self` methods hand the object out (service registration, message
    /// targets, callbacks), where no `Rc` reaches them.
    pub me: std::rc::Weak<Self>,
}

impl AudioEventHandler {
    /// Creates the handler with the radio and sound system from the framework (null without a framework). Other fields are zeroed, the list is empty, and the timer is in unit 4.
    pub fn new() -> Self {
        Self::with_me(std::rc::Weak::new())
    }

    /// The constructor's body with the port-only `me` (see [`Self::create`]).
    fn with_me(me: std::rc::Weak<Self>) -> Self {
        let fw = env().framework();
        let radio = fw.as_ref().and_then(|f| get_service(&**f, SID_RADIO, IID_IGZ_RADIO));
        let fw = env().framework();
        let snd_sys = fw.as_ref().and_then(|f| get_service(&**f, SID_SND_SYS, IID_IGZ_SND_SYS));
        Self {
            radio: RefCell::new(radio),
            snd_sys: RefCell::new(snd_sys),
            scape_manager: RefCell::new(None),
            initialized: Cell::new(false),
            ref_count: Cell::new(0),
            occupant_manager: Cell::new([0, 0]),
            modal_windows: RefCell::new(Vec::new()),
            timer: Cell::new(HandlerTimer::new(4)),
            timer_delay: Cell::new(0),
            me,
        }
    }

    /// Returns the offset of the requested interface, adding a reference: the init/shutdown interface at 0x18, message target 2 at 0x10, and the unknown interface (id 1) and the sound event handler at 0. None for others.
    pub fn query_interface(&self, iid: u32) -> Option<u8> {
        let off = match iid {
            IID_IGZ_INIT_SHUTDOWN => 0x18,
            IID_IGZ_MESSAGE_TARGET2 => 0x10,
            IID_IGZUNKNOWN | IID_IGZ_SND_EVENT_HANDLER => 0x0,
            _ => return None,
        };
        self.add_ref();
        Some(off)
    }

    /// Increments the reference count and returns it.
    pub fn add_ref(&self) -> u32 {
        let n = self.ref_count.get().wrapping_add(1);
        self.ref_count.set(n);
        n.cast_unsigned()
    }

    /// Decrements the reference count and returns it. When it drops below 2, the object is destroyed (see the module doc) and 0 is returned.
    pub fn release(&self) -> u32 {
        let n = self.ref_count.get();
        if n >= 2 {
            self.ref_count.set(n - 1);
            return (n - 1).cast_unsigned();
        }
        0
    }

    /// Only runs when initialized. Without the framework or the sound system it returns false.
    /// Removes the handler from the sound system, releases the scape manager, turns the radio off and releases it, removes the 13 messages from the second message server and the 2 modal ones from the global message server, then clears the initialized flag.
    pub fn shutdown(&self) -> bool {
        if !self.initialized.get() {
            return true;
        }
        let Some(fw) = env().framework() else { return false };
        let Some(ss) = get_service(&*fw, SID_SND_SYS, IID_IGZ_SND_SYS) else { return false };
        ss.vcall(0x80, &[A::Me(0)]);
        let sm = self.scape_manager.borrow_mut().take();
        if let Some(sm) = sm {
            release(&sm);
        }
        let radio = self.radio.borrow().clone();
        if let Some(r) = &radio {
            r.vcall(0xb8, &[A::I(0)]);
        }
        // SysServPtr<Radio>::operator=(0): releases the old one.
        let old = self.radio.borrow_mut().take();
        if let Some(r) = old {
            release(&r);
        }
        let ms2 = env().framework().and_then(|f| get_service(&*f, SID_MESSAGE_SERVER2, IID_IGZ_MESSAGE_SERVER2));
        let ms2 = ms2.expect("cIGZMessageServer2 null: the original dereferences without checking");
        for m in SHUTDOWN_MS2_MESSAGES {
            ms2.vcall(0x30, &[A::Me(0x10), A::I(u64::from(m))]);
        }
        let ms = env().ms();
        if let Some(ms) = &ms {
            add_ref(&**ms);
        }
        let ms = ms.expect("SL::spMS null: the original dereferences without checking");
        ms.vcall(0x30, &[A::Me(0x8), A::I(u64::from(MSG_MODAL_BEGIN))]);
        ms.vcall(0x30, &[A::Me(0x8), A::I(u64::from(MSG_MODAL_END))]);
        self.initialized.set(false);
        release(&ms);
        release(&ms2);
        release(&ss);
        true
    }

    /// The modal notification: gets the graphics service, adds a reference, queries interface
    /// 0x3ac7a210, and then turns the modal on or off, depending on `off`.
    fn modal_notify(&self, off: u16) {
        let gs = env().gs().expect("RZ::GS() null: the original dereferences without checking");
        let Some(graphics) = gs.vcall(0x78, &[]).obj else { return };
        add_ref(&*graphics);
        let (ok, l48) = qi(&*graphics, IID_MODAL_NOTIFIER);
        if ok {
            let l = l48.as_ref().expect("InterfaceLookup true with null pointer");
            if let Some(modal) = l.vcall(0x18, &[]).obj {
                modal.vcall(off, &[A::Me(0x10), A::I(u64::from(MSG_MODAL_NOTIFY))]);
            }
        }
        if let Some(l) = &l48 {
            release(l);
        }
        release(&graphics);
    }

    /// Opening a modal window keeps it (adding a reference) at the end of the list; the first one turns the mouse notification on. Closing removes the last window, releases it and, when the list is empty, turns the notification off.
    /// The global message2 service is wrapped in add-ref and release.
    pub fn handle_modal_messages(&self, msg: &Message) {
        let message2 = env().ms2();
        if let Some(m) = &message2 {
            add_ref(&**m);
        }
        if msg.msg_type == MSG_MODAL_BEGIN {
            if self.modal_windows.borrow().is_empty() {
                self.modal_notify(0x28);
            }
            let w = msg.win.clone().expect("null window: the original dereferences without checking");
            add_ref(&*w);
            self.modal_windows.borrow_mut().push(w);
        } else if msg.msg_type == MSG_MODAL_END {
            let w = self.modal_windows.borrow_mut().pop().expect("modal list empty: the original reads the sentinel");
            release(&w);
            if self.modal_windows.borrow().is_empty() {
                self.modal_notify(0x30);
            }
        }
        if let Some(m) = &message2 {
            release(m);
        }
    }

    /// A click (message type 7, 8 or 9) outside the rectangle of the last modal window (compared as signed values) plays the sound from the global sound service. Without that service it returns false.
    pub fn handle_mouse_messages_for_modal_window(&self, msg: &dyn HObj) -> bool {
        let last_window = self.modal_windows.borrow().last().cloned();
        if let Some(w) = &last_window {
            add_ref(&**w);
        }
        let (ok, l40) = qi(msg, IID_MOUSE_MESSAGE);
        let mut allowed = true;
        if ok {
            let l = l40.as_ref().expect("InterfaceLookup true with null pointer");
            let hit = l.vcall(0x48, &[]).i.trunc::<u32>() == 7
                || l.vcall(0x48, &[]).i.trunc::<u32>() == 9
                || l.vcall(0x48, &[]).i.trunc::<u32>() == 8;
            if hit {
                let w = last_window.as_ref().expect("modal list empty: the original reads the sentinel");
                let rc = w.vcall(0x180, &[A::Out]).out;
                let x = (l.vcall(0x50, &[]).i.trunc::<u32>()).cast_signed();
                let y = ((l.vcall(0x50, &[]).i >> 32) as u32).cast_signed();
                let (left, top, right, bottom) =
                    (rc[0].cast_signed(), rc[1].cast_signed(), rc[2].cast_signed(), rc[3].cast_signed());
                if left > x || top > y || right < x || bottom < y {
                    match env().ss() {
                        None => allowed = false,
                        Some(ss) => {
                            add_ref(&*ss);
                            ss.vcall(
                                0x50,
                                &[A::I(1), A::I(u64::from(SND_MODAL_CLICK_OUTSIDE)), A::I(0), A::I(0), A::I(0)],
                            );
                            release(&ss);
                        }
                    }
                }
            }
        }
        if let Some(l) = &l40 {
            release(l);
        }
        if let Some(w) = &last_window {
            release(w);
        }
        allowed
    }

    /// The message 0x2a3ad653 changes the station: data1 0 selects 'kmay', 1 selects 'krgn' (others do nothing). The fade comes from data2 when present, otherwise the default fade-out time.
    /// Other types, and a message without the standard interface, return false.
    pub fn handle_radio_messages(&self, msg: Option<&Rc<dyn HObj>>) -> bool {
        let Some(msg) = msg else { return false };
        let (ok, l48) = qi(&**msg, IID_IGZ_MESSAGE2_STANDARD);
        let handled = if ok {
            let l = l48.as_ref().expect("InterfaceLookup true with null pointer");
            if l.vcall(0x20, &[]).i.trunc::<u32>() == MSG_RADIO_STATION {
                let station = l.vcall(0x48, &[]).i.trunc::<u32>();
                let mut fade = crate::audio_preferences::tuner_vars().3;
                if l.vcall(0x68, &[]).b() {
                    fade = l.vcall(0x70, &[]).i.trunc::<u32>();
                }
                if station == 0 {
                    self.set_radio_station("kmay", fade, true);
                } else if station == 1 {
                    self.set_radio_station("krgn", fade, true);
                }
                true
            } else {
                false
            }
        } else {
            false
        };
        if let Some(l) = &l48 {
            release(l);
        }
        handled
    }

    /// The OccupantInterface of the message's `Object` (`l80->f100()`, QI 0xa821ef94, without checking for null).
    fn message_occupant(l80: &dyn HObj) -> Option<Rc<dyn HObj>> {
        let unk = l80.vcall(0x100, &[]).obj.expect("Object null: the original dereferences without checking");
        qi(&*unk, IID_OCCUPANT).1
    }

    /// The occupant's position: `occ->f180()->f40(&v)`.
    fn occupant_position(occ: &Rc<dyn HObj>) -> [f32; 3] {
        let v = occ.vcall(0x180, &[]).obj.expect("+0x180 null: the original dereferences without checking");
        vec3(&v.vcall(0x40, &[A::Out]))
    }

    /// Construction messages put, move and remove instances of the scape manager at the position of the occupant or object named by the message's unknown interface. No message or no scape manager: false.
    pub fn handle_construction_messages(&self, msg: Option<&Rc<dyn HObj>>) -> bool {
        let Some(msg) = msg else { return false };
        if self.scape_manager.borrow().is_none() {
            return false;
        }
        let sm = || self.scape_manager.borrow().clone();
        let (_, l80) = qi(&**msg, IID_IGZ_MESSAGE2_STANDARD);
        let Some(l80) = l80 else { return false };
        let handled = match msg.vcall(0x20, &[]).i.trunc::<u32>() {
            MSG_CONSTRUCTION_UPDATE => 'c: {
                if l80.vcall(0x100, &[]).obj.is_none() {
                    break 'c false;
                }
                let object_id = l80.vcall(0x48, &[]).i.trunc::<u32>();
                let occ_flags = l80.vcall(0x98, &[]).i.trunc::<u8>();
                let Some(occ) = Self::message_occupant(&*l80) else { break 'c true };
                let Some(sm) = sm() else {
                    release(&occ);
                    break 'c false;
                };
                let pos = Self::occupant_position(&occ);
                let layer = if occ_flags & 2 == 0 { LAYER_CONSTRUCTION } else { LAYER_CONSTRUCTION_ALT };
                sm.vcall(0x78, &[A::I(u64::from(layer)), A::I(u64::from(object_id)), A::V3(pos), A::F(0.0)]);
                release(&occ);
                true
            }
            MSG_CONSTRUCTION_INSERT => 'c: {
                if l80.vcall(0x100, &[]).obj.is_none() {
                    break 'c false;
                }
                let unk = l80.vcall(0x100, &[]).obj.expect("Object null: the original dereferences without checking");
                let (ok, l72) = qi(&*unk, IID_POSITIONED);
                let mut not_inserted = true;
                if ok && let Some(sm) = sm() {
                    let o = l72.as_ref().expect("InterfaceLookup true with null pointer");
                    let pos = vec3(&o.vcall(0x40, &[A::Out]));
                    sm.vcall(0x60, &[A::I(u64::from(LAYER_INSERT)), A::I(u64::from(id32(o))), A::V3(pos), A::F(0.0)]);
                    not_inserted = false;
                }
                if let Some(o) = &l72 {
                    release(o);
                }
                !not_inserted
            }
            MSG_CONSTRUCTION_TOGGLE => {
                let object_id = l80.vcall(0x48, &[]).i.trunc::<u32>();
                let has_occupant = if l80.vcall(0x68, &[]).b() { l80.vcall(0x70, &[]).i != 0 } else { false };
                let flags = l80.vcall(0x98, &[]).i.trunc::<u8>();
                let layer = if flags & 2 == 0 { LAYER_CONSTRUCTION } else { LAYER_CONSTRUCTION_ALT };
                let sm = sm().expect("scape manager testado na entrada");
                if !has_occupant {
                    sm.vcall(0x70, &[A::I(u64::from(layer)), A::I(u64::from(object_id))]);
                } else if let Some(occ) = Self::message_occupant(&*l80) {
                    let pos = Self::occupant_position(&occ);
                    sm.vcall(0x60, &[A::I(u64::from(layer)), A::I(u64::from(object_id)), A::V3(pos), A::F(0.0)]);
                    release(&occ);
                }
                true
            }
            MSG_CONSTRUCTION_POSITIONED => 'c: {
                if l80.vcall(0x100, &[]).obj.is_none() {
                    break 'c false;
                }
                let unk = l80.vcall(0x100, &[]).obj.expect("Object null: the original dereferences without checking");
                let (ok, l72) = qi(&*unk, IID_POSITIONED);
                let mut not_inserted = true;
                if ok
                    && let Some(sm) = sm()
                    && l80.vcall(0x40, &[]).b()
                {
                    let handled_pos = l80.vcall(0x48, &[]).i;
                    let o = l72.as_ref().expect("InterfaceLookup true with null pointer");
                    let pos = vec3(&o.vcall(0x40, &[A::Out]));
                    if handled_pos == 0 {
                        sm.vcall(0x70, &[A::I(u64::from(LAYER_POSITIONED)), A::I(u64::from(id32(o)))]);
                    } else {
                        sm.vcall(
                            0x60,
                            &[A::I(u64::from(LAYER_POSITIONED)), A::I(u64::from(id32(o))), A::V3(pos), A::F(0.0)],
                        );
                    }
                    not_inserted = false;
                }
                if let Some(o) = &l72 {
                    release(o);
                }
                !not_inserted
            }
            _ => true,
        };
        release(&l80);
        handled
    }

    /// Closing the city clears the scape manager's instance and turns off the 11 messages. Opening the city turns them on, copies two fields from the view utilities and, when the city is established, posts 0x2a3ad653 with data1 0 (the radio station).
    /// Opening without a scape manager returns false, as does a missing sound system.
    pub fn handle_city_init_shutdown_messages(&self, msg: Option<&Rc<dyn HObj>>) -> bool {
        let Some(msg) = msg else { return false };
        let (_, l48) = qi(&**msg, IID_IGZ_MESSAGE2_STANDARD);
        let Some(l48) = l48 else { return false };
        let handled = if self.snd_sys.borrow().is_none() {
            false
        } else {
            match msg.vcall(0x20, &[]).i.trunc::<u32>() {
                MSG_CITY_SHUTDOWN => {
                    let sm = self.scape_manager.borrow().clone();
                    if let Some(sm) = &sm {
                        sm.vcall(0x40, &[A::I(0), A::I(0)]);
                    }
                    let fw =
                        env().framework().expect("RZGetFramework() null: the original dereferences without checking");
                    let l40 = get_service(&*fw, SID_MESSAGE_SERVER2, IID_IGZ_MESSAGE_SERVER2)
                        .expect("cIGZMessageServer2 null: the original dereferences without checking");
                    for m in CITY_MS2_MESSAGES {
                        l40.vcall(0x30, &[A::Me(0x10), A::I(u64::from(m))]);
                    }
                    release(&l40);
                    true
                }
                MSG_CITY_INIT => {
                    let l40 =
                        env().framework().and_then(|f| get_service(&*f, SID_MESSAGE_SERVER2, IID_IGZ_MESSAGE_SERVER2));
                    let l40 = l40.expect("cIGZMessageServer2 null: the original dereferences without checking");
                    for m in CITY_MS2_MESSAGES {
                        l40.vcall(0x28, &[A::Me(0x10), A::I(u64::from(m))]);
                    }
                    let failed = if self.scape_manager.borrow().is_none() {
                        true
                    } else {
                        self.occupant_manager.set(env().view_utilities_f30());
                        if let Some(city) = env().city()
                            && city.vcall(0xb0, &[]).b()
                        {
                            let m = env().new_message2_standard();
                            add_ref(&*m);
                            m.vcall(0x28, &[A::I(u64::from(MSG_RADIO_STATION))]);
                            m.vcall(0x58, &[A::I(0)]);
                            let ms2 = env().ms2().expect("SL::spMS2 null: the original dereferences without checking");
                            ms2.vcall(0x20, &[A::Obj(Some(m.clone())), A::I(0)]);
                            release(&m);
                        }
                        false
                    };
                    release(&l40);
                    !failed
                }
                _ => true,
            }
        };
        release(&l48);
        handled
    }

    /// Runs only with data1 present.
    /// For 0xc9f1011a and 0x49f10111: if the unknown interface answers 0xc9b6d7d6, the handler proceeds.
    /// For 0x894671f6 and 0xe94671eb with data1 < 7 in bitmask 99 and a non-null unknown interface (32 bits): creates the sound's event (slot 0x70) and dispatches it on the sound system (slot 0x48).
    /// Without a sound system: false.
    pub fn handle_dispatch_manager_messages(&self, msg: Option<&Rc<dyn HObj>>) -> bool {
        let Some(msg) = msg else { return false };
        let (_, l56) = qi(&**msg, IID_IGZ_MESSAGE2_STANDARD);
        let Some(l56) = l56 else { return false };
        let snd = self.snd_sys.borrow().clone();
        let handled = match &snd {
            None => false,
            Some(_) if !l56.vcall(0x40, &[]).b() => false,
            Some(snd) => {
                let kind = l56.vcall(0x48, &[]).i.trunc::<u32>();
                let object_id = l56.vcall(0x100, &[]).obj.as_ref().map_or(0, id32);
                let play = |sound_id: u32| {
                    if (DISPATCH_SOUND_MASK >> kind) & 1 != 0 && object_id != 0 {
                        let l48 = snd
                            .vcall(
                                0x70,
                                &[
                                    A::I(u64::from(SND_EVENT_CLASS)),
                                    A::I(u64::from(IID_SND_EVENT)),
                                    A::Out,
                                    A::I(u64::from(sound_id)),
                                    A::I(u64::from(object_id)),
                                    A::I(0),
                                    A::I(0),
                                ],
                            )
                            .obj;
                        snd.vcall(0x48, &[A::Obj(l48.clone())]);
                        if let Some(l) = &l48 {
                            release(l);
                        }
                    }
                    true
                };
                match msg.vcall(0x20, &[]).i.trunc::<u32>() {
                    MSG_DISPATCH_A | MSG_DISPATCH_B => match l56.vcall(0x100, &[]).obj {
                        None => false,
                        Some(unk) => {
                            add_ref(&*unk);
                            let (supported, l48) = qi(&*unk, IID_DISPATCH_TEST);
                            if let Some(l) = &l48 {
                                release(l);
                            }
                            release(&unk);
                            supported
                        }
                    },
                    MSG_DISPATCH_SOUND_1 if kind < 7 => play(DISPATCH_SOUND_1),
                    MSG_DISPATCH_SOUND_2 if kind < 7 => play(DISPATCH_SOUND_2),
                    _ => true,
                }
            }
        };
        release(&l56);
        handled
    }

    /// Mouse speed is the distance since the last position divided by (elapsed ms / 100), capped at 60, plus the previous speed, times 0.5. That speed sets the torch sounds' volume to 424 * v / 60.
    /// Stores position, time and speed for the next event. Always returns false. Without a scape manager, or without the sound service, it exits earlier.
    pub fn handle_torch_control_messages(&self, ev: Option<&Rc<dyn HObj>>) -> bool {
        if self.scape_manager.borrow().is_none() {
            return false;
        }
        let Some(ss) = env().sound_system() else { return false };
        add_ref(&*ss);
        let Some(a2) = ev else {
            release(&ss);
            return false;
        };
        let data = || a2.vcall(0x30, &[]).obj.expect("+0x30 null: the original dereferences without checking");
        let x = (data().vcall(0x48, &[]).i.trunc::<u32>()).cast_signed();
        let y = (data().vcall(0x70, &[]).i.trunc::<u32>()).cast_signed();
        let time = data().vcall(0x98, &[]).i.trunc::<u32>();
        let mut st = torch_statics();
        let speed = if time == st.last_time {
            0.0f32
        } else {
            let elapsed = time.wrapping_sub(st.last_time);
            let dx = x.to_f32_lossy() - st.last_x.to_f32_lossy();
            let dy = y.to_f32_lossy() - st.last_y.to_f32_lossy();
            (dx * dx + dy * dy).sqrt() / (u64::from(elapsed).to_f32_lossy() / TORCH_MS_PER_SPEED)
        };
        // minss %xmm0(v17), %xmm1(60): 60 < v17 ? 60 : v17 (NaN stays NaN).
        let total_speed = (if TORCH_MAX_SPEED < speed { TORCH_MAX_SPEED } else { speed }) + st.last_velocity;
        let kind = a2.vcall(0x20, &[]).i.trunc::<u32>();
        let half = total_speed * TORCH_HALF;
        let volume_f = TORCH_VOLUME_SPAN * half / TORCH_MAX_SPEED;
        let volume = cvttss2si64(volume_f).trunc::<i32>();
        let snd = self.snd_sys.borrow().clone();
        let post = |a: u32, b: u32, c: u32| {
            let s = snd.as_ref().expect("cIGZSndSys null: the original dereferences without checking");
            s.vcall(0x50, &[A::I(u64::from(a)), A::I(u64::from(b)), A::I(u64::from(c)), A::I(0), A::I(0)]);
        };
        match kind {
            TORCH_MOVE => {
                if data().vcall(0x48, &[]).i == 0 {
                    if st.flared & 1 != 0 {
                        st.flared = 0;
                        THREAD_STATE.with(|tls| tls.torch.set(st));
                        post(SND_STOP, 0x602, 0);
                        post(SND_STOP, 0x603, 0);
                        post(SND_EVENT_CLASS, SND_FLARE_OFF, 0x601);
                        post(SND_SET_VOLUME, 0x601, 0x400);
                    }
                } else if st.flared & 1 == 0 {
                    st.flared = 1;
                    THREAD_STATE.with(|tls| tls.torch.set(st));
                    post(SND_EVENT_CLASS, SND_FLARE_ON, 0x600);
                    post(SND_SET_VOLUME, 0x600, 0x400);
                    post(SND_EVENT_CLASS, SND_TORCH_A, 0x602);
                    post(SND_SET_VOLUME, 0x602, volume.wrapping_add(600).cast_unsigned());
                    post(SND_EVENT_CLASS, SND_TORCH_B, 0x603);
                    post(SND_SET_VOLUME, 0x603, (1024i32.wrapping_sub(volume)).cast_unsigned());
                    post(SND_STOP, 0x601, 0);
                }
            }
            TORCH_DRAG => {
                if st.mouse_pressed == 1 {
                    let fade_vol = volume.wrapping_add(600).cast_unsigned();
                    post(SND_SET_VOLUME, 0x602, fade_vol);
                    post(SND_SET_VOLUME, 0x603, fade_vol);
                }
            }
            TORCH_STOP => {
                post(SND_STOP, 0x601, 0);
                post(SND_STOP, 0x602, 0);
                post(SND_STOP, 0x603, 0);
            }
            TORCH_MOUSE_UP => st.mouse_pressed = 0,
            TORCH_MOUSE_DOWN => st.mouse_pressed = 1,
            TORCH_END => {
                post(SND_EVENT_CLASS, SND_FLARE_OFF, 0x601);
                post(SND_SET_VOLUME, 0x601, 0x400);
            }
            _ => {}
        }
        st.last_x = x;
        st.last_y = y;
        st.last_time = time;
        st.last_velocity = half;
        THREAD_STATE.with(|tls| tls.torch.set(st));
        release(&ss);
        false
    }
}

impl AudioEventHandler {
    /// Creates the handler on the heap.
    pub fn create() -> Rc<Self> {
        Rc::new_cyclic(|me| Self::with_me(me.clone()))
    }

    /// Automata messages. No message or no scape manager: false. The message is queried for the
    /// standard interface; with it and the sound system present, the handling depends on type:
    /// - 0xa9e3b6e3: with the unknown interface, Data1 and Data2: Data1 0 turns both automaton layers
    ///   off in the scape manager. Otherwise the position turns one layer on (Data1 > 0 picks 0x49de8a94)
    ///   at 50.0. False when something is missing or the position query fails.
    /// - 0xea3ada33: plays the dispatch sound (Data2 1/2/3, with Data1 0 or no layer choice, 0x69f01280
    ///   without Data2) on a newly generated instance id, at the position of the message's
    ///   unknown interface; true. Unlike the original game, when the position query fails this port passes
    ///   zero; the original passes an uninitialized value (stack garbage).
    /// - 0x8a385dd8: with Data1 0xa9f14c47, only every so often. A timer compares its elapsed time against its
    ///   interval, and each firing sets the next interval to `rand()` * 3000 / 32767 + 1000. The object
    ///   0xa9b40f05 in the unknown interface gives the position for the start events (0xea451903 with Data1,
    ///   Data2, 1, 0) and the position event (0xca45190f) on the sound system. False when the query fails.
    /// - 0xaa396960: stop event (0x6a451908, Data2) on the sound system; true.
    /// - Others: true.
    ///   `rand()` is libc's (`framework::libc_rand`), called in the same order. `rand() * 3000` wraps in
    ///   32 bits (`RAND_MAX` on macOS is 0x7fffffff).
    pub fn handle_automata_messages(&self, message: Option<&Rc<dyn HObj>>) -> bool {
        let Some(message) = message else { return false };
        if self.scape_manager.borrow().is_none() {
            return false;
        }
        let (_, l72) = qi(&**message, IID_IGZ_MESSAGE2_STANDARD);
        let snd = self.snd_sys.borrow().clone();
        let result = match (&l72, snd) {
            (Some(l72), Some(snd)) => self.automata_message(message, l72, &snd),
            _ => false,
        };
        if let Some(l72) = &l72 {
            release(l72);
        }
        result
    }

    /// The body of `HandleAutomataMessages` with the message (`l72`) and the SndSysInterface.
    fn automata_message(&self, message: &Rc<dyn HObj>, l72: &Rc<dyn HObj>, snd: &Rc<dyn HObj>) -> bool {
        let scape =
            || self.scape_manager.borrow().clone().expect("+0x30 null: the original dereferences without checking");
        let unk = |m: &Rc<dyn HObj>| m.vcall(0x100, &[]).obj;
        let unk_id = |m: &Rc<dyn HObj>| unk(m).as_ref().map_or(0, id32);
        match message.vcall(0x20, &[]).i.trunc::<u32>() {
            MSG_AUTOMATON_LAYER => {
                if unk(l72).is_none() || !l72.vcall(0x40, &[]).b() || !l72.vcall(0x68, &[]).b() {
                    return false;
                }
                let data1 = (l72.vcall(0x48, &[]).i.trunc::<u32>()).cast_signed();
                if data1 == 0 {
                    let sc = scape();
                    let on_id = unk_id(l72);
                    sc.vcall(0x70, &[A::I(u64::from(LAYER_AUTOMATON_ON)), A::I(u64::from(on_id))]);
                    let sc = scape();
                    let off_id = unk_id(l72);
                    sc.vcall(0x70, &[A::I(u64::from(LAYER_AUTOMATON_OFF)), A::I(u64::from(off_id))]);
                    return true;
                }
                let unk_obj = unk(l72).expect("Object null: the original dereferences without checking");
                let (is_positioned, l80) = qi(&*unk_obj, IID_POSITIONED);
                let handled = if is_positioned {
                    let l64 = vec3(&l80.as_ref().expect("QI true with null pointer").vcall(0x40, &[A::Out]));
                    let sc = scape();
                    let layer_id = unk_id(l72);
                    let layer = if data1 > 0 { LAYER_AUTOMATON_ON } else { LAYER_AUTOMATON_OFF };
                    sc.vcall(0x60, &[A::I(u64::from(layer)), A::I(u64::from(layer_id)), A::V3(l64), A::F(50.0)]);
                    false
                } else {
                    true
                };
                if let Some(l80) = &l80 {
                    release(l80);
                }
                !handled
            }
            MSG_AUTOMATON_DISPATCH => {
                let mut l64 = [0f32; 3];
                let pos_obj = unk(message).expect("Object null: the original dereferences without checking");
                let (has_pos, l80) = qi(&*pos_obj, IID_POSITIONED);
                if has_pos && let Some(l80) = &l80 {
                    l64 = vec3(&l80.vcall(0x40, &[A::Out]));
                    release(l80);
                }
                let layer_choice = if message.vcall(0x40, &[]).b() {
                    (message.vcall(0x48, &[]).i.trunc::<u32>()).cast_signed()
                } else {
                    -1
                };
                let sound_id = if message.vcall(0x68, &[]).b() {
                    match (message.vcall(0x70, &[]).i.trunc::<u32>()).cast_signed() {
                        1 => {
                            if layer_choice != 0 {
                                0x0a5e_802c
                            } else {
                                0x4a5e_7ffc
                            }
                        }
                        2 => {
                            if layer_choice != 0 {
                                0x0a5e_7f51
                            } else {
                                0x2a5e_7f2c
                            }
                        }
                        3 => {
                            if layer_choice != 0 {
                                0x6a5e_8088
                            } else {
                                0x2a5e_8067
                            }
                        }
                        _ => DISPATCH_LAYER_DEFAULT,
                    }
                } else {
                    DISPATCH_LAYER_DEFAULT
                };
                let sc = scape();
                // The sound manager is constructed and its result discarded; the id comes from the GenerateNewInstanceId static.
                let data2 = crate::audio_sound_manager::AudioSoundManager::generate_new_instance_id();
                sc.vcall(0x60, &[A::I(u64::from(sound_id)), A::I(u64::from(data2)), A::V3(l64), A::F(50.0)]);
                true
            }
            MSG_AUTOMATON_SOUND => {
                let sound_kind = l72.vcall(0x48, &[]).i.trunc::<u32>();
                if sound_kind == AUTOMATON_SOUND_TIMED {
                    let mut t = self.timer.get();
                    if t.is_timer_running() && t.get_elapsed_time() < self.timer_delay.get() {
                        return true;
                    }
                    t.restart();
                    self.timer.set(t);
                    let rolled = framework::libc_rand::rand();
                    self.timer_delay.set((rolled.wrapping_mul(3000).cast_unsigned()) / 32767 + 1000);
                }
                let elapsed = unk(l72).expect("Object null: the original dereferences without checking");
                let (next_interval, l96) = qi(&*elapsed, IID_AUTOMATON);
                let handled = if next_interval {
                    let l64 = vec3(&l96.as_ref().expect("QI true with null pointer").vcall(0x38, &[A::Out]));
                    let pos = l72.vcall(0x48, &[]).i.trunc::<u32>();
                    let pos_ok = l72.vcall(0x70, &[]).i.trunc::<u32>();
                    snd.vcall(
                        0x50,
                        &[
                            A::I(u64::from(SND_EVENT_CLASS)),
                            A::I(u64::from(pos)),
                            A::I(u64::from(pos_ok)),
                            A::I(1),
                            A::I(0),
                        ],
                    );
                    let start_id = l72.vcall(0x70, &[]).i.trunc::<u32>();
                    let c = |f: f32| cvttss2si64(f).cast_unsigned();
                    snd.vcall(
                        0x50,
                        &[
                            A::I(u64::from(SND_POSITION)),
                            A::I(u64::from(start_id)),
                            A::I(c(l64[0])),
                            A::I(c(l64[1])),
                            A::I(c(l64[2])),
                        ],
                    );
                    false
                } else {
                    true
                };
                if let Some(l96) = &l96 {
                    release(l96);
                }
                !handled
            }
            MSG_AUTOMATON_STOP => {
                let stop_id = l72.vcall(0x70, &[]).i.trunc::<u32>();
                snd.vcall(0x50, &[A::I(u64::from(SND_STOP)), A::I(u64::from(stop_id)), A::I(0), A::I(0), A::I(0)]);
                true
            }
            _ => true,
        }
    }

    /// Without the sound system, returns true. By event type: 0xaa36d9b6 walks the targets of the sound system with the min/max-distance updater; 0x0baab7a4 passes the event message's Data1 to the sound service object (with 127); the torch events (0x8a10611a, 0x8a10611d, 0xaa96fe8f, 0x0a106122, 0x2a106113, 0x4a106126) go to `HandleTorchControlMessages`. False in all of these.
    /// The callback is passed as a fixed address ([`ENUM_FUNC_UPDATE_MIN_MAX_DISTANCES`]); the sound-system adapter calls [`enum_func_update_min_max_distances`] through it.
    pub fn do_event(&self, event: &Rc<dyn HObj>) -> bool {
        let Some(snd) = self.snd_sys.borrow().clone() else { return true };
        let event_type = (event.vcall(0x20, &[]).i.trunc::<u32>()).cast_signed();
        if event_type <= 0x0a10_6121 {
            if event_type <= 0xaa36_d9b5_u32.cast_signed() {
                if event_type != TORCH_STOP.cast_signed() && event_type != TORCH_MOUSE_DOWN.cast_signed() {
                    return false;
                }
            } else {
                if event_type == EV_UPDATE_MIN_MAX_DISTANCES.cast_signed() {
                    snd.vcall(0x100, &[A::I(ENUM_FUNC_UPDATE_MIN_MAX_DISTANCES), A::I(0), A::I(0)]);
                    return false;
                }
                if event_type != TORCH_MOVE.cast_signed() {
                    return false;
                }
            }
        } else {
            match event_type.cast_unsigned() {
                EV_UI_VOLUME => {
                    let data =
                        event.vcall(0x30, &[]).obj.expect("+0x30 null: the original dereferences without checking");
                    let volume = data.vcall(0x48, &[]).i.trunc::<u32>();
                    let sound_system =
                        env().sound_system().expect("RZ::SS() null: the original dereferences without checking");
                    let l40 = sound_system.vcall(0x150, &[A::Out]).obj;
                    l40.as_ref()
                        .expect("+0x150 null: the original dereferences without checking")
                        .vcall(0x78, &[A::I(127), A::I(u64::from(volume))]);
                    if let Some(l40) = &l40 {
                        release(l40);
                    }
                    return false;
                }
                TORCH_MOUSE_UP | TORCH_END | TORCH_DRAG => {}
                _ => return false,
            }
        }
        self.handle_torch_control_messages(Some(event));
        false
    }
}

/// Address of the min/max-distance enum callback, passed to the sound system.
pub const ENUM_FUNC_UPDATE_MIN_MAX_DISTANCES: u64 = av_sndcodec::mem::IMAGE_BASE + 0x3e_fc6d;
/// `HandleAutomataMessages`: the message types.
pub const MSG_AUTOMATON_LAYER: u32 = <msg::CrowdReactionResult as MessageId>::ID;
pub const MSG_AUTOMATON_DISPATCH: u32 = <msg::AutomatonDispatch as MessageId>::ID;
pub const MSG_AUTOMATON_SOUND: u32 = <msg::AutomatonSound as MessageId>::ID;
pub const MSG_AUTOMATON_STOP: u32 = <msg::AutomatonStop as MessageId>::ID;
/// The two automaton layers in the scape manager (Data1 > 0 / turn off).
pub const LAYER_AUTOMATON_ON: u32 = 0x49de_8a94;
pub const LAYER_AUTOMATON_OFF: u32 = 0xa9de_8b59;
/// The dispatch layer without Data2 or with Data2 outside 1..3.
pub const DISPATCH_LAYER_DEFAULT: u32 = 0x69f0_1280;
/// The Data1 of the sound with a random interval.
pub const AUTOMATON_SOUND_TIMED: u32 = 0xa9f1_4c47;
/// The interface of the automaton (which carries its position).
pub const IID_AUTOMATON: u32 = 0xa9b4_0f05;
/// The position event of the SndSysInterface.
pub const SND_POSITION: u32 = 0xca45_190f;
/// `DoEvent`: the types.
pub const EV_UPDATE_MIN_MAX_DISTANCES: u32 = 0xaa36_d9b6;
pub const EV_UI_VOLUME: u32 = 0x0baa_b7a4;

impl Default for AudioEventHandler {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for AudioEventHandler {
    /// Frees the timer and the list nodes (the windows carry no release), then releases the scape manager, the sound system and the radio, in that order.
    fn drop(&mut self) {
        self.modal_windows.get_mut().clear();
        for slot in [&mut self.scape_manager, &mut self.snd_sys, &mut self.radio] {
            if let Some(o) = slot.get_mut().take() {
                release(&o);
            }
        }
    }
}

impl AudioEventHandler {
    /// Without a radio, does nothing. The radio gives the current station through an output parameter, receives 0 at slot 0xf0, and the station of that id is looked up. When it exists and matches the name, it is returned without switching. Otherwise it switches by name, with the fade `{0, fade_ms}` when `fade` is set, or no fade.
    /// The lookup call passes only the output parameter. The caller (`HandleRadioMessages`) does not read a return value, so this returns nothing.
    pub fn set_radio_station(&self, name: &str, fade_ms: u32, fade: bool) {
        let Some(radio) = self.radio.borrow().clone() else { return };
        let l52 = radio.vcall(0x48, &[A::Out]).out[0];
        radio.vcall(0xf0, &[A::I(0)]);
        let current = radio.vcall(0x58, &[A::I(u64::from(l52))]).obj;
        if let Some(current) = &current {
            let found = radio.vcall(0x68, &[A::Str(name.to_string())]).obj;
            if found.as_ref().is_some_and(|found| Rc::ptr_eq(current, found)) {
                return;
            }
        }
        let l64 = fade.then(|| vec![0, fade_ms]);
        radio.vcall(0x70, &[A::Str(name.to_string()), A::Data(l64)]);
    }
}

/// The target that answers the register-set query rewrites register 32 with its own value (the third argument false). Always true.
pub fn enum_func_update_min_max_distances(target: &dyn HObj, _a1: u32, _data: usize) -> bool {
    let (ok, l32) = qi(target, IID_IGZ_SND_REGISTER_SET);
    if ok {
        let r = l32.as_ref().expect("InterfaceLookup true with null pointer");
        let v = r.vcall(0x20, &[A::I(32)]).i.trunc::<u32>();
        r.vcall(0x18, &[A::I(32), A::I(u64::from(v)), A::I(0)]);
    }
    if let Some(r) = &l32 {
        release(r);
    }
    true
}

impl AudioEventHandler {
    /// Runs once. Without the sound system it returns false; otherwise the handler registers itself with it.
    /// Without the scape manager (looked up by service id) it returns false and subscribes nothing. Otherwise:
    /// - takes the scape manager into its field (`AddRef` the new one, Release the old one);
    /// - with the file system and a radio: sets the radio directory to the data directory plus `kRadioBaseDir`, turns the radio off and sets its volume to 0;
    /// - subscribes the two modal messages on the global message server;
    /// - subscribes the 13 [`INIT_MS2_MESSAGES`] on the second message server;
    /// - initialises the preferences window proc;
    /// - applies the first-run preference defaults: the volume fields (0x6a) are cleared and set from the two sliders (720/1024), bit 0 of 0x28 is set and default music list preferences are applied; otherwise bit 0 of 0x28 is cleared;
    /// - updates the exclusion list for both modes;
    /// - with a radio: sets slot 0xf0 to 1, turns it on or off per the preferences' music flag, and sets its volume from the preferences.
    ///   Sets the initialized flag and returns true.
    ///   The preferences record is reached through `audio_preferences::audio_prefs`. Its audio block sits at record+4, so the record offsets 0x6a, 0x28, 0x10, 0xc and 0x8 are the block's 0x66, 0x24, 0xc, 0x8 and 0x4.
    pub fn init(&self) -> bool {
        use crate::audio_preferences::{self as prefs, AudioPreferencesWinProc as WinProc};
        if self.initialized.get() {
            return true;
        }
        let Some(l112) = env().framework().and_then(|f| get_service(&*f, SID_SND_SYS, IID_IGZ_SND_SYS)) else {
            return false;
        };
        l112.vcall(0x78, &[A::Me(0)]);
        let l104 = env().framework().and_then(|f| get_service(&*f, SID_SCAPE_MANAGER, IID_SCAPE_MANAGER));
        let Some(scape_mgr) = l104 else {
            release(&l112);
            return false;
        };
        let same = self.scape_manager.borrow().as_ref().is_some_and(|o| o.identity() == scape_mgr.identity());
        if !same {
            add_ref(&*scape_mgr);
            let old = self.scape_manager.replace(Some(scape_mgr.clone()));
            if let Some(o) = old {
                release(&o);
            }
        }
        let l96 = env().framework().and_then(|f| get_service(&*f, SID_FILE_SYSTEM, IID_IGZ_FILE_SYSTEM));
        if let Some(fs) = &l96 {
            let dir = fs.vcall(0x38, &[]).s.unwrap_or_default();
            let dir = format!("{dir}{RADIO_BASE_DIR}");
            let radio = self.radio.borrow().clone();
            if let Some(r) = radio {
                r.vcall(0xe8, &[A::Str(dir)]);
                r.vcall(0xb8, &[A::I(0)]);
                r.vcall(0x80, &[A::I(0)]);
            }
        }
        let ms = env().ms().expect("SL::spMS null: the original dereferences it without testing");
        add_ref(&*ms);
        ms.vcall(0x28, &[A::Me(0x8), A::I(u64::from(MSG_MODAL_BEGIN))]);
        ms.vcall(0x28, &[A::Me(0x8), A::I(u64::from(MSG_MODAL_END))]);
        let l88 = env()
            .framework()
            .and_then(|f| get_service(&*f, SID_MESSAGE_SERVER2, IID_IGZ_MESSAGE_SERVER2))
            .expect("cIGZMessageServer2 null: the original dereferences it without testing");
        for m in INIT_MS2_MESSAGES {
            l88.vcall(0x28, &[A::Me(0x10), A::I(u64::from(m))]);
        }
        WinProc::static_init();
        let prefs = prefs::audio_prefs();
        let first_run = prefs.borrow().raw[0x66] != 0;
        if first_run {
            let mut p = prefs.borrow_mut();
            p.raw[0x66] = 0;
            p.set_u32(0x8, WinProc::get_volume_from_slider_value(INIT_MUSIC_SLIDER, 1));
            p.set_u32(0x4, WinProc::get_volume_from_slider_value(INIT_SOUND_SLIDER, 0));
            p.raw[0x24] |= 1;
            drop(p);
            WinProc::set_default_music_list_preferences();
        } else {
            prefs.borrow_mut().raw[0x24] &= 0xfe;
        }
        WinProc::update_exclusion_list(0);
        WinProc::update_exclusion_list(1);
        let radio = self.radio.borrow().clone();
        if let Some(r) = radio {
            r.vcall(0xf0, &[A::I(1)]);
            let (vol, on) = {
                let p = prefs.borrow();
                (p.u32_at(0x8), p.u32_at(0xc) != 0)
            };
            r.vcall(0xb8, &[A::I(u64::from(on))]);
            r.vcall(0x80, &[A::I(u64::from(vol))]);
        }
        self.initialized.set(true);
        release(&l88);
        release(&ms);
        if let Some(fs) = &l96 {
            release(fs);
        }
        release(&scape_mgr);
        release(&l112);
        true
    }

    /// The two modal messages (type with the low bit ignored equals the modal base) go to the modal
    /// message handling; always true.
    /// Unlike the original game, the modal message handling turns the mouse notification on through the
    /// graphics service's canvas, which has no face in this port and is null, so the handler for clicks
    /// outside a modal window is never reached.
    pub fn do_message_gz(&self, msg: &Message) -> bool {
        if msg.msg_type & 0xffff_fffe != MSG_MODAL_BEGIN {
            return true;
        }
        self.handle_modal_messages(msg);
        true
    }

    /// `new StandardMessage`, `AddRef`, SetType(0x2a3ad653), `SetData1`(`station`),
    /// `SL::spMS2->MessagePost(m`, 0) and Release (`DoMessage`, the 0x26d31ec4/0x26d31ec5 cases).
    fn post_radio_station(station: u64) {
        let m = env().new_message2_standard();
        add_ref(&*m);
        m.vcall(0x28, &[A::I(u64::from(MSG_RADIO_STATION))]);
        m.vcall(0x58, &[A::I(station)]);
        let ms2 = env().ms2().expect("SL::spMS2 null: the original dereferences it without testing");
        ms2.vcall(0x20, &[A::Obj(Some(m.clone())), A::I(0)]);
        release(&m);
    }

    /// Null gives false. Otherwise, by message type, true unless stated:
    /// - automata messages go to `HandleAutomataMessages`; dispatch to `HandleDispatchManagerMessages`; construction to `HandleConstructionMessages`; city to `HandleCityInitShutdownMessages`; the radio station message (0x2a3ad653) to `HandleRadioMessages`; the mouse message (0xfa0c6390) to `HandleMouseMessagesForModalWindow`, whose result it returns;
    /// - 0xaa650861: radio slot 0xf0 with data1 != 0;
    /// - 0xaa650860: radio SetVolume(data2) when there is a Data2; then with Data1, TurnOn(data1 == 1) when it changes the radio's state and, when turning on, slot 0x40 with 0;
    /// - 0xaa611b6e: radio slot 0x38 with Void1, then Void1 is released;
    /// - 0x2a611b51: radio slot 0xf8;
    /// - 0x0a611b34: the station of data1 (0 'kmay', 1 'krgn', else none) receives Void2 (slot 0x70) and 1 or 2 (slot 0x60; 1 when Data3 is present and >= 1);
    /// - 0x4348b111: with music on in the preferences, radio TurnOn(data1 != 0) using the message's standard interface;
    /// - 0x4a7fb7e9: sound service DoEvent(0x0baab7a4, data1, 0, 0, 0);
    /// - 0x26d31ec5 / 0x26d31ec4: posts the radio station message with data1 1 / 0.
    pub fn do_message2(&self, msg: Option<&Rc<dyn HObj>>) -> bool {
        let Some(a2) = msg else { return false };
        let radio = || self.radio.borrow().clone();
        match a2.vcall(0x20, &[]).i.trunc::<u32>() {
            0x8a38_5dd8 | 0xa9e3_b6e3 | 0xaa39_6960 | 0xea3a_da33 | MSG_AUTOMATA_UNSUBSCRIBED => {
                self.handle_automata_messages(Some(a2));
            }
            0x8946_71f6 | 0xc9f1_011a | 0xe946_71eb | 0x49f1_0111 => {
                self.handle_dispatch_manager_messages(Some(a2));
            }
            0x89f1_0866 | 0xa9f1_0e45 => {
                self.handle_construction_messages(Some(a2));
            }
            0xaa65_0861 => {
                let data1 = a2.vcall(0x48, &[]).i.trunc::<u32>();
                if let Some(r) = radio() {
                    r.vcall(0xf0, &[A::I(u64::from(data1 != 0))]);
                }
            }
            0xaa65_0860 => {
                let Some(r) = radio() else { return true };
                if a2.vcall(0x68, &[]).b() {
                    let data2 = a2.vcall(0x70, &[]).i.trunc::<u32>();
                    r.vcall(0x80, &[A::I(u64::from(data2))]);
                }
                if !a2.vcall(0x40, &[]).b() {
                    return true;
                }
                let data1_value = a2.vcall(0x48, &[]).i;
                let was_on = r.vcall(0xc0, &[]).b();
                if (data1_value == 1) == was_on {
                    return true;
                }
                r.vcall(0xb8, &[A::I(u64::from(data1_value == 1))]);
                if data1_value == 1 {
                    r.vcall(0x40, &[A::I(0)]);
                }
            }
            0xaa61_1b6e => {
                let Some(void1) = a2.vcall(0x50, &[]).obj else { return true };
                if let Some(r) = radio() {
                    r.vcall(0x38, &[A::Obj(Some(void1.clone()))]);
                }
                release(&void1);
            }
            0x26d3_1ec5 => Self::post_radio_station(1),
            0x26d3_1ec4 => Self::post_radio_station(0),
            0x4348_b111 => {
                if crate::audio_preferences::audio_prefs().borrow().u32_at(0xc) == 0 {
                    return true;
                }
                let (ok, l56) = qi(&**a2, IID_IGZ_MESSAGE2_STANDARD);
                if ok && let Some(r) = radio() {
                    let on = l56.as_ref().expect("InterfaceLookup true with null pointer").vcall(0x48, &[]).i != 0;
                    r.vcall(0xb8, &[A::I(u64::from(on))]);
                }
                if let Some(l) = &l56 {
                    release(l);
                }
            }
            0x4a7f_b7e9 => {
                let data3 = a2.vcall(0x48, &[]).i.trunc::<u32>();
                let station =
                    env().sound_system().expect("RZ::SS() null: the original dereferences it without testing");
                station
                    .vcall(0x30, &[A::I(u64::from(SND_SIM_SPEED)), A::I(u64::from(data3)), A::I(0), A::I(0), A::I(0)]);
            }
            0x0a61_1b34 => {
                let station_obj = a2.vcall(0x48, &[]).i.trunc::<u32>();
                let void2 = a2.vcall(0x78, &[]).obj;
                let station_on =
                    if !a2.vcall(0x90, &[]).b() || (a2.vcall(0x98, &[]).i.trunc::<u32>()) < 1 { 2 } else { 1 };
                let Some(r) = radio() else { return true };
                let name = match station_obj {
                    0 => Some("kmay"),
                    1 => Some("krgn"),
                    _ => None,
                };
                let arg = name.map_or(A::Obj(None), |n| A::Str(n.to_string()));
                let Some(slot_value) = r.vcall(0x68, &[arg]).obj else { return true };
                slot_value.vcall(0x70, &[A::Obj(void2)]);
                slot_value.vcall(0x60, &[A::I(station_on)]);
            }
            0x26d3_1ec1 | 0x26d3_1ec2 => {
                self.handle_city_init_shutdown_messages(Some(a2));
            }
            0x2a61_1b51 => {
                if let Some(r) = radio() {
                    r.vcall(0xf8, &[]);
                }
            }
            MSG_MODAL_NOTIFY => return self.handle_mouse_messages_for_modal_window(&**a2),
            MSG_RADIO_STATION => {
                self.handle_radio_messages(Some(a2));
            }
            _ => {}
        }
        true
    }
}

impl framework::message2::MessageTarget2Interface for AudioEventHandler {
    /// Message-target-2 entry point: handles the delivered message as `do_message2` ([`faces::GameMessageObj`]).
    fn do_message(&self, msg: &framework::message2::MessageRef) -> bool {
        let m: Rc<dyn HObj> = Rc::new(faces::GameMessageObj(msg.clone()));
        self.do_message2(Some(&m))
    }
}

impl av_win::rz::MessageTarget for AudioEventHandler {
    /// Message-target entry point: handles the message as `do_message_gz`. The window is the port message's handle (p2).
    fn do_message(&self, msg: &mut av_win::message::Message) -> bool {
        let m = Message { msg_type: msg.msg_type, win: Some(Rc::new(faces::WinHandleObj(msg.p2))) };
        self.do_message_gz(&m)
    }
}

impl framework::Object for AudioEventHandler {
    // Interfaces the sound system can query this object for: the sound event handler and the base unknown interface.
    // Lifetime is handled by the `Rc` reference count, not explicit AddRef/Release.
    framework::interfaces! { AudioEventHandler {
        dyn sound::SndEventHandler,
        dyn framework::Object,
    } }
}

impl sound::SndEventHandler for AudioEventHandler {
    /// Dispatches a sound event to this handler. The event arrives as [`faces::SndEventObj`].
    fn do_event(&self, evt: &Rc<sound::gzsound::event::SndEvent>) -> bool {
        let e: Rc<dyn HObj> = Rc::new(faces::SndEventObj(evt.clone()));
        AudioEventHandler::do_event(self, &e)
    }
}

/// Exists only in Avenue: the IID of [`SlotObject`], not in the original binary.
pub const IID_PORT_SLOT_OBJECT: u32 = 0xffff_0d80;

/// A slot object stored in a message's `Object` slot, as what [`MessageObj`] hands back.
/// Unlike the original game, the slot is typed (`Rc<dyn Object>`), so a slot object travels in it
/// through a concrete face that exists only in Avenue.
pub struct SlotObject {
    pub obj: Rc<dyn HObj>,
}

framework::concrete_slot!(SlotObject);

impl SlotObject {
    pub fn new(obj: Rc<dyn HObj>) -> Rc<SlotObject> {
        {
            let rc = Rc::new(SlotObject { obj });
            SlotObject::publish_concrete(&rc);
            rc
        }
    }
}

impl framework::object::InterfaceId for SlotObject {
    const IID: u32 = IID_PORT_SLOT_OBJECT;
}
framework::role_slot!(SlotObject);

impl framework::Object for SlotObject {
    framework::interfaces! { SlotObject { struct SlotObject } }
}

/// Exposes the framework message through the standard message interface. Querying for interface `0x65297976` or ID 1 returns the message itself.
/// `GetType` and `SetType`, presence checks `GetHasData1`-`3`, getters `GetData1`-`3`, and `SetData1` are provided. `GetUnknown` returns the wrapped [`SlotObject`] when one is held.
/// `AddRef` and Release do nothing because the `Rc` owns the message.
pub struct MessageObj(pub Rc<framework::message2::StandardMessage>);

impl HObj for MessageObj {
    fn message(&self) -> Option<Rc<framework::message2::StandardMessage>> {
        Some(self.0.clone())
    }
    fn vcall(&self, off: u16, args: &[A]) -> R {
        use framework::message2::Message2;
        let m = &self.0;
        let int = |i: usize| match args.get(i) {
            Some(A::I(v)) => *v,
            _ => 0,
        };
        let mut r = R::default();
        match off {
            0x0 => {
                let iid = int(0).trunc::<u32>();
                if iid == IID_IGZ_MESSAGE2_STANDARD || iid == IID_IGZUNKNOWN {
                    r.i = 1;
                    r.obj = Some(Rc::new(MessageObj(m.clone())));
                }
            }
            0x20 => r.i = u64::from(m.get_type()),
            0x28 => m.set_type(int(0).trunc::<u32>()),
            0x40 => r.i = u64::from(m.get_has_data(1)),
            0x48 => r.i = m.get_data(1),
            0x58 => m.set_data(1, int(0)),
            0x68 => r.i = u64::from(m.get_has_data(2)),
            0x70 => r.i = m.get_data(2),
            0x90 => r.i = u64::from(m.get_has_data(3)),
            0x98 => r.i = m.get_data(3),
            0x50 | 0x78 | 0x100 => r = faces::message_slots(&**m, off, args),
            _ => {}
        }
        r
    }
}

pub mod faces;

#[cfg(test)]
mod init_tests;
