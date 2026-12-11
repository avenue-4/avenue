//! Manages the city's police and fire dispatches, the pylons of the dispatch tool, and the dispatch sources.
//! Fields: an initialized flag, a reference count, a flag for having been read from a save, the message service and city handles, the list of dispatches, the dispatch ID counter, the vehicle view, the active pylon, the available pylons, the tool's dispatch type (8 = none), and the registered dispatch sources.
//! Port conventions: AddRef/Release pairs become Rc clones and drops. The dispatch list is a Vec of `Rc<RefCell<DispatchInfo>>` in list order (new entries are pushed at the end), and no borrow of a node is held across a call that leaves this object.

use ::av_lib::load_save_help::LoadError;
use av_iface::msg::{self, MessageId, Subscriptions};
use av_iface::prelude::ctx;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use av_iface::*;
use av_iface::{DispatchVehicleView_TrackerType, DispatchVehicleViewInterface};
use framework::message2::{
    Message2 as Msg2, MessageRef, MessageServer2Interface, MessageTarget2Interface as Target2, StandardMessage,
    TargetRef,
};

use crate::dispatch_vehicle_view::DispatchVehicleView;
use framework::cast::*;

pub type DispatchInfo = DispatchManager_DispatchInfo;
type Node = Rc<RefCell<DispatchInfo>>;

pub const CLSID_DISPATCH_MANAGER: u32 = 0x4990bd93;
/// Querying for `Serializable` yields its interface.
pub const IID_IGZ_SERIALIZABLE: u32 = 0xe4fda3d4;
/// Querying for `MessageTarget2Interface` yields the interface in `callback`.
pub const IID_IGZ_MESSAGE_TARGET2: u32 = 0x452294aa;

/// Message subscribed to during init: the view changed.
pub const MSG_VIEW_CHANGED: u32 = <msg::ViewChanged as MessageId>::ID;
/// An occupant was removed (void1 = the OccupantInterface).
pub const MSG_OCCUPANT_REMOVED: u32 = <msg::OccupantRemoved as MessageId>::ID;
/// Every dispatched automaton returns to its source occupant.
pub const MSG_RETURN_ALL: u32 = <msg::DisasterEnded as MessageId>::ID;
/// The Automaton callback (void1 = the automaton, data2 = event, data3 = state).
pub const MSG_AUTOMATON_CALLBACK: u32 = <msg::AutomatonCallback as MessageId>::ID;
/// Posted by `BeginDispatch`.
pub const MSG_DISPATCH_BEGUN: u32 = <msg::DispatchBegun as MessageId>::ID;
/// `UpdateDispatchState` posts it when the flag becomes true (state 5); 0xe94671ed when it becomes
/// false.
pub const MSG_DISPATCH_STATE_5: u32 = <msg::DispatchState5 as MessageId>::ID;
/// Posted by `EndDispatch`.
pub const MSG_DISPATCH_ENDED: u32 = <msg::DispatchEnded as MessageId>::ID;

/// Tracker type for each dispatch type 0..6; init uses it for the types in mask 99 = {0, 1, 5, 6}.
const TRACKER_OF_TYPE: [u32; 7] = [1, 0, 1, 1, 1, 0, 1];

/// The tool's type with no tool (Init, `EndDispatchTool`).
const NO_TOOL: u32 = 8;

type PylonFactory = Rc<dyn Fn() -> Rc<dyn PylonOccupantInterface>>;

thread_local! {
    /// Test hook that replaces the pylon-occupant constructor. When unset, [`new_pylon`] builds the av_lib object.
    static PYLON_FACTORY: RefCell<Option<PylonFactory>> = const { RefCell::new(None) };
}

/// Installs a test constructor of the PylonOccupantInterface (see `PYLON_FACTORY`).
pub fn set_pylon_factory(f: Option<PylonFactory>) {
    PYLON_FACTORY.with(|p| *p.borrow_mut() = f);
}

/// Creates a pylon occupant: the av_lib [`PylonOccupantObject`](::av_lib::pylon_occupant_com::PylonOccupantObject), or the test constructor when one is installed.
fn new_pylon() -> Rc<dyn PylonOccupantInterface> {
    let f = PYLON_FACTORY.with(|p| p.borrow().clone());
    match f {
        Some(f) => f(),
        None => ::av_lib::pylon_occupant_com::PylonOccupantObject::new() as Rc<dyn PylonOccupantInterface>,
    }
}

fn ptr_of<T: ?Sized>(r: &Rc<T>) -> *const () {
    Rc::as_ptr(r).cast::<()>()
}

fn same<T: ?Sized>(a: Option<&Rc<T>>, b: Option<&Rc<T>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => ptr_of(a) == ptr_of(b),
        _ => false,
    }
}

/// `SL::spMS2` as a MessageServer2Interface.
fn ms2() -> Option<Rc<dyn MessageServer2Interface>> {
    ctx().try_ms2()
}

/// `SL::spRenderer` as a Render3DInterface.
fn renderer() -> Option<Rc<dyn Render3DInterface>> {
    ctx().try_renderer()
}

/// The `DispatchVehicleView` the manager owns, with the faces the original gets from
/// the same object: the 3D view interface for the renderer and the dispatch vehicle view the
/// interface hands out. Unlike the original game, the view of the port implements neither trait,
/// so this handle forwards to its inherent methods.
pub struct VehicleViewHandle {
    pub view: Rc<DispatchVehicleView>,
}

/// This interface ID of [`DispatchManager`] exists only in Avenue and is not in the original binary.
/// Unlike the original game, the port reads the concrete class through this face.
pub const IID_PORT_DISPATCH_MANAGER: u32 = 0xffff_0db0;
impl framework::object::InterfaceId for DispatchManager {
    const IID: u32 = IID_PORT_DISPATCH_MANAGER;
}
framework::role_slot!(DispatchManager);

/// The view's message target (its `do_message`), set by the owner before Init.
struct ViewTarget(Weak<DispatchVehicleView>);

impl Target2 for ViewTarget {
    fn do_message(&self, msg: &MessageRef) -> bool {
        match self.0.upgrade() {
            Some(v) => v.do_message(msg),
            None => true,
        }
    }
}

/// Tracks an occupant on the vehicle view as the dispatch manager calls it, with no image path (null).
fn view_track_occupant(
    view: &DispatchVehicleView,
    occ: Option<&Rc<dyn OccupantInterface>>,
    tracker: u32,
    id: u32,
) -> u32 {
    view.track_occupant(occ, tracker, id, None)
}

// Reference counting is the view's: there is no last-release action and the `Rc` counts, so the trait defaults stand.
impl Object for VehicleViewHandle {}

impl ViewObject3DInterface for VehicleViewHandle {
    /// Updates the vehicle view over the draw context's [`crate::dispatch_vehicle_view::DispatchDrawContext`] view.
    fn update(&self, dc: &DrawContext) -> bool {
        self.view.update(dc)
    }
    /// The base implementation ignores its arguments and returns 0.
    fn pick(&self, _a: &Vector3, _b: &Vector3, _dc: Option<&DrawContext>, _t: Option<&mut [f32; 3]>) -> bool {
        false
    }
}

impl DispatchVehicleViewInterface for VehicleViewHandle {
    fn flash_indicator(&self, handle: u32, flash: bool, duration: f32) {
        self.view.flash_indicator(handle, flash, duration);
    }
    fn show_all_indicators(&self, tracker: DispatchVehicleView_TrackerType, show: bool) {
        self.view.show_all_indicators(tracker.0.cast_signed(), show);
    }
    fn set_indicator_max(&self, tracker: DispatchVehicleView_TrackerType, max: u32) {
        self.view.set_indicator_max(tracker.0, max);
    }
    fn track_occupant(
        &self,
        occupant: Option<&Rc<dyn OccupantInterface>>,
        tracker: DispatchVehicleView_TrackerType,
        id: u32,
        _name: Option<&EngineString>,
    ) -> u32 {
        view_track_occupant(&self.view, occupant, tracker.0, id)
    }
    fn untrack_occupant(&self, handle: u32, remove_from_city: bool) -> bool {
        self.view.untrack_occupant(handle, remove_from_city)
    }
    fn get_last_screen_icon_rect(&self, handle: u32) -> Option<IntRect> {
        self.view.get_last_screen_icon_rect(handle).map(|r| IntRect {
            left: r.x1,
            top: r.y1,
            right: r.x2,
            bottom: r.y2,
        })
    }
    fn mark_first_track_of_key(&self, key: u8) {
        self.view.mark_first_track_of_key(key);
    }
}

/// Callback target given to the automata, held as the manager's message-target face. `AutomatonInterface::add_callback` takes a `framework::message` target, so this bridge converts each message into a standard message with the same type and data 1..3 before calling `DoMessage`.
struct AutomatonCallback {
    mgr: Weak<DispatchManager>,
}

// This face's AddRef/Release/RefCount forward to the manager, a counted object whose last Release runs Shutdown. They forward through `framework::refcount` so the game observes the same count.
impl Object for AutomatonCallback {
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => self.mgr.upgrade().map_or(0, |m| framework::refcount::add_ref(&*m)),
            framework::refcount::Op::Release => self.mgr.upgrade().map_or(0, |m| framework::refcount::release(&*m)),
            framework::refcount::Op::Get => self.mgr.upgrade().map_or(0, |m| m.ref_count.get()),
        }
    }
}

impl av_iface::MessageTarget2Interface for AutomatonCallback {
    fn do_message(&mut self, msg: &dyn av_iface::Message2) -> bool {
        let Some(m) = self.mgr.upgrade() else { return true };
        let s = StandardMessage::new();
        {
            let mm: &dyn Msg2 = &*s;
            mm.set_type(msg.get_type());
            mm.set_data(1, msg.get_data1());
            mm.set_data(2, msg.get_data2());
            mm.set_data(3, msg.get_data3());
        }
        let r: MessageRef = s;
        m.do_message_impl(&r)
    }
}

/// Plain-data scalars of the dispatch manager (`Copy`, so the `Cell` has no re-entrancy risk).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DispatchState {
    initialized: bool,
    /// Set by Read; Init then resets the tool and tracks the loaded dispatches.
    loaded: bool,
    /// The last dispatch ID.
    last_id: u32,
    /// The dispatch tool's type (`NO_TOOL` = none).
    tool_type: u32,
}

const _: fn() = || {
    fn ok<T: Send + Sync>() {}
    ok::<DispatchState>();
};

impl DispatchState {
    fn initial() -> Self {
        DispatchState { initialized: false, loaded: false, last_id: 0, tool_type: NO_TOOL }
    }
}

macro_rules! state_accessors {
    ($($f:ident : $t:ty => $get:ident, $set:ident;)*) => {
        impl DispatchManager {
            $(
                fn $get(&self) -> $t { self.st.get().$f }
                fn $set(&self, v: $t) {
                    let mut s = self.st.get();
                    s.$f = v;
                    self.st.set(s);
                }
            )*
        }
    };
}
state_accessors! {
    initialized: bool => s_initialized, set_s_initialized;
    loaded: bool => s_loaded, set_s_loaded;
    last_id: u32 => s_last_id, set_s_last_id;
    tool_type: u32 => s_tool_type, set_s_tool_type;
}

/// DispatchManager.
pub struct DispatchManager {
    /// Self handle: Init/Shutdown/Read are interface methods the game calls through `&dyn` that hand
    /// the object to the message server and the automata (`target`, `callback_target`), so no `Rc`
    /// reaches them (docs/ARCHITECTURE.md "COM in the port").
    me: Weak<DispatchManager>,
    st: Cell<DispatchState>,
    /// A counted class (its last Release runs Shutdown, `COUNTED_CLASSES`).
    pub ref_count: framework::refcount::RefCount,
    pub ms2: RefCell<Option<Rc<dyn MessageServer2Interface>>>,
    pub city: RefCell<Option<Rc<dyn CityInterface>>>,
    /// Dispatches, kept in list order.
    pub dispatches: RefCell<Vec<Node>>,
    pub vehicle_view: RefCell<Option<Rc<VehicleViewHandle>>>,
    pub active_pylon: RefCell<Option<Rc<dyn PylonOccupantInterface>>>,
    /// The available pylons (entries may be null after Read).
    pub available_pylons: RefCell<Vec<Option<Rc<dyn PylonOccupantInterface>>>>,
    /// The sources (`RegisterDispatchSource` keeps null too).
    pub sources: RefCell<Vec<Option<Rc<dyn DispatchSource>>>>,
    /// The old-style target given to the automata.
    callback: RefCell<Option<Rc<dyn av_iface::MessageTarget2Interface>>>,
}

framework::concrete_slot!(DispatchManager);

impl DispatchManager {
    /// The message types the manager listens to, in subscription order.
    const SUBSCRIPTIONS: Subscriptions =
        msg::subscriptions![msg::ViewChanged, msg::OccupantRemoved, msg::DisasterEnded];

    /// The constructor is inlined where the city creates it: everything zero/empty and `tool_type`
    /// = 8 (the "no tool" of Init/EndDispatchTool).
    pub fn new() -> Rc<Self> {
        {
            let rc = Rc::new_cyclic(|me| DispatchManager {
                me: me.clone(),
                st: Cell::new(DispatchState::initial()),
                ref_count: framework::refcount::RefCount::new(0),
                ms2: RefCell::new(None),
                city: RefCell::new(None),
                dispatches: RefCell::new(Vec::new()),
                vehicle_view: RefCell::new(None),
                active_pylon: RefCell::new(None),
                available_pylons: RefCell::new(Vec::new()),
                sources: RefCell::new(Vec::new()),
                callback: RefCell::new(None),
            });
            DispatchManager::publish_concrete(&rc);
            rc
        }
    }

    fn me(&self) -> Rc<DispatchManager> {
        self.me.upgrade().expect("cSC4DispatchManager outside its Rc")
    }

    fn target(&self) -> TargetRef {
        self.me() as TargetRef
    }

    fn callback_target(&self) -> Rc<dyn av_iface::MessageTarget2Interface> {
        let mut c = self.callback.borrow_mut();
        c.get_or_insert_with(|| {
            Rc::new(AutomatonCallback { mgr: self.me.clone() }) as Rc<dyn av_iface::MessageTarget2Interface>
        })
        .clone()
    }

    fn city(&self) -> Rc<dyn CityInterface> {
        self.city.borrow().clone().expect("+0x30 cISC4City null (the original crashes)")
    }

    /// The city's terrain (`get_terrain`), then `get_altitude(x, z)` on it.
    fn altitude(&self, x: f32, z: f32) -> f32 {
        self.city().get_terrain().expect("cISC4City::GetTerrain null (the original crashes)").get_altitude(x, z)
    }

    fn view(&self) -> Option<Rc<VehicleViewHandle>> {
        self.vehicle_view.borrow().clone()
    }

    /// A `StandardMessage` of type `ty`: this manager is set on it, data1 is set to the type,
    /// data2 to the ID, then it is posted with the message server's post call (msg, false)
    /// (`UpdateDispatchState`, `EndDispatch`, `BeginDispatch`).
    fn post_dispatch_message(&self, ty: u32, dispatch_type: u32, id: u32) {
        let m = StandardMessage::new();
        {
            let mm: &dyn Msg2 = &*m;
            mm.set_type(ty);
            mm.set_unknown(Some(self.me() as Rc<dyn Object>));
            mm.set_data(1, u64::from(dispatch_type));
            mm.set_data(2, u64::from(id));
        }
        let msg: MessageRef = m;
        let ms2 = self.ms2.borrow().clone().expect("+0x28 cIGZMessageServer2 null (the original crashes)");
        ms2.message_post(&msg, false);
    }

    /// Frees the sources vector, the pylon vector's storage and the dispatch list without releasing the pylons. The struct's drop glue does the same; kept for explicit use.
    pub fn drop_d2(&self) {
        self.sources.borrow_mut().clear();
        self.available_pylons.borrow_mut().clear();
        self.dispatches.borrow_mut().clear();
    }

    /// Walks the available pylon list from the back: each non-null pylon gets Shutdown and Release, and is popped.
    pub fn clear_available_pylon_list(&self) {
        loop {
            let last = {
                let v = self.available_pylons.borrow();
                if v.is_empty() {
                    break;
                }
                v.last().cloned().flatten()
            };
            if let Some(p) = last {
                p.shutdown();
            }
            self.available_pylons.borrow_mut().pop();
        }
    }

    /// Initializes the manager. Returns true if already initialized. Otherwise it sets the tool to 8 and clears the active pylon and the available pylon list. It subscribes to messages 0xa6b79602, 0x99ef1143 and 0xaa1b2002, keeps a reference to the message service and the city, and creates the vehicle view (`AddRef`, Init), which it adds to the renderer as a view object at layer 5, priority 1000. If the view exists, every dispatch with an automaton and a type in mask 99 is tracked again on the view, using the tracker type from `TRACKER_OF_TYPE`, and the tracking handle is stored on the dispatch. Marks the manager initialized and returns true.
    pub fn init_impl(&self) -> bool {
        if self.s_initialized() {
            return true;
        }
        if self.ms2.borrow().is_none() {
            let ms2 = ms2().expect("SL::spMS2 null (the original crashes)");
            *self.ms2.borrow_mut() = Some(ms2.clone());
            let t = self.target();
            Self::SUBSCRIPTIONS.add(&*ms2, &t);
        }
        if self.vehicle_view.borrow().is_none() {
            let renderer = renderer();
            let view = DispatchVehicleView::new().into_rc();
            *view.target.borrow_mut() = Some(Rc::new(ViewTarget(Rc::downgrade(&view))) as TargetRef);
            let h = Rc::new(VehicleViewHandle { view: view.clone() });
            *self.vehicle_view.borrow_mut() = Some(h.clone());
            view.init();
            let r = renderer.expect("SL::spRenderer null (the original crashes)");
            r.add_view_object(Some(&(h as Rc<dyn ViewObject3DInterface>)), 5, 1000);
        }
        if self.city.borrow().is_none() {
            *self.city.borrow_mut() = ctx().try_city();
        }
        if self.s_loaded() {
            self.set_s_tool_type(NO_TOOL);
            self.set_active_pylon_impl(None);
            self.clear_available_pylon_list();
            if let Some(view) = self.view() {
                let nodes: Vec<Node> = self.dispatches.borrow().clone();
                for n in nodes {
                    let (a, ty, f8) = {
                        let i = n.borrow();
                        (i.automaton.clone(), i.dispatch_type.0, i.reserved_8)
                    };
                    let Some(a) = a else { continue };
                    if ty <= 6 && (99u32 >> ty) & 1 != 0 {
                        let tracker = TRACKER_OF_TYPE[ty as usize];
                        let occ = a.as_occupant();
                        let h = view_track_occupant(&view.view, occ.as_ref(), tracker, f8);
                        n.borrow_mut().tracker_handle = h;
                    }
                }
            }
        }
        self.set_s_initialized(true);
        true
    }

    /// Shuts the manager down. If not initialized, returns true. Otherwise it removes the three message subscriptions and releases the message service. It shuts down and releases the active pylon without changing its UI state, and clears the available pylon list. It removes the vehicle view from the renderer, then shuts it down and releases it. The city reference is released, the manager is marked uninitialized, and true is returned.
    pub fn shutdown_impl(&self) -> bool {
        if !self.s_initialized() {
            return true;
        }
        let ms2 = self.ms2.borrow_mut().take();
        if let Some(ms2) = ms2 {
            let t = self.target();
            Self::SUBSCRIPTIONS.remove(&*ms2, &t);
        }
        let ap = self.active_pylon.borrow_mut().take();
        if let Some(p) = ap {
            p.shutdown();
        }
        self.clear_available_pylon_list();
        let v = self.vehicle_view.borrow_mut().take();
        if let Some(h) = v {
            let r = renderer().expect("SL::spRenderer null (the original crashes)");
            r.remove_view_object(Some(&(h.clone() as Rc<dyn ViewObject3DInterface>)));
            h.view.shutdown();
        }
        self.city.borrow_mut().take();
        self.set_s_initialized(false);
        true
    }

    /// Writes the manager state: a version tag 2 as u16, the dispatch count and each dispatch, the next dispatch ID counter, the active pylon (serialized), the available pylon count and each pylon, then the current tool type as u32. Returns false if the stream reports an error.
    pub fn write_impl(&self, s: &dyn OStream) -> bool {
        s.set_uint16(2);
        let nodes: Vec<Node> = self.dispatches.borrow().clone();
        s.set_uint32(nodes.len().trunc::<u32>());
        for n in &nodes {
            write_dispatch_info(s, &n.borrow());
        }
        s.set_uint32(self.s_last_id());
        let ap = self.active_pylon.borrow().clone();
        ::av_lib::load_save::write_serializable_rc(s, ap.as_ref());
        let pylons = self.available_pylons.borrow().clone();
        s.set_uint32(pylons.len().trunc::<u32>());
        for p in &pylons {
            ::av_lib::load_save::write_serializable_rc(s, p.as_ref());
        }
        s.set_uint32(self.s_tool_type());
        !s.get_error()
    }

    /// Reads the state written by `write_impl`. Sets a state flag to 1 first. The u16 tag must be 2, otherwise returns false. The dispatch count is preset to the list's current size, which a failed read keeps, and that many dispatches are appended. Reads the ID counter, then the active pylon without adding a reference, so any previous one is not released. Reads a pylon count and appends that many pylons (nulls too). Reads the tool type. Returns false if the stream reports an error.
    pub fn read_checked(&self, s: &dyn IStream) -> Result<(), LoadError> {
        // Quirk kept: the flag is set first, even when the read fails; partial dispatches stay appended.
        self.set_s_loaded(true);
        let mut ver: u16 = 0;
        s.get_uint16(&mut ver);
        if ver != 2 {
            return Err(LoadError::UnsupportedVersion { expected: 2, got: u32::from(ver) });
        }
        let mut n = self.dispatches.borrow().len().trunc::<u32>();
        s.get_uint32(&mut n);
        if n > ::av_lib::load_save_help::MAX_VECTOR_COUNT {
            return Err(LoadError::CountExceedsLimit { count: n, max: ::av_lib::load_save_help::MAX_VECTOR_COUNT });
        }
        if s.get_error() {
            return Err(LoadError::StreamError);
        }
        if n != 0 {
            let mut i = 0u32;
            loop {
                let mut info = DispatchInfo::default();
                read_dispatch_info(s, &mut info);
                if s.get_error() {
                    return Err(LoadError::StreamError);
                }
                self.dispatches.borrow_mut().push(Rc::new(RefCell::new(info)));
                i += 1;
                if i >= n {
                    break;
                }
            }
        }
        let mut id = self.s_last_id();
        s.get_uint32(&mut id);
        self.set_s_last_id(id);
        let ap: Option<Rc<dyn PylonOccupantInterface>> =
            ::av_lib::load_save::read_serializable(s, false).ok().flatten();
        *self.active_pylon.borrow_mut() = ap;
        s.get_uint32(&mut n);
        if n > ::av_lib::load_save_help::MAX_VECTOR_COUNT {
            return Err(LoadError::CountExceedsLimit { count: n, max: ::av_lib::load_save_help::MAX_VECTOR_COUNT });
        }
        if s.get_error() {
            return Err(LoadError::StreamError);
        }
        if n != 0 {
            let mut i = 0u32;
            loop {
                if s.get_error() {
                    return Err(LoadError::StreamError);
                }
                let p: Option<Rc<dyn PylonOccupantInterface>> =
                    ::av_lib::load_save::read_serializable(s, false).ok().flatten();
                self.available_pylons.borrow_mut().push(p);
                i += 1;
                if i >= n {
                    break;
                }
            }
        }
        let mut t = self.s_tool_type();
        s.get_uint32(&mut t);
        self.set_s_tool_type(t);
        if s.get_error() { Err(LoadError::StreamError) } else { Ok(()) }
    }

    /// Boolean form of [`Self::read_checked`] for the serialization interface.
    pub fn read_impl(&self, s: &dyn IStream) -> bool {
        self.read_checked(s).is_ok()
    }

    /// Handles a message. Returns true except for automaton events, which return the result of handling them. 0xa6b79602 forwards to the view's `HandleViewChanged`. 0x99ef1143 (occupant in void1): every dispatch of that occupant loses its automaton (untracked from the view, removed, released), its pylon (cleared as active if it was, shut down, released) and its info, and is erased. Then every available pylon from that source is shut down, released, cleared as active if it was active, and erased. 0xaa1b2002 returns every automaton to its source occupant.
    pub fn do_message_impl(&self, msg: &MessageRef) -> bool {
        msg::match_msg!(msg {
            msg::ViewChanged(_) => {
                if let Some(v) = self.view() {
                    v.view.handle_view_changed();
                }
                true
            }
            msg::AutomatonCallback(_) => self.handle_automata_event_message(msg),
            msg::OccupantRemoved(m) => {
                let occ = m.occupant_ptr;
                let mut i = 0;
                loop {
                    let n = {
                        let l = self.dispatches.borrow();
                        if i >= l.len() {
                            break;
                        }
                        l[i].clone()
                    };
                    let matches = n.borrow().occupant.as_ref().map_or(0, |o| ptr_of(o) as u64) == occ;
                    if !matches {
                        i += 1;
                        continue;
                    }
                    let a = n.borrow().automaton.clone();
                    if let Some(a) = a {
                        if let Some(v) = self.view() {
                            let fc = n.borrow().tracker_handle;
                            v.view.untrack_occupant(fc, false);
                        }
                        a.remove(false);
                        n.borrow_mut().automaton = None;
                    }
                    let p = n.borrow().pylon.clone();
                    if let Some(p) = p {
                        let active = self.active_pylon.borrow().clone();
                        if same(active.as_ref(), Some(&p)) {
                            self.set_active_pylon_impl(None);
                        }
                        p.shutdown();
                        n.borrow_mut().pylon = None;
                    }
                    n.borrow_mut().occupant = None;
                    let mut l = self.dispatches.borrow_mut();
                    if let Some(k) = l.iter().position(|x| Rc::ptr_eq(x, &n)) {
                        l.remove(k);
                        i = k;
                    }
                }
                let mut i = 0;
                loop {
                    let p = {
                        let v = self.available_pylons.borrow();
                        if i >= v.len() {
                            break;
                        }
                        v[i].clone()
                    };
                    if let Some(p) = p {
                        let src = p.get_source_occupant();
                        if src.as_ref().map_or(0, |o| ptr_of(o) as u64) == occ {
                            p.shutdown();
                            let active = self.active_pylon.borrow().clone();
                            if same(active.as_ref(), Some(&p)) {
                                self.set_active_pylon_impl(None);
                            }
                            let mut v = self.available_pylons.borrow_mut();
                            if i < v.len() {
                                v.remove(i);
                            }
                            continue;
                        }
                    }
                    i += 1;
                }
                true
            }
            msg::DisasterEnded(_) => {
                let nodes: Vec<Node> = self.dispatches.borrow().clone();
                for n in nodes {
                    let a = n.borrow().automaton.clone();
                    if let Some(a) = a {
                        a.return_to_source_occupant();
                    }
                }
                true
            }
            _ => true,
        })
    }

    /// Handles an automaton event. Returns false if the automaton is null, or if the event type (data2) is neither 3 nor 7. Finds the dispatch of that automaton; with none, returns true. Event 7 updates the dispatch state from data3, and only state 0 continues. Event 3 or state 0 revokes the dispatch by ID. Returns true.
    pub fn handle_automata_event_message(&self, msg: &MessageRef) -> bool {
        let a = msg.get_data(1);
        if a == 0 {
            return false;
        }
        let ev = msg.get_data(2).trunc::<u32>();
        if (ev | 4) != 7 {
            return false;
        }
        let node = {
            let l = self.dispatches.borrow();
            l.iter().find(|n| n.borrow().automaton.as_ref().map_or(0, |x| ptr_of(x) as u64) == a).cloned()
        };
        let Some(node) = node else { return true };
        if ev == 7 {
            let st = msg.get_data(3).trunc::<u32>();
            self.update_dispatch_state(&node, DispatchManagerDispatchState(st));
            if st != 0 {
                return true;
            }
        }
        let id = node.borrow().id;
        self.revoke_dispatch_by_id_impl(id);
        true
    }

    /// When `state == 5` differs from the dispatch's stored state, the stored state takes it and a message 0xe94671ec (for true) or 0xe94671ed (for false) is posted. The pylon gets `SetDispatchState(state)`. Returns true.
    pub fn update_dispatch_state(&self, info: &RefCell<DispatchInfo>, state: DispatchManagerDispatchState) -> bool {
        let b = state.0 == 5;
        if info.borrow().state_is_5 != b {
            info.borrow_mut().state_is_5 = b;
            let (ty, id) = {
                let i = info.borrow();
                (i.dispatch_type.0, i.id)
            };
            self.post_dispatch_message(if b { MSG_DISPATCH_STATE_5 } else { MSG_DISPATCH_STATE_5 | 1 }, ty, id);
        }
        let p = info.borrow().pylon.clone();
        if let Some(p) = p {
            p.set_dispatch_state(state);
        }
        true
    }

    /// Adds the source to the sources list, including a null source.
    pub fn register_dispatch_source_impl(&self, s: Option<&Rc<dyn DispatchSource>>) {
        self.sources.borrow_mut().push(s.cloned());
    }

    /// Removes the first entry equal to the source from the sources list.
    pub fn unregister_dispatch_source_impl(&self, s: Option<&Rc<dyn DispatchSource>>) {
        let k = self.sources.borrow().iter().position(|x| same(x.as_ref(), s));
        if let Some(k) = k {
            let old = self.sources.borrow_mut().remove(k);
            drop(old);
        }
    }

    /// Returns the first source whose `CanHandleDispatchType` is true, without adding a reference. Returns None if there is none.
    pub fn get_dispatch_source_impl(&self, ty: u32) -> Option<Rc<dyn DispatchSource>> {
        let v = self.sources.borrow().clone();
        for s in v {
            let s = s.expect("+0x88 null source (the original crashes)");
            if s.can_handle_dispatch_type(ty) {
                return Some(s);
            }
        }
        None
    }

    /// Returns a pylon to its station. Does nothing if either argument is None. With no source occupant, the pylon is shut down; the Rc handling means no Release is needed here. Otherwise, using the station's dispatch mask, first call number and count: the station's cells corner to corner (+1) become positions at terrain altitude, and the segment is cut into count+1 steps. The pylon moves to step `(u8)(call number - first) + 1`, its dispatch state is set to 0 and its UI state to 1. The pylon is appended to the available list (with a reference added) if it is not already there.
    pub fn return_pylon_to_station(
        &self,
        src: Option<&Rc<dyn DispatchSource>>,
        p: Option<&Rc<dyn PylonOccupantInterface>>,
    ) {
        let (Some(src), Some(p)) = (src, p) else { return };
        let Some(occ) = p.get_source_occupant() else {
            p.shutdown();
            return;
        };
        let mut mask = 0u32;
        let mut first = 0u32;
        let mut count = 0u32;
        if src.get_dispatches_at_station(Some(&occ), Some(&mut mask), Some(&mut first), Some(&mut count)) {
            let mut cells = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
            occ.get_bounding_city_cells(&mut cells);
            let city = self.city();
            let (mut x0, mut z0, mut x1, mut z1) = (0f32, 0f32, 0f32, 0f32);
            city.cell_corner_to_position(cells.x1, cells.y1, &mut x0, &mut z0);
            city.cell_corner_to_position(cells.x2.wrapping_add(1), cells.y2.wrapping_add(1), &mut x1, &mut z1);
            let y0 = self.altitude(x0, z0);
            let y1 = self.altitude(x1, z1);
            let step = segment_step(x0, y0, z0, x1, y1, z1, count);
            let call = p.get_call_number();
            let f = (i32::from(call.wrapping_sub(first).trunc::<u8>()) + 1).to_f32_lossy();
            let target = [step[0] * f + x0, step[1] * f + y0, step[2] * f + z0];
            p.as_occupant().expect("cISC4PylonOccupant::AsOccupant null (the original crashes)").set_position(&target);
            p.set_dispatch_state(DispatchManagerDispatchState(0));
            p.set_ui_state(PylonOccupantUIState(1));
        }
        let present = self.available_pylons.borrow().iter().any(|x| same(x.as_ref(), Some(p)));
        if present {
            return;
        }
        self.available_pylons.borrow_mut().push(Some(p.clone()));
    }

    /// Revokes the dispatch of that pylon and returns its result (false if there is none). Then returns the pylon to the station of the source for its dispatch type.
    pub fn revoke_dispatch_by_pylon_impl(&self, p: Option<&Rc<dyn PylonOccupantInterface>>) -> bool {
        let id = {
            let l = self.dispatches.borrow();
            l.iter().find(|n| same(n.borrow().pylon.as_ref(), p)).map(|n| n.borrow().id)
        };
        let r = match id {
            Some(id) => self.revoke_dispatch_by_id_impl(id),
            None => false,
        };
        let pp = p.expect("RevokeDispatchByPylon(null): the original crashes");
        let src = self.get_dispatch_source_impl(pp.get_dispatch_type().0);
        self.return_pylon_to_station(src.as_ref(), p);
        r
    }

    /// Ends a dispatch. Returns false if there is no source. Otherwise it sets the dispatch's state flag to false, then revokes the dispatch from its station. The pylon is cleared as active if it was. If the tool's type matches the dispatch type, the pylon is returned to its station; otherwise it is shut down and released. The automaton is untracked from the view and released, and the source occupant is dropped. Message 0x894671f6 is posted. Returns true.
    pub fn end_dispatch(&self, info: &RefCell<DispatchInfo>) -> bool {
        info.borrow_mut().state_is_5 = false;
        let (ty, occ, f8) = {
            let i = info.borrow();
            (i.dispatch_type.0, i.occupant.clone(), i.reserved_8)
        };
        let Some(src) = self.get_dispatch_source_impl(ty) else { return false };
        src.revoke_dispatch_from_station(occ.as_ref(), f8);
        let p = info.borrow().pylon.clone();
        if let Some(p) = p {
            let active = self.active_pylon.borrow().clone();
            if same(active.as_ref(), Some(&p)) {
                self.set_active_pylon_impl(None);
            }
            if info.borrow().dispatch_type.0 == self.s_tool_type() {
                self.return_pylon_to_station(Some(&src), Some(&p));
            } else {
                p.shutdown();
            }
            info.borrow_mut().pylon = None;
        }
        if info.borrow().automaton.is_some() {
            if let Some(v) = self.view() {
                let fc = info.borrow().tracker_handle;
                v.view.untrack_occupant(fc, false);
            }
            info.borrow_mut().automaton = None;
        }
        info.borrow_mut().occupant = None;
        let (ty, id) = {
            let i = info.borrow();
            (i.dispatch_type.0, i.id)
        };
        self.post_dispatch_message(MSG_DISPATCH_ENDED, ty, id);
        true
    }

    /// Revokes the dispatch with that ID. Returns false if none exists. Otherwise ends it with `EndDispatch`, erases it, and returns that result.
    pub fn revoke_dispatch_by_id_impl(&self, id: u32) -> bool {
        let node = {
            let l = self.dispatches.borrow();
            l.iter().find(|n| n.borrow().id == id).cloned()
        };
        let Some(node) = node else { return false };
        let r = self.end_dispatch(&node);
        let mut l = self.dispatches.borrow_mut();
        if let Some(k) = l.iter().position(|x| Rc::ptr_eq(x, &node)) {
            l.remove(k);
        }
        r
    }

    /// Revokes dispatches while any remain, always the first one by ID. The type argument is ignored. Returns true.
    pub fn revoke_all_dispatches_impl(&self) -> bool {
        loop {
            let id = {
                let l = self.dispatches.borrow();
                match l.first() {
                    Some(n) => n.borrow().id,
                    None => break,
                }
            };
            self.revoke_dispatch_by_id_impl(id);
        }
        true
    }

    /// Returns a clone of the first dispatch with that ID, or None if there is none.
    pub fn dispatch_info_impl(&self, id: u32) -> Option<DispatchInfo> {
        let l = self.dispatches.borrow();
        l.iter().find(|n| n.borrow().id == id).map(|n| n.borrow().clone())
    }

    /// Returns how many dispatches have that type.
    pub fn get_dispatch_count_impl(&self, ty: u32) -> i32 {
        let l = self.dispatches.borrow();
        let mut c = 0i32;
        for n in l.iter() {
            c = c.wrapping_add(i32::from(n.borrow().dispatch_type.0 == ty));
        }
        c
    }

    /// Writes the IDs of dispatches of that type, in list order, into the output. Stops once the count equals `*max`, checked after each write, so `*max == 0` never stops. `*max` is not updated.
    pub fn get_dispatch_id_array_impl(&self, ty: u32, out: &mut [u32], max: &mut u32) {
        let l = self.dispatches.borrow();
        let mut k = 0u32;
        for n in l.iter() {
            let i = n.borrow();
            if i.dispatch_type.0 == ty {
                out[k as usize] = i.id;
                k = k.wrapping_add(1);
                if k == *max {
                    return;
                }
            }
        }
    }

    /// Sets the active pylon. Setting the same pylon does nothing. The old one gets SetUIState(1) and is released. The new one gets a reference and SetUIState(2).
    pub fn set_active_pylon_impl(&self, p: Option<&Rc<dyn PylonOccupantInterface>>) {
        let old = self.active_pylon.borrow().clone();
        if same(old.as_ref(), p) {
            return;
        }
        if let Some(o) = old {
            o.set_ui_state(PylonOccupantUIState(1));
        }
        *self.active_pylon.borrow_mut() = p.cloned();
        let Some(p) = p else { return };
        p.set_ui_state(PylonOccupantUIState(2));
    }

    /// Returns the number of available pylons for that type. Returns 0 if there is no source for the type. If the station list cannot be read, returns 0 and the station list is cleared. Over every station with dispatches and a count, it counts the set bits of the mask among the first `count` positions, using a u8 counter and a 32-bit shift. The station list is then released back to the occupant manager via `ReleaseOccupantList`.
    pub fn get_available_pylon_count_impl(&self, ty: u32) -> i32 {
        let Some(src) = self.get_dispatch_source_impl(ty) else { return 0 };
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if !src.get_stations(&mut list) {
            return 0;
        }
        let mut n = 0i32;
        for st in &list {
            let mut mask = 0u32;
            let mut first = 0u32;
            let mut count = 0u32;
            let ok = src.get_dispatches_at_station(Some(st), Some(&mut mask), Some(&mut first), Some(&mut count));
            if ok && count != 0 {
                let mut next: u8 = 1;
                let mut bit: u8 = 0;
                loop {
                    n = n.wrapping_add((mask.wrapping_shr(u32::from(bit)) & 1).cast_signed());
                    if count <= u32::from(next) {
                        break;
                    }
                    bit = next;
                    next = next.wrapping_add(1);
                }
            }
        }
        let om = self.city().get_occupant_manager().expect("cISC4City::GetOccupantManager null (the original crashes)");
        om.release_occupant_list(&mut list);
        n
    }

    /// Returns the automaton of the first dispatch with that pylon. A None pylon matches a dispatch that has no pylon. Returns None if there is none.
    pub fn get_automaton_from_pylon_impl(
        &self,
        p: Option<&Rc<dyn PylonOccupantInterface>>,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        let l = self.dispatches.borrow();
        l.iter().find(|n| same(n.borrow().pylon.as_ref(), p)).and_then(|n| n.borrow().automaton.clone())
    }

    /// Begins the dispatch tool for a type. Returns true if the tool is already of that type. Returns false if there is no source. Otherwise it sets the tool type and clears the available pylon list. If the station list cannot be read, returns true. For each station with dispatches (mask, first call number, count): with count >= 2, the pylons are spread along the corner-to-corner segment as in `return_pylon_to_station`, otherwise they all sit at the station's position. Each set bit i below count gets a new initialized pylon, with a reference, at step i+1. It gets call number first+i, dispatch state 0, the tool's dispatch type, UI state 1, the station as source occupant and its position. It is pushed onto the available list. The station list is then released via `ReleaseOccupantList`. Returns true.
    pub fn begin_dispatch_tool_impl(&self, ty: u32) -> bool {
        if self.s_tool_type() == ty {
            return true;
        }
        let Some(src) = self.get_dispatch_source_impl(ty) else { return false };
        self.set_s_tool_type(ty);
        self.clear_available_pylon_list();
        let mut list: Vec<Rc<dyn OccupantInterface>> = Vec::new();
        if !src.get_stations(&mut list) {
            return true;
        }
        for st in &list {
            let mut mask = 0u32;
            let mut first = 0u32;
            let mut count = 0u32;
            if !src.get_dispatches_at_station(Some(st), Some(&mut mask), Some(&mut first), Some(&mut count)) {
                continue;
            }
            let (base, step) = if count >= 2 {
                let mut cells = GridRect { x1: 0, y1: 0, x2: 0, y2: 0 };
                st.get_bounding_city_cells(&mut cells);
                let city = self.city();
                let (mut x0, mut z0, mut x1, mut z1) = (0f32, 0f32, 0f32, 0f32);
                city.cell_corner_to_position(cells.x1, cells.y1, &mut x0, &mut z0);
                city.cell_corner_to_position(cells.x2.wrapping_add(1), cells.y2.wrapping_add(1), &mut x1, &mut z1);
                let y0 = self.altitude(x0, z0);
                let y1 = self.altitude(x1, z1);
                ([x0, y0, z0], segment_step(x0, y0, z0, x1, y1, z1, count))
            } else {
                let mut pos = [0f32; 3];
                st.get_position(&mut pos);
                (pos, [0f32; 3])
            };
            if count == 0 {
                continue;
            }
            let mut i: u8 = 0;
            let mut next: u8 = 1;
            loop {
                if (mask >> (u32::from(i) & 31)) & 1 != 0 {
                    let p = new_pylon();
                    p.init();
                    let f = (i32::from(i) + 1).to_f32_lossy();
                    let pos = [step[0] * f + base[0], step[1] * f + base[1], f * step[2] + base[2]];
                    p.set_call_number(u32::from(i).wrapping_add(first).trunc::<u16>());
                    p.set_dispatch_state(DispatchManagerDispatchState(0));
                    p.set_dispatch_type(DispatchManagerDispatchType(self.s_tool_type()));
                    p.set_ui_state(PylonOccupantUIState(1));
                    p.set_source_occupant(Some(st));
                    p.as_occupant()
                        .expect("cISC4PylonOccupant::AsOccupant null (the original crashes)")
                        .set_position(&pos);
                    self.available_pylons.borrow_mut().push(Some(p));
                }
                i = next;
                next = next.wrapping_add(1);
                if count <= u32::from(i) {
                    break;
                }
            }
        }
        let om = self.city().get_occupant_manager().expect("cISC4City::GetOccupantManager null (the original crashes)");
        om.release_occupant_list(&mut list);
        true
    }

    /// Ends the dispatch tool. Returns false if the type is not the tool's current type. Otherwise clears the available pylon list, sets the tool type to 8, and returns true.
    pub fn end_dispatch_tool_impl(&self, ty: u32) -> bool {
        if self.s_tool_type() != ty {
            return false;
        }
        self.clear_available_pylon_list();
        self.set_s_tool_type(NO_TOOL);
        true
    }

    /// Asks the source whether it can dispatch at (x, z) and returns its answer. Returns false if there is no source for the type. The source's "at maximum" flag is not used here; `dispatch_impl` reads it.
    pub fn can_dispatch_impl(&self, ty: u32, x: f32, z: f32) -> bool {
        let mut flag = false;
        let Some(src) = self.get_dispatch_source_impl(ty) else { return false };
        src.can_dispatch(x, z, &mut flag)
    }

    /// Initializes a dispatch. Returns false if there is no source. With no active pylon: finds the nearest station to (x, z) and stores it as the dispatch's source occupant; if none is found, returns false. For the tool's type, the available pylon whose call number matches the dispatch's call number is taken out of the available list and stored in the dispatch's pylon slot. Otherwise, or if no match is found, a new pylon is created with a reference, initialized and given the source occupant, but it is not kept, so it is dropped, the pylon slot stays empty, and the function returns true. With an active pylon: its source occupant becomes the dispatch source, the pylon goes into the dispatch's pylon slot, and its call number becomes the dispatch's call number. The station is dispatched from that source and call number, and the pylon is removed from the available list if present. Then, if the dispatch has a pylon, it is positioned at (x, y, z) and given the dispatch type. Returns true.
    pub fn init_dispatch(&self, info: &RefCell<DispatchInfo>) -> bool {
        let ty = info.borrow().dispatch_type.0;
        let Some(src) = self.get_dispatch_source_impl(ty) else { return false };
        let active = self.active_pylon.borrow().clone();
        let p: Rc<dyn PylonOccupantInterface> = match active {
            None => {
                let (x, z) = {
                    let i = info.borrow();
                    (i.target_x, i.target_z)
                };
                let mut f8 = info.borrow().reserved_8;
                let occ = src.dispatch_from_nearest_station(x, z, &mut f8);
                info.borrow_mut().reserved_8 = f8;
                let Some(occ) = occ else { return false };
                info.borrow_mut().occupant = Some(occ);
                let mut found: Option<Rc<dyn PylonOccupantInterface>> = None;
                if ty == self.s_tool_type() {
                    let mut k = 0;
                    loop {
                        let p = {
                            let v = self.available_pylons.borrow();
                            if k >= v.len() {
                                break;
                            }
                            v[k].clone().expect("+0x68 null pylon (the original crashes)")
                        };
                        let call = u32::from(p.get_call_number().trunc::<u16>());
                        if info.borrow().reserved_8 == call {
                            self.available_pylons.borrow_mut().remove(k);
                            found = Some(p);
                            break;
                        }
                        k += 1;
                    }
                }
                if let Some(p) = found {
                    info.borrow_mut().pylon = Some(p.clone());
                    p
                } else {
                    let p = new_pylon();
                    p.init();
                    let occ = info.borrow().occupant.clone();
                    p.set_source_occupant(occ.as_ref());
                    info.borrow_mut().pylon = None;
                    return true;
                }
            }
            Some(p) => {
                let st = p.get_source_occupant();
                info.borrow_mut().occupant = st.clone();
                info.borrow_mut().pylon = Some(p.clone());
                let call = u32::from(p.get_call_number().trunc::<u16>());
                info.borrow_mut().reserved_8 = call;
                let mut f8 = call;
                src.dispatch_from_station(st.as_ref(), &mut f8);
                info.borrow_mut().reserved_8 = f8;
                let k = self.available_pylons.borrow().iter().position(|x| same(x.as_ref(), Some(&p)));
                if let Some(k) = k {
                    self.available_pylons.borrow_mut().remove(k);
                }
                p
            }
        };
        let pos = {
            let i = info.borrow();
            [i.target_x, i.target_height, i.target_z]
        };
        p.as_occupant().expect("cISC4PylonOccupant::AsOccupant null (the original crashes)").set_position(&pos);
        p.set_dispatch_type(DispatchManagerDispatchType(ty));
        true
    }

    /// Begins a dispatch. Returns false if there is no source. The target is (x, terrain altitude, z). The source supplies the automata properties (group, key, flags, target); if the group has no automata manager, returns false. With no automaton yet, one is created in the group with a null source, the target and the flags; if creation fails, returns false. The automaton is referenced and given the manager's message target as a callback. The dispatch gets the automaton as its info ID, the automaton's call number, and dispatch state 3. If the view exists, the occupant is tracked (tracker 0 for groups 0x4202 and 0x4303, otherwise 1) and the tracking handle is stored on the dispatch. The pylon takes the automaton's call number. With an existing automaton, its state is set to 3, it is dispatched again with the target, flags and state 2, and the callback is added. In both cases the pylon gets the automaton's dispatch state and message 0xe94671eb is posted. Returns true.
    pub fn begin_dispatch(&self, info: &RefCell<DispatchInfo>) -> bool {
        let (ty, id, f8, x, y, z, occ) = {
            let i = info.borrow();
            (i.dispatch_type.0, i.id, i.reserved_8, i.target_x, i.target_height, i.target_z, i.occupant.clone())
        };
        let Some(src) = self.get_dispatch_source_impl(ty) else { return false };
        let mut target = Vector3 { x, y, z };
        target.y = self.altitude(x, z);
        let mut group = 0u32;
        let mut key = PersistResourceKey { type_id: 0, group_id: 0, instance_id: 0 };
        let mut flags = 0u32;
        src.get_dispatch_automata_properties(occ.as_ref(), &mut group, &mut key, &mut flags, &target);
        let Some(mgr) = ::av_automata::automata::get_automata_manager_for_group(group) else { return false };
        let to = ::av_automata::automata::DispatchLocation {
            kind: 1,
            occupant: None,
            words: [target.x.to_bits(), target.y.to_bits(), target.z.to_bits(), 0],
        };
        let a = info.borrow().automaton.clone();
        match a {
            None => {
                let from = ::av_automata::automata::DispatchLocation { kind: 0, occupant: occ.clone(), words: [0; 4] };
                let Some(a) = mgr.dispatch_new(group, &from, &to, flags, 0, &key, 255) else { return false };
                a.add_callback(Some(&self.callback_target()));
                info.borrow_mut().automaton = Some(a.clone());
                a.set_dispatch_info_id(id);
                a.set_call_number(f8.trunc::<u16>());
                a.set_dispatch_state(DispatchManagerDispatchState(3));
                if let Some(v) = self.view() {
                    let o = a.as_occupant().expect("cISC4Automaton::AsOccupant null (the original crashes)");
                    let mut tracker = 0u32;
                    if !o.is_occupant_group(0x4202) && !o.is_occupant_group(0x4303) {
                        tracker = 1;
                        o.is_occupant_group(0x4301);
                    }
                    let occ2 = a.as_occupant();
                    let call = u32::from(a.get_call_number());
                    let h = view_track_occupant(&v.view, occ2.as_ref(), tracker, call);
                    info.borrow_mut().tracker_handle = h;
                }
                let p = info.borrow().pylon.clone();
                if let Some(p) = p {
                    p.set_call_number(a.get_call_number());
                }
            }
            Some(a) => {
                a.set_dispatch_state(DispatchManagerDispatchState(3));
                let from = ::av_automata::automata::DispatchLocation { kind: 0, occupant: None, words: [0; 4] };
                mgr.dispatch_existing(Some(&a), &from, &to, flags, 2);
                a.add_callback(Some(&self.callback_target()));
            }
        }
        let (a, p) = {
            let i = info.borrow();
            (i.automaton.clone(), i.pylon.clone())
        };
        if let (Some(a), Some(p)) = (a, p) {
            p.set_dispatch_state(a.get_dispatch_state());
        }
        self.post_dispatch_message(MSG_DISPATCH_BEGUN, ty, id);
        true
    }

    /// Dispatches a type at (x, z). Returns 0 if there is no source, if its `CanDispatch` is false, or if no pylon is active and one is needed. If there is an active pylon, its dispatch takes the new target (x, altitude, z). Otherwise a new `DispatchInfo` with the type, the next ID (incremented), x, altitude and z is initialized and appended; if initialization fails, returns 0. If `begin_dispatch` fails, the dispatch is revoked by ID and 0 is returned. Otherwise returns the dispatch's ID.
    pub fn dispatch_impl(&self, ty: u32, x: f32, z: f32) -> i32 {
        let mut needs = false;
        let Some(src) = self.get_dispatch_source_impl(ty) else { return 0 };
        if !src.can_dispatch(x, z, &mut needs) {
            return 0;
        }
        let active = self.active_pylon.borrow().clone();
        if active.is_none() && needs {
            return 0;
        }
        let existing = active.as_ref().and_then(|a| {
            let l = self.dispatches.borrow();
            l.iter().find(|n| same(n.borrow().pylon.as_ref(), Some(a))).cloned()
        });
        let node = if let Some(n) = existing {
            {
                let mut i = n.borrow_mut();
                i.target_x = x;
                i.target_z = z;
            }
            let alt = self.altitude(x, z);
            n.borrow_mut().target_height = alt;
            n
        } else {
            let id = self.s_last_id().wrapping_add(1);
            self.set_s_last_id(id);
            let alt = self.altitude(x, z);
            let info = RefCell::new(DispatchInfo {
                dispatch_type: DispatchManagerDispatchType(ty),
                id,
                reserved_8: 0,
                tracker_handle: 0,
                state_is_5: false,
                target_x: x,
                target_height: alt,
                target_z: z,
                occupant: None,
                automaton: None,
                pylon: None,
            });
            if !self.init_dispatch(&info) {
                return 0;
            }
            let n = Rc::new(info);
            self.dispatches.borrow_mut().push(n.clone());
            n
        };
        if !self.begin_dispatch(&node) {
            let id = node.borrow().id;
            self.revoke_dispatch_by_id_impl(id);
            return 0;
        }
        let id = node.borrow().id;
        id.cast_signed()
    }
}

/// The corner-to-corner step used by `return_pylon_to_station` and `begin_dispatch_tool`. Computes d = p1 - p0 and len = sqrt(dz² + (dx² + dy²)). The step is len / (count + 1), with count converted to f32. d is normalized by 1 / len when len > 0. Returns d * step, computed in f32 in this order.
pub fn segment_step(x0: f32, y0: f32, z0: f32, x1: f32, y1: f32, z1: f32, count: u32) -> [f32; 3] {
    let mut dx = x1 - x0;
    let mut dy = y1 - y0;
    let mut dz = z1 - z0;
    let len = (dz * dz + (dx * dx + dy * dy)).sqrt();
    let step = len / (u64::from(count.wrapping_add(1)).to_f32_lossy());
    if len > 0.0 {
        let inv = 1.0f32 / len;
        dx *= inv;
        dy *= inv;
        dz *= inv;
    }
    [dx * step, dy * step, dz * step]
}

/// Reads a `DispatchInfo` from the stream: a signed 32-bit type, two unsigned 32-bit fields, a bool stored as a byte (non-zero means true), three 32-bit floats, then the occupant, automaton and pylon as serializable objects read without taking an extra reference.
pub fn read_dispatch_info(s: &dyn IStream, info: &mut DispatchInfo) {
    let mut t = info.dispatch_type.0.cast_signed();
    s.get_sint32(&mut t);
    info.dispatch_type = DispatchManagerDispatchType(t.cast_unsigned());
    s.get_uint32(&mut info.id);
    s.get_uint32(&mut info.reserved_8);
    let mut b = 0u8;
    s.get_uint8(&mut b);
    info.state_is_5 = b != 0;
    s.get_float32(&mut info.target_x);
    s.get_float32(&mut info.target_height);
    s.get_float32(&mut info.target_z);
    info.occupant = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
    info.automaton = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
    info.pylon = ::av_lib::load_save::read_serializable(s, false).ok().flatten();
}

/// Writes a `DispatchInfo` to the stream in the same field order: a signed 32-bit type, two unsigned 32-bit fields, a bool as a byte, three 32-bit floats, then the occupant, automaton and pylon as serializable objects.
pub fn write_dispatch_info(s: &dyn OStream, info: &DispatchInfo) {
    s.set_sint32(info.dispatch_type.0.cast_signed());
    s.set_uint32(info.id);
    s.set_uint32(info.reserved_8);
    s.set_uint8(u8::from(info.state_is_5));
    s.set_float32(info.target_x);
    s.set_float32(info.target_height);
    s.set_float32(info.target_z);
    ::av_lib::load_save::write_serializable_rc(s, info.occupant.as_ref());
    ::av_lib::load_save::write_serializable_rc(s, info.automaton.as_ref());
    ::av_lib::load_save::write_serializable_rc(s, info.pylon.as_ref());
}

impl Object for DispatchManager {
    // Answers interface queries for the serializable, message-target and base interfaces, returning this object for the base interface. Typed queries do not add a reference, because the Rc already owns one.
    // Increments the reference count.
    // Releases a reference: while the count is 2 or more it is decremented. When only one reference remains, the object is shut down and freed, which is the drop of the last Rc, and 0 is returned.
    framework::interfaces! { DispatchManager [ref_count => |o| { o.shutdown_impl(); }] {
        dyn Serializable,
        dyn Target2,
        dyn Object,
        dyn DispatchManagerInterface,
        struct DispatchManager,
    } }
}

impl Target2 for DispatchManager {
    fn do_message(&self, msg: &MessageRef) -> bool {
        self.do_message_impl(msg)
    }
}

impl Serializable for DispatchManager {
    /// Writes the manager's state to the stream.
    fn write(&self, s: &dyn OStream) -> bool {
        self.write_impl(s)
    }
    /// Reads the manager's state from the stream.
    fn read(&self, s: &dyn IStream) -> bool {
        self.read_impl(s)
    }
    framework::gzclsid! {
        /// Returns the class identifier for the dispatch manager.
        return CLSID_DISPATCH_MANAGER
    }
}

impl DispatchManagerInterface for DispatchManager {
    fn init(&self) -> bool {
        self.init_impl()
    }
    fn shutdown(&self) -> bool {
        self.shutdown_impl()
    }
    fn can_dispatch(&self, dispatch_type: DispatchManagerDispatchType, x: f32, z: f32) -> bool {
        self.can_dispatch_impl(dispatch_type.0, x, z)
    }
    fn dispatch(&self, dispatch_type: DispatchManagerDispatchType, x: f32, z: f32) -> i32 {
        self.dispatch_impl(dispatch_type.0, x, z)
    }
    fn revoke_dispatch_by_id(&self, dispatch_id: u32) -> bool {
        self.revoke_dispatch_by_id_impl(dispatch_id)
    }
    fn revoke_dispatch_by_pylon(&self, pylon_occupant: Option<&Rc<dyn PylonOccupantInterface>>) -> bool {
        self.revoke_dispatch_by_pylon_impl(pylon_occupant)
    }
    fn revoke_all_dispatches(&self, _a0: DispatchManagerDispatchType) -> bool {
        self.revoke_all_dispatches_impl()
    }
    fn get_dispatch_info(&self, dispatch_id: u32, out_dispatch_info: &mut DispatchManager_DispatchInfo) -> bool {
        self.dispatch_info_impl(dispatch_id).map(|d| *out_dispatch_info = d).is_some()
    }
    fn get_dispatch_count(&self, dispatch_type: DispatchManagerDispatchType) -> i32 {
        self.get_dispatch_count_impl(dispatch_type.0)
    }
    fn get_dispatch_id_array(
        &self,
        dispatch_type: DispatchManagerDispatchType,
        out_ids: &mut [u32],
        out_count: &mut u32,
    ) {
        self.get_dispatch_id_array_impl(dispatch_type.0, out_ids, out_count);
    }
    fn register_dispatch_source(&self, dispatch_source: Option<&Rc<dyn DispatchSource>>) {
        self.register_dispatch_source_impl(dispatch_source);
    }
    fn unregister_dispatch_source(&self, dispatch_source: Option<&Rc<dyn DispatchSource>>) {
        self.unregister_dispatch_source_impl(dispatch_source);
    }
    fn get_dispatch_source(&self, dispatch_id: u32) -> Option<Rc<dyn DispatchSource>> {
        self.get_dispatch_source_impl(dispatch_id)
    }
    fn begin_dispatch_tool(&self, dispatch_type: DispatchManagerDispatchType) -> bool {
        self.begin_dispatch_tool_impl(dispatch_type.0)
    }
    fn end_dispatch_tool(&self, dispatch_type: DispatchManagerDispatchType) -> bool {
        self.end_dispatch_tool_impl(dispatch_type.0)
    }
    /// Returns the currently active pylon occupant, if one is set.
    fn get_active_pylon(&self) -> Option<Rc<dyn PylonOccupantInterface>> {
        self.active_pylon.borrow().clone()
    }
    fn set_active_pylon(&self, pylon_occupant: Option<&Rc<dyn PylonOccupantInterface>>) {
        self.set_active_pylon_impl(pylon_occupant);
    }
    fn get_automaton_from_pylon(
        &self,
        pylon_occupant: Option<&Rc<dyn PylonOccupantInterface>>,
    ) -> Option<Rc<dyn AutomatonInterface>> {
        self.get_automaton_from_pylon_impl(pylon_occupant)
    }
    fn get_available_pylon_count(&self, dispatch_type: DispatchManagerDispatchType) -> i32 {
        self.get_available_pylon_count_impl(dispatch_type.0)
    }
    /// Returns the dispatch vehicle view, if one is set.
    fn get_dispatch_vehicle_view(&self) -> Option<Rc<dyn DispatchVehicleViewInterface>> {
        self.view().map(|h| h as Rc<dyn DispatchVehicleViewInterface>)
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_dispatch;
#[cfg(test)]
mod tests_persist;
#[cfg(test)]
mod tests_pylons;
#[cfg(test)]
mod tests_sources;
#[cfg(test)]
mod tests_support;

#[cfg(test)]
mod state_tests {
    use super::*;

    #[test]
    fn dispatch_state_is_send_sync_and_starts_without_tool() {
        fn ok<T: Send + Sync>() {}
        ok::<DispatchState>();
        let s = DispatchState::initial();
        assert_eq!((s.initialized, s.loaded, s.last_id, s.tool_type), (false, false, 0, NO_TOOL));
    }

    #[test]
    fn setters_touch_only_their_field() {
        let m = DispatchManager::new();
        m.set_s_last_id(7);
        m.set_s_tool_type(3);
        assert_eq!((m.s_last_id(), m.s_tool_type(), m.s_initialized(), m.s_loaded()), (7, 3, false, false));
    }
}
