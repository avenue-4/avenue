//! Tests for the ambience manager's handlers, run against logging fakes: the railway crossing message handler, and the reference counts kept by the occupant handler.
use super::*;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{c_char, c_void};
use std::fmt::Write;

thread_local! {
    static LOG: RefCell<String> = const { RefCell::new(String::new()) };
    static OCC32: Cell<u32> = const { Cell::new(0) };
    static TRK32: Cell<u32> = const { Cell::new(0) };
    static MGR: Cell<usize> = const { Cell::new(0) };
    static OCCS: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    static THE_OCC: Cell<usize> = const { Cell::new(0) };
    static THE_LOT: Cell<usize> = const { Cell::new(0) };
    static FILT: Cell<usize> = const { Cell::new(0) };
    static TICKS: Cell<(u32, u32)> = const { Cell::new((0, 0)) };
    /// Named occupants of the T-Audio-02 cases (the driver's `reg`): ptr32 and name.
    static SYMS: RefCell<Vec<(u32, &'static str)>> = const { RefCell::new(Vec::new()) };
}
fn addr<T: ?Sized>(r: &Rc<T>) -> usize {
    Rc::as_ptr(r).cast::<()>() as usize
}
/// The driver's hook for the occupant init handler, which logs each occupant it is given.
fn init_logger(m: &AudioAmbienceManager, o: Option<&Rc<dyn OccupantInterface>>) {
    let a = o.map_or(0, addr);
    let idx = OCCS.with(|v| v.borrow().iter().position(|&x| x == a).map_or(-1, framework::cast::IntCast::trunc::<i32>));
    log(&format!(
        "init {} occ={idx} refs={}",
        u8::from(std::ptr::from_ref(m) as usize == MGR.with(std::cell::Cell::get)),
        m.ref_count()
    ));
}
/// The driver's hooks of HandleRemove/Insert/MoveOccupant and _`UpdateLotOccupantsForConditionChange`.
struct Handlers;
impl AmbienceOccupantHandlers for Handlers {
    fn handle_remove_occupant(&self, o: Option<&Rc<dyn OccupantInterface>>) -> bool {
        log(&format!("h.remove 1 {}", u8::from(o.map(addr) == Some(THE_OCC.with(std::cell::Cell::get)))));
        true
    }
    fn handle_insert_occupant(&self, o: Option<&Rc<dyn OccupantInterface>>) -> bool {
        log(&format!("h.insert 1 {}", u8::from(o.map(addr) == Some(THE_OCC.with(std::cell::Cell::get)))));
        true
    }
    fn handle_move_occupant(&self, o: Option<&Rc<dyn OccupantInterface>>) -> bool {
        log(&format!("h.move 1 {}", u8::from(o.map(addr) == Some(THE_OCC.with(std::cell::Cell::get)))));
        true
    }
    fn update_lot_occupants_for_condition_change(&self, l: Option<&Rc<dyn LotInterface>>, a: i32, b: i32) -> bool {
        log(&format!("h.update 1 {} {a} {b}", u8::from(l.map(addr) == Some(THE_LOT.with(std::cell::Cell::get)))));
        true
    }
}
fn log(s: &str) {
    LOG.with(|l| writeln!(l.borrow_mut(), "{s}").unwrap());
}
fn sym(x: u32) -> String {
    let (o, t) = (OCC32.with(std::cell::Cell::get), TRK32.with(std::cell::Cell::get));
    if let Some((a, n)) = SYMS.with(|v| {
        v.borrow().iter().filter(|(a, _)| x.wrapping_sub(*a) < 0x100).min_by_key(|(a, _)| x.wrapping_sub(*a)).copied()
    }) {
        format!("{n}+{:x}", x.wrapping_sub(a))
    } else if t != 0 && x == t {
        "trk".into()
    } else if o != 0 && x.wrapping_sub(o) < 0x10_0000 {
        format!("occ+{:x}", x.wrapping_sub(o))
    } else {
        format!("{x:x}")
    }
}

/// The event the driver creates for each request; its release logs "ev.release".
struct Evt;
impl AmbienceSndEvent for Evt {
    fn set_igz_unknown(&self, _u: Option<Rc<dyn framework::Object>>) {
        unreachable!("set_igz_unknown")
    }
    fn set_data(&self, _n: usize, _v: u32) {
        unreachable!("set_data")
    }
}
impl Drop for Evt {
    fn drop(&mut self) {
        log("ev.release");
    }
}

/// Every fake COM object but the occupant and its tracked interface.
#[derive(Default)]
struct Obj {
    name: &'static str,
    v1: Cell<u32>,
    v2: Cell<u32>,
    v3: Cell<u32>,
    occs: RefCell<Vec<Rc<dyn OccupantInterface>>>,
    lot: RefCell<Option<Rc<Obj>>>,
    occ: RefCell<Option<Rc<dyn OccupantInterface>>>,
    msg: RefCell<Option<Rc<Obj>>>,
    unk: RefCell<Option<Rc<dyn Object>>>,
}
fn obj(name: &'static str) -> Rc<Obj> {
    Rc::new(Obj { name, ..Default::default() })
}
impl Object for Obj {
    /// As the message's `Object`: OccupantInterface / LotInterface when set (no `AddRef`, as the driver).
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        log(&format!("{}.qi {iid:08x}", self.name));
        match iid {
            IID_OCCUPANT => self.occ.borrow().clone().map(|o| o as framework::DynObj),
            IID_LOT => self.lot.borrow().clone().map(|l| framework::answer!(dyn LotInterface, l)),
            _ => None,
        }
    }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => {
                log(&format!("{}.addref", self.name));
                1
            }
            framework::refcount::Op::Release => {
                log(&format!("{}.release", self.name));
                1
            }
            framework::refcount::Op::Get => 1,
        }
    }
}
impl AudioScapeManagerInterface for Obj {
    fn init(&self) -> bool {
        unreachable!("init")
    }
    fn shutdown(&self) -> bool {
        unreachable!("shutdown")
    }
    fn create_layer(&self, _name: &EngineString, _layer: u32, _group: u32, _radius: f32) -> bool {
        unreachable!("create_layer")
    }
    fn destroy_layer(&self, _id: u32) -> bool {
        unreachable!("destroy_layer")
    }
    fn clear_layer(&self, _id: u32) -> bool {
        unreachable!("clear_layer")
    }
    fn clear_all_layers(&self, _layer: u32, _keep_sounds: bool) -> bool {
        unreachable!("clear_all_layers")
    }
    fn get_distributed_group_positions_avg_intersected(
        &self,
        _layer: u32,
        _group: u32,
        _out_rect: &mut GridRect<f32>,
        _out_positions: &mut [Vector3],
        _out_capacity: &mut i32,
        _out_count: &mut i32,
        _intersected: bool,
    ) -> bool {
        unreachable!("get_distributed_group_positions_avg_intersected")
    }
    fn get_distributed_group_positions_avg(
        &self,
        _group_id: u32,
        _out_rect: &mut GridRect<f32>,
        _out_positions: &mut [Vector3],
        _out_x: &mut i32,
        _out_y: &mut i32,
        _include_all: bool,
    ) -> bool {
        unreachable!("get_distributed_group_positions_avg")
    }
    fn get_group_positions(
        &self,
        _group_id: u32,
        _out_positions: &mut [Vector3],
        _out_count: &mut i32,
        _out_count_total: &mut i32,
    ) -> bool {
        unreachable!("get_group_positions")
    }
    fn insert_instance(&self, _layer: u32, _occupant_id: u32, _pos: &Vector3, _radius: f32) -> bool {
        unreachable!("insert_instance")
    }
    fn insert_instance_group(
        &self,
        _layer: u32,
        _group: u32,
        _looping: bool,
        _inst: u32,
        _pos: &Vector3,
        _radius: f32,
    ) -> bool {
        unreachable!("insert_instance_group")
    }
    fn remove_instance(&self, _layer: u32, _occupant_id: u32) -> bool {
        unreachable!("remove_instance")
    }
    fn update_instance(&self, _layer: u32, _occupant_id: u32, _pos: &Vector3, _radius: f32) -> bool {
        unreachable!("update_instance")
    }
    fn register_layer_sound(
        &self,
        _layer: u32,
        _sound_id: u32,
        _looping: bool,
        _priority: i32,
        _min: i32,
        _max: i32,
    ) -> bool {
        unreachable!("register_layer_sound")
    }
    fn unregister_layer_sound(&self, _layer: u32, _sound_id: u32) -> bool {
        unreachable!("unregister_layer_sound")
    }
    fn do_message(&self, _message: Option<&Rc<dyn Message2>>) -> bool {
        unreachable!("do_message")
    }
    fn get_service_id(&self) -> i32 {
        unreachable!("get_service_id")
    }
    fn set_service_id(&self, _service_id: u32) {
        unreachable!("set_service_id")
    }
    fn get_service_priority(&self) -> i32 {
        unreachable!("get_service_priority")
    }
    fn is_service_running(&self) -> bool {
        unreachable!("is_service_running")
    }
    fn set_service_running(&self, _running: bool) {
        unreachable!("set_service_running")
    }
    fn on_idle(&self, _count: u32) -> bool {
        unreachable!("on_idle")
    }
    fn on_tick(&self, _delta: u32) -> bool {
        unreachable!("on_tick")
    }
}
impl AmbienceFilter for Obj {
    fn init(&self) -> bool {
        unreachable!()
    }
    fn shutdown(&self) -> bool {
        unreachable!()
    }
}
impl AmbienceMgrSndSys for Obj {
    fn event_create(&self, id: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> Option<Rc<dyn AmbienceSndEvent>> {
        log(&format!("{}.create {id:08x} 5b523ba4 {} {} {} {}", self.name, sym(d1), sym(d2), sym(d3), sym(d4)));
        Some(Rc::new(Evt))
    }
    fn post_event(&self, evt: Option<&Rc<dyn AmbienceSndEvent>>) -> bool {
        log(&format!("{}.postevt {}", self.name, if evt.is_some() { "ev" } else { "null" }));
        true
    }
    fn post_event_data(&self, id: u32, d1: u32, d2: u32, d3: u32, d4: u32) -> bool {
        log(&format!("{}.post {id:08x} {} {} {} {}", self.name, sym(d1), sym(d2), sym(d3), sym(d4)));
        true
    }
    fn register_event_handler(&self, _h: &AudioAmbienceManager) -> bool {
        log(&format!("{}.handler 1", self.name));
        true
    }
    fn unregister_event_handler(&self, _h: &AudioAmbienceManager) -> bool {
        unreachable!("unregister_event_handler")
    }
}
impl OccupantFilterInterface for Obj {
    fn is_occupant_included(&self, _a0: Option<&Rc<dyn OccupantInterface>>) -> bool {
        unreachable!()
    }
    fn is_occupant_type_included(&self, _a0: u32) -> bool {
        unreachable!()
    }
    fn is_property_holder_included(&self, _a0: Option<&Rc<dyn PropertyHolderInterface>>) -> bool {
        unreachable!()
    }
}
impl AmbienceLayerSlots for Obj {
    fn shutdown(&self) -> bool {
        log(&format!("{}.shutdown", self.name));
        true
    }
    fn set_score_master_volume(&self, v: u32) {
        log(&format!("{}.volume {v}", self.name));
    }
    fn handle_occupant(&self, occ: Option<&Rc<dyn OccupantInterface>>) -> bool {
        log(&format!("{}.handleoccupant {}", self.name, u8::from(occ.is_some())));
        true
    }
    fn pause(&self, b: bool) {
        log(&format!("{}.pause {}", self.name, u8::from(b)));
    }
    fn handle_cell(&self, x: i32, z: i32) -> bool {
        log(&format!("{}.cell {x} {z}", self.name));
        true
    }
    fn begin_update(&self, _r: &GridRect<f32>) {
        unreachable!("begin_update")
    }
    fn update(&self, e: u32, a: &mut Vector3, b: &mut Vector3) {
        // the driver prints whether the vectors are the manager's `position` / `direction`
        let m = MGR.with(std::cell::Cell::get) as *const AudioAmbienceManager;
        // SAFETY: MGR is set to the live manager of the _DoStageUpdate cases.
        let pa = unsafe { (*m).position.as_ptr() };
        // SAFETY: same live manager as above.
        let pb = unsafe { (*m).direction.as_ptr() };
        log(&format!(
            "{}.update {e} {} {} {:08x} {:08x}",
            self.name,
            u8::from(std::ptr::eq(std::ptr::from_ref(a), pa)),
            u8::from(std::ptr::eq(std::ptr::from_ref(b), pb)),
            a.x.to_bits(),
            b.z.to_bits()
        ));
    }
    fn end_update(&self) {
        unreachable!("end_update")
    }
}
impl AmbienceMessage for Obj {
    fn get_type(&self) -> u32 {
        log(&format!("{}.type", self.name));
        self.v1.get()
    }
    fn get_data1(&self) -> u32 {
        log(&format!("{}.data1", self.name));
        self.v2.get()
    }
}
/// The message words the typed payloads carry (the reads are not logged: the comparison drops
/// the original's `msg.*` reads, see [`behaviour`]).
impl Obj {
    fn data1(&self) -> u32 {
        self.v2.get()
    }
    fn data2(&self) -> u32 {
        self.v3.get()
    }
    fn unknown(&self) -> Option<Rc<dyn Object>> {
        self.unk.borrow().clone()
    }
}
impl AmbienceSndEventStd for Obj {
    fn as_message(&self) -> Rc<dyn AmbienceMessage> {
        log(&format!("{}.asmsg", self.name));
        self.msg.borrow().clone().unwrap()
    }
}
impl FakeTwentyFourHourClockInterface for Obj {
    fn get_hour(&self) -> u32 {
        log(&format!("{}.hour", self.name));
        self.v1.get()
    }
    fn get_minute(&self) -> u32 {
        log(&format!("{}.minute", self.name));
        self.v2.get()
    }
}

struct Occ {
    name: &'static str,
    flags: Cell<u32>,
    has_trk: Cell<bool>,
    trk: Rc<Trk>,
    holder: RefCell<Option<Rc<dyn PropertyHolderInterface>>>,
    pos: [f32; 3],
}
struct Trk {
    occ: RefCell<Option<Rc<dyn OccupantInterface>>>,
    pos: [f32; 3],
}
impl Object for Occ {
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        log(&format!("{}.qi {iid:08x}", self.name));
        if iid != IID_AMBIENCE_TRACKED_OBJECT || !self.has_trk.get() {
            return None;
        }
        Some(framework::answer!(dyn AutomatonInterface, self.trk.clone()))
    }
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => {
                log(&format!("{}.addref", self.name));
                1
            }
            framework::refcount::Op::Release => {
                log(&format!("{}.release", self.name));
                1
            }
            framework::refcount::Op::Get => 1,
        }
    }
}
/// Stand-in for the building view of an occupant: only its presence is observed.
struct BuildingStub;
impl Object for BuildingStub {}
impl FakeBuildingOccupantInterface for BuildingStub {}
/// Stand-in for the prop view of an occupant: only its presence is observed.
struct PropStub;
impl Object for PropStub {}
impl FakePropOccupantInterface for PropStub {}

impl OccupantInterface for Occ {
    // T-Audio-02: flag bit 30 answers the building view, bit 29 the prop view.
    fn as_building_occupant(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        (self.flags.get() >> 30 & 1 != 0).then(|| Rc::new(BuildingStub) as Rc<dyn BuildingOccupantInterface>)
    }
    fn as_prop_occupant(&self) -> Option<Rc<dyn PropOccupantInterface>> {
        (self.flags.get() >> 29 & 1 != 0).then(|| Rc::new(PropStub) as Rc<dyn PropOccupantInterface>)
    }
    fn init(&self) -> bool {
        unreachable!("init")
    }
    fn shutdown(&self) -> bool {
        unreachable!("shutdown")
    }
    fn is_initialized(&self) -> bool {
        unreachable!("is_initialized")
    }
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        log(&format!("{}.holder", self.name));
        self.holder.borrow().clone()
    }
    fn get_type(&self) -> u32 {
        unreachable!("get_type")
    }
    fn get_position(&self, out_pos: &mut [f32; 3]) {
        log(&format!("{}.pos", self.name));
        *out_pos = self.pos;
    }
    fn set_position(&self, _pos: &[f32; 3]) {
        unreachable!("set_position")
    }
    fn get_bounding_box(&self, _out_min: &mut [f32; 3], _out_max: &mut [f32; 3]) {
        unreachable!("get_bounding_box")
    }
    fn get_bounding_city_cells(&self, _out_rect: &mut GridRect<i32>) {
        unreachable!("get_bounding_city_cells")
    }
    fn set_removal_flags(&self, _flags: i32) {
        unreachable!("set_removal_flags")
    }
    fn unset_removal_flags(&self, _flags: i32) {
        unreachable!("unset_removal_flags")
    }
    fn can_remove(&self, _remove_arg: i32) -> bool {
        unreachable!("can_remove")
    }
    fn post_occupant_message(&self, _msg_type: u32, _msg_data: u32) {
        unreachable!("post_occupant_message")
    }
    fn get_highlight(&self) -> i32 {
        unreachable!("get_highlight")
    }
    fn set_highlight(&self, _highlight: i32, _highlight_flag: bool) {
        unreachable!("set_highlight")
    }
    fn set_visibility(&self, _visible: bool, _interactive: bool) {
        unreachable!("set_visibility")
    }
    fn get_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        unreachable!("get_placeable_object")
    }
    fn get_or_create_placeable_object(&self) -> Option<Rc<dyn PlaceableObject3DInterface>> {
        unreachable!("get_or_create_placeable_object")
    }
    fn set_placeable_object(&self, _placeable_object: Option<&Rc<dyn PlaceableObject3DInterface>>) {
        unreachable!("set_placeable_object")
    }
    fn is_occupant_group(&self, _group: u32) -> bool {
        unreachable!("is_occupant_group")
    }
    fn add_occupant_group(&self, _group: u32) {
        unreachable!("add_occupant_group")
    }
    fn get_occupant_groups(&self, _out_groups: &mut BTreeSet<u32>) -> bool {
        unreachable!("get_occupant_groups")
    }
    fn get_occupant_manager_b_box(&self, _out_box: &mut [u8; 4]) -> bool {
        unreachable!("get_occupant_manager_b_box")
    }
    fn set_occupant_manager_b_box(&self, _values: &[u8; 4]) {
        unreachable!("set_occupant_manager_b_box")
    }
    fn get_lot_tag(&self, _out_lot_tag: &mut u32) -> bool {
        unreachable!("get_lot_tag")
    }
    fn set_lot_tag(&self, _lot_tag: u32) {
        unreachable!("set_lot_tag")
    }
    fn set_flag(&self, _flag: u32) {
        unreachable!("set_flag")
    }
    fn set_all_flags(&self, _all_flags: u32) {
        unreachable!("set_all_flags")
    }
    fn clear_flag(&self, _flag: u32) {
        unreachable!("clear_flag")
    }
    fn is_flag_set(&self, flag_index: u32) -> bool {
        log(&format!("{}.flag {flag_index}", self.name));
        (self.flags.get() >> flag_index) & 1 != 0
    }
    fn get_flags(&self) -> u32 {
        unreachable!("get_flags")
    }
}
impl Object for Trk {
    // AddRef / Release / RefCount kept as written: they do more than count (a forward
    // to a base, a last-release action, a fake that logs the call)
    fn count_op(&self, op: framework::refcount::Op) -> u32 {
        match op {
            framework::refcount::Op::AddRef => {
                log("trk.addref");
                1
            }
            framework::refcount::Op::Release => {
                log("trk.release");
                1
            }
            framework::refcount::Op::Get => 1,
        }
    }
}
impl FakeAutomatonInterface for Trk {
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        log("trk.occ");
        self.occ.borrow().clone()
    }
    fn get_position(&self, out: &mut [f32; 3]) {
        log("trk.pos");
        *out = self.pos;
    }
    fn add_callback(&self, _t: Option<&Rc<dyn framework::MessageTarget2Interface>>) {
        log("trk.addtarget 1");
    }
    fn remove_callback(&self, _t: Option<&Rc<dyn framework::MessageTarget2Interface>>) {
        log("trk.removetarget 1");
    }
}

impl OccupantManagerInterface for Obj {
    fn init(&self) -> bool {
        unreachable!("init")
    }
    fn shutdown(&self) -> bool {
        unreachable!("shutdown")
    }
    fn set_city_size(&self, _a0: f32, _a1: f32) -> bool {
        unreachable!("set_city_size")
    }
    fn get_occupant_manager_cell_sizes(&self, _a0: &mut f32, _a1: &mut f32) {
        unreachable!("get_occupant_manager_cell_sizes")
    }
    fn get_world_cell_count(&self, _a0: &mut i32, _a1: &mut i32) {
        unreachable!("get_world_cell_count")
    }
    fn get_occupant_manager_cell_count(&self, _a0: &mut i32, _a1: &mut i32) {
        unreachable!("get_occupant_manager_cell_count")
    }
    fn get_occupant_manager_cell_bounds(&self, _a0: &mut i32, _a1: &mut i32, _a2: &mut i32, _a3: &mut i32) {
        unreachable!("get_occupant_manager_cell_bounds")
    }
    fn world_cell_to_occupant_manager_cell(&self, _a0: i32, _a1: i32, _a2: &mut i32, _a3: &mut i32) {
        unreachable!("world_cell_to_occupant_manager_cell")
    }
    fn occupant_manager_cell_to_world_cell(&self, _a0: i32, _a1: i32, _a2: &mut i32, _a3: &mut i32) {
        unreachable!("occupant_manager_cell_to_world_cell")
    }
    fn world_cell_to_standard_city_cell(&self, _a0: i32, _a1: i32, _a2: &mut i32, _a3: &mut i32) {
        unreachable!("world_cell_to_standard_city_cell")
    }
    fn standard_city_cell_to_world_cell(&self, _a0: i32, _a1: i32, _a2: &mut i32, _a3: &mut i32) {
        unreachable!("standard_city_cell_to_world_cell")
    }
    fn world_cell_to_position(&self, _a0: i32, _a1: i32, _a2: &mut f32, _a3: &mut f32) {
        unreachable!("world_cell_to_position")
    }
    fn position_to_world_cell(&self, _a0: f32, _a1: f32, _a2: &mut i32, _a3: &mut i32) {
        unreachable!("position_to_world_cell")
    }
    fn occupant_manager_cell_to_position(&self, _a0: i32, _a1: i32, _a2: &mut f32, _a3: &mut f32) {
        unreachable!("occupant_manager_cell_to_position")
    }
    fn position_to_occupant_manager_cell(&self, _a0: f32, _a1: f32, _a2: &mut i32, _a3: &mut i32) {
        unreachable!("position_to_occupant_manager_cell")
    }
    fn standard_city_cell_to_position(&self, _a0: i32, _a1: i32, _a2: &mut f32, _a3: &mut f32) {
        unreachable!("standard_city_cell_to_position")
    }
    fn position_to_standard_city_cell(&self, _a0: f32, _a1: f32, _a2: &mut i32, _a3: &mut i32) {
        unreachable!("position_to_standard_city_cell")
    }
    fn insert_occupant(&self, _a0: Option<&Rc<dyn OccupantInterface>>, _a1: u32) -> bool {
        unreachable!("insert_occupant")
    }
    fn remove_occupant(&self, _a0: Option<&Rc<dyn OccupantInterface>>, _a1: bool, _a2: u32) -> bool {
        unreachable!("remove_occupant")
    }
    fn remove_occupants(&self, _a0: i32, _a1: bool, _a2: u32) -> bool {
        unreachable!("remove_occupants")
    }
    fn remove_occupants_filter(&self, _a0: Option<&Rc<dyn OccupantFilterInterface>>, _a1: bool, _a2: u32) -> bool {
        unreachable!("remove_occupants_filter")
    }
    fn move_occupant(&self, _a0: Option<&Rc<dyn OccupantInterface>>, _a1: bool) -> bool {
        unreachable!("move_occupant")
    }
    fn is_cell_empty(&self, _a0: i32, _a1: i32) -> bool {
        unreachable!("is_cell_empty")
    }
    fn get_bounding_cells(&self, _a0: i32, _a1: i32, _a2: &mut [[i32; 2]; 8], _a3: &mut i32) -> i32 {
        unreachable!("get_bounding_cells")
    }
    fn find_occupant(
        &self,
        _a0: Option<&Rc<dyn OccupantInterface>>,
        _a1: bool,
        _a2: Option<&mut i32>,
        _a3: Option<&mut i32>,
    ) -> bool {
        unreachable!("find_occupant")
    }
    fn get_first_occupant_by_position(
        &self,
        _a0: &mut Option<Rc<dyn OccupantInterface>>,
        _a1: f32,
        _a2: f32,
        _a3: u32,
    ) -> bool {
        unreachable!("get_first_occupant_by_position")
    }
    fn get_first_occupant_by_position_filter(
        &self,
        _a0: &mut Option<Rc<dyn OccupantInterface>>,
        _a1: f32,
        _a2: f32,
        _a3: Option<&Rc<dyn OccupantFilterInterface>>,
    ) -> bool {
        unreachable!("get_first_occupant_by_position_filter")
    }
    fn get_first_occupant(&self, _a0: &mut Option<Rc<dyn OccupantInterface>>, _a1: i32, _a2: i32, _a3: u32) -> bool {
        unreachable!("get_first_occupant")
    }
    fn get_first_occupant_filter(
        &self,
        _a0: &mut Option<Rc<dyn OccupantInterface>>,
        _a1: i32,
        _a2: i32,
        _a3: Option<&Rc<dyn OccupantFilterInterface>>,
    ) -> bool {
        unreachable!("get_first_occupant_filter")
    }
    fn get_first_occupant_by_standard_city_cell(
        &self,
        _a0: &mut Option<Rc<dyn OccupantInterface>>,
        _a1: i32,
        _a2: i32,
        _a3: u32,
    ) -> bool {
        unreachable!("get_first_occupant_by_standard_city_cell")
    }
    fn get_first_occupant_by_standard_city_cell_filter(
        &self,
        _a0: &mut Option<Rc<dyn OccupantInterface>>,
        _a1: i32,
        _a2: i32,
        _a3: Option<&Rc<dyn OccupantFilterInterface>>,
    ) -> bool {
        unreachable!("get_first_occupant_by_standard_city_cell_filter")
    }
    fn get_first_occupant_by_standard_city_cells(
        &self,
        _a0: &mut Option<Rc<dyn OccupantInterface>>,
        _a1: Option<&[i32; 2]>,
        _a2: Option<&[i32; 2]>,
        _a3: u32,
    ) -> bool {
        unreachable!("get_first_occupant_by_standard_city_cells")
    }
    fn get_first_occupant_by_standard_city_cells_filter(
        &self,
        _a0: &mut Option<Rc<dyn OccupantInterface>>,
        _a1: Option<&[i32; 2]>,
        _a2: Option<&[i32; 2]>,
        _a3: Option<&Rc<dyn OccupantFilterInterface>>,
    ) -> bool {
        unreachable!("get_first_occupant_by_standard_city_cells_filter")
    }
    fn get_occupants_by_b_box(
        &self,
        _a0: &mut Vec<Rc<dyn OccupantInterface>>,
        _a1: Option<&[f32; 3]>,
        _a2: Option<&[f32; 3]>,
        _a3: u32,
        _a4: u32,
    ) -> bool {
        unreachable!("get_occupants_by_b_box")
    }
    fn get_occupants_by_b_box_filter(
        &self,
        _a0: &mut Vec<Rc<dyn OccupantInterface>>,
        _a1: Option<&[f32; 3]>,
        _a2: Option<&[f32; 3]>,
        _a3: Option<&Rc<dyn OccupantFilterInterface>>,
        _a4: u32,
    ) -> bool {
        unreachable!("get_occupants_by_b_box_filter")
    }
    fn get_occupants_by_occupant_manager_cells(
        &self,
        _a0: &mut Vec<Rc<dyn OccupantInterface>>,
        _a1: Option<&[i32; 2]>,
        _a2: Option<&[i32; 2]>,
        _a3: u32,
        _a4: u32,
    ) -> bool {
        unreachable!("get_occupants_by_occupant_manager_cells")
    }
    fn get_occupants_by_occupant_manager_cells_filter(
        &self,
        _a0: &mut Vec<Rc<dyn OccupantInterface>>,
        _a1: Option<&[i32; 2]>,
        _a2: Option<&[i32; 2]>,
        _a3: Option<&Rc<dyn OccupantFilterInterface>>,
        _a4: u32,
    ) -> bool {
        unreachable!("get_occupants_by_occupant_manager_cells_filter")
    }
    fn get_occupants_by_standard_city_cells(
        &self,
        _a0: &mut Vec<Rc<dyn OccupantInterface>>,
        _a1: Option<&[i32; 2]>,
        _a2: Option<&[i32; 2]>,
        _a3: u32,
        _a4: u32,
    ) -> bool {
        unreachable!("get_occupants_by_standard_city_cells")
    }
    fn get_occupants_by_standard_city_cells_filter(
        &self,
        _a0: &mut Vec<Rc<dyn OccupantInterface>>,
        _a1: Option<&[i32; 2]>,
        _a2: Option<&[i32; 2]>,
        _a3: Option<&Rc<dyn OccupantFilterInterface>>,
        _a4: u32,
    ) -> bool {
        unreachable!("get_occupants_by_standard_city_cells_filter")
    }
    fn iterate_occupants_by_b_box(
        &self,
        _a0: fn(&Rc<dyn OccupantInterface>, *mut c_void) -> bool,
        _a1: *mut c_void,
        _a2: Option<&[f32; 3]>,
        _a3: Option<&[f32; 3]>,
        _a4: u32,
    ) -> bool {
        unreachable!("iterate_occupants_by_b_box")
    }
    fn iterate_occupants_by_b_box_filter(
        &self,
        _a0: fn(&Rc<dyn OccupantInterface>, *mut c_void) -> bool,
        _a1: *mut c_void,
        _a2: Option<&[f32; 3]>,
        _a3: Option<&[f32; 3]>,
        _a4: Option<&Rc<dyn OccupantFilterInterface>>,
    ) -> bool {
        unreachable!("iterate_occupants_by_b_box_filter")
    }
    fn iterate_occupants(
        &self,
        _a0: fn(&Rc<dyn OccupantInterface>, *mut c_void) -> bool,
        _a1: *mut c_void,
        _a2: Option<&[i32; 2]>,
        _a3: Option<&[i32; 2]>,
        _a4: u32,
    ) -> bool {
        unreachable!("iterate_occupants")
    }
    fn iterate_occupants_filter(
        &self,
        callback: fn(&Rc<dyn OccupantInterface>, *mut c_void) -> bool,
        callback_data: *mut c_void,
        cell_min: Option<&[i32; 2]>,
        cell_max: Option<&[i32; 2]>,
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
    ) -> bool {
        let f = occupant_filter.expect("filter");
        log(&format!(
            "{}.iterate data={} rect={}{} filter refs={} types={}",
            self.name,
            u8::from(callback_data as usize == MGR.with(std::cell::Cell::get)),
            u8::from(cell_min.is_some()),
            u8::from(cell_max.is_some()),
            std::rc::Rc::strong_count(f),
            [0x278128a0u32, 0xa823821e, 0xc7cc75f1, 0x897f7ec2, 0]
                .iter()
                .map(|&t| u8::from(f.is_occupant_type_included(t)).to_string())
                .collect::<String>()
        ));
        let cb = iterate_occupants_on_init_callback as fn(&Rc<dyn OccupantInterface>, *mut c_void) -> bool;
        log(&format!("cb is_init={}", u8::from(callback as usize == cb as usize)));
        for o in self.occs.borrow().iter() {
            // The driver hooks the occupant init handler to a logger; this test does the same.
            let r = iterate_occupants_on_init_callback_with(Some(o), callback_data, &init_logger);
            log(&format!("cb r={}", u8::from(r)));
        }
        true
    }
    fn iterate_occupants_by_standard_city_cell_filter(
        &self,
        _a0: fn(&Rc<dyn OccupantInterface>, *mut c_void) -> bool,
        callback_data: *mut c_void,
        cell_min: Option<&[i32; 2]>,
        cell_max: Option<&[i32; 2]>,
        occupant_filter: Option<&Rc<dyn OccupantFilterInterface>>,
    ) -> bool {
        let (c0, c1) = (cell_min.expect("c0"), cell_max.expect("c1"));
        let f = occupant_filter.map_or("null", |f| {
            if Rc::as_ptr(f).cast::<()>() as usize == FILT.with(std::cell::Cell::get) { "filt" } else { "?" }
        });
        log(&format!(
            "{}.itercell {} {} {} {} data={} filt={f}",
            self.name,
            c0[0],
            c0[1],
            c1[0],
            c1[1],
            u8::from(callback_data as usize == MGR.with(std::cell::Cell::get))
        ));
        true
    }
    fn iterate_occupants_by_standard_city_cell(
        &self,
        _a0: fn(&Rc<dyn OccupantInterface>, *mut c_void) -> bool,
        _a1: *mut c_void,
        _a2: Option<&[i32; 2]>,
        _a3: Option<&[i32; 2]>,
        _a4: u32,
    ) -> bool {
        unreachable!("iterate_occupants_by_standard_city_cell")
    }
    fn release_occupant_list(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>) {
        log(&format!("{}.releaselist {}", self.name, out_occupants.len()));
        out_occupants.clear();
    }
    fn write(&self, _a0: &dyn OStream) -> bool {
        unreachable!("write")
    }
    fn read(&self, _a0: &dyn IStream) -> bool {
        unreachable!("read")
    }
    fn get_gzclsid(&self) -> i32 {
        unreachable!("get_gzclsid")
    }
    fn do_message(&self, _a0: Option<&Rc<dyn Message2>>) -> bool {
        unreachable!("do_message")
    }
}
impl LotInterface for Obj {
    fn as_property_holder(&self) -> Option<Rc<dyn PropertyHolderInterface>> {
        unreachable!("as_property_holder")
    }
    fn as_traffic_source(&self) -> Option<Rc<dyn TrafficSource>> {
        unreachable!("as_traffic_source")
    }
    fn init(&self) -> bool {
        unreachable!("init")
    }
    fn is_initialized(&self) -> bool {
        unreachable!("is_initialized")
    }
    fn shutdown(&self) -> bool {
        unreachable!("shutdown")
    }
    fn post_city_init(&self) {
        unreachable!("post_city_init")
    }
    fn get_lot_configuration(&self) -> Option<Rc<dyn LotConfigurationInterface>> {
        unreachable!("get_lot_configuration")
    }
    fn set_lot_configuration(&self, _a0: Option<&Rc<dyn LotConfigurationInterface>>) {
        unreachable!("set_lot_configuration")
    }
    fn get_lot_configuration_object(&self, _a0: Option<&Rc<dyn OccupantInterface>>) -> Option<Rc<LotConfigObject>> {
        unreachable!("get_lot_configuration_object")
    }
    fn get_flags(&self) -> i32 {
        unreachable!("get_flags")
    }
    fn set_flags(&self, _a0: i32) {
        unreachable!("set_flags")
    }
    fn get_bounding_rect(&self, _a0: &mut GridRect<i32>) {
        unreachable!("get_bounding_rect")
    }
    fn get_center(&self, _a0: &mut [f32; 3]) {
        unreachable!("get_center")
    }
    fn get_altitude(&self) -> f32 {
        unreachable!("get_altitude")
    }
    fn set_altitude(&self, _a0: f32) {
        unreachable!("set_altitude")
    }
    fn get_slope(&self) -> f32 {
        unreachable!("get_slope")
    }
    fn get_slope_at_time_of_construction(&self) -> f32 {
        unreachable!("get_slope_at_time_of_construction")
    }
    fn update_slope(&self) {
        unreachable!("update_slope")
    }
    fn get_location(&self, _a0: &mut i32, _a1: &mut i32) {
        unreachable!("get_location")
    }
    fn get_size(&self, _a0: &mut u8, _a1: &mut u8) {
        unreachable!("get_size")
    }
    fn get_facing(&self) -> i32 {
        unreachable!("get_facing")
    }
    fn set_facing(&self, _a0: i32) {
        unreachable!("set_facing")
    }
    fn get_unit(&self) -> Option<Rc<dyn BusinessUnitInterface>> {
        unreachable!("get_unit")
    }
    fn set_unit(&self, _a0: Option<&Rc<dyn BusinessUnitInterface>>) {
        unreachable!("set_unit")
    }
    fn has_job_access(&self) -> bool {
        unreachable!("has_job_access")
    }
    fn has_road_access(&self) -> bool {
        unreachable!("has_road_access")
    }
    fn has_organic_road_access(&self, _a0: BuildingOccupant_PurposeType) -> bool {
        unreachable!("has_organic_road_access")
    }
    fn update_road_access(&self) {
        unreachable!("update_road_access")
    }
    fn get_zone_type(&self) -> i32 {
        unreachable!("get_zone_type")
    }
    fn update_zone_type(&self) {
        unreachable!("update_zone_type")
    }
    fn get_state(&self) -> Lot_HabitationState {
        unreachable!("get_state")
    }
    fn set_state(&self, _a0: Lot_HabitationState, _a1: BuildingOccupant_WealthType, _a2: Lot_VacateReason) {
        unreachable!("set_state")
    }
    fn get_condition(&self) -> Lot_BuildingCondition {
        log(&format!("{}.cond", self.name));
        Lot_BuildingCondition(self.v1.get())
    }
    fn set_condition(&self, _a0: Lot_BuildingCondition) {
        unreachable!("set_condition")
    }
    fn is_in_livable_state(&self) -> bool {
        unreachable!("is_in_livable_state")
    }
    fn has_capacity(&self) -> bool {
        unreachable!("has_capacity")
    }
    fn is_in_demolishable_state(&self) -> bool {
        unreachable!("is_in_demolishable_state")
    }
    fn get_days_since_last_state_change(&self) -> i32 {
        unreachable!("get_days_since_last_state_change")
    }
    fn get_occupant_wealth(&self) -> BuildingOccupant_WealthType {
        unreachable!("get_occupant_wealth")
    }
    fn get_land_value(&self) -> u64 {
        unreachable!("get_land_value")
    }
    fn is_historical(&self) -> bool {
        unreachable!("is_historical")
    }
    fn set_historical(&self, _a0: bool) {
        unreachable!("set_historical")
    }
    fn get_vacate_reason(&self) -> Lot_VacateReason {
        unreachable!("get_vacate_reason")
    }
    fn get_building_type(&self, _a0: bool) -> i32 {
        unreachable!("get_building_type")
    }
    fn set_building_type(&self, _a0: u32) {
        unreachable!("set_building_type")
    }
    fn get_building(&self) -> Option<Rc<dyn BuildingOccupantInterface>> {
        unreachable!("get_building")
    }
    fn get_lot_occupants(&self, out_occupants: &mut Vec<Rc<dyn OccupantInterface>>) {
        log(&format!("{}.occs", self.name));
        out_occupants.extend(self.occs.borrow().iter().cloned());
    }
    fn get_capacity_by_wealth(&self, _a0: BuildingOccupant_WealthType) -> i32 {
        unreachable!("get_capacity_by_wealth")
    }
    fn get_capacity_by_developer_type(&self, _a0: BuildingDevelopmentSimulator_DeveloperType, _a1: bool) -> i32 {
        unreachable!("get_capacity_by_developer_type")
    }
    fn get_available_capacity(&self, _a0: BuildingDevelopmentSimulator_DeveloperType, _a1: bool) -> i32 {
        unreachable!("get_available_capacity")
    }
    fn get_population(&self, _a0: BuildingDevelopmentSimulator_DeveloperType) -> i32 {
        unreachable!("get_population")
    }
    fn get_populations(&self) -> Vec<BTreeMap<u32, u16>> {
        unreachable!("get_populations")
    }
    fn set_population(&self, _a0: BuildingDevelopmentSimulator_DeveloperType, _a1: u16) -> bool {
        unreachable!("set_population")
    }
    fn get_travel_population(&self, _a0: BuildingDevelopmentSimulator_DeveloperType) -> i32 {
        unreachable!("get_travel_population")
    }
    fn reset_travel_population(&self) {
        unreachable!("reset_travel_population")
    }
    fn add_travel_population(&self, _a0: Option<&Rc<dyn LotInterface>>) {
        unreachable!("add_travel_population")
    }
    fn get_travel_designate(&self) -> Option<Rc<dyn LotInterface>> {
        unreachable!("get_travel_designate")
    }
    fn set_travel_designate(&self, _a0: Option<&Rc<dyn LotInterface>>) {
        unreachable!("set_travel_designate")
    }
    fn get_occupancy(&self) -> f32 {
        unreachable!("get_occupancy")
    }
    fn get_occupancy_by_type(&self, _a0: &mut BTreeMap<u32, Percentage>) {
        unreachable!("get_occupancy_by_type")
    }
    fn get_travel_jobs(&self, _a0: BuildingOccupant_WealthType) -> f32 {
        unreachable!("get_travel_jobs")
    }
    fn get_jobs(&self, _a0: &mut [f32; 4]) -> f32 {
        unreachable!("get_jobs")
    }
    fn get_needs_power(&self) -> bool {
        unreachable!("get_needs_power")
    }
    fn get_has_power(&self) -> bool {
        unreachable!("get_has_power")
    }
    fn set_has_power(&self, _a0: bool) {
        unreachable!("set_has_power")
    }
    fn get_vertices_are_locked(&self) -> bool {
        unreachable!("get_vertices_are_locked")
    }
    fn set_vertices_are_locked(&self, _a0: bool) {
        unreachable!("set_vertices_are_locked")
    }
}

/// Property holder whose properties answer GetValBool/GetValUint32 with one value (the
/// driver hooks `cSCPropertyHelp::GetPropertyValue` to the same table).
struct Holder {
    props: Vec<Rc<Prop>>,
}
struct Prop {
    me: Weak<Prop>,
    id: u32,
    v: u32,
    /// The float array of the vector<float> `GetPropertyValue` (T-Audio-02).
    fv: Vec<f32>,
}
impl Object for Holder {}
impl Object for Prop {}
impl PropertyHolderInterface for Holder {
    fn has_property(&self, id: u32) -> bool {
        log(&format!("holder.has {id:08x}"));
        self.props.iter().any(|p| p.id == id)
    }
    fn get_property_list(&self) -> Option<Rc<dyn UnknownListInterface>> {
        unreachable!("get_property_list")
    }
    fn get_property(&self, id: u32) -> Option<Rc<dyn PropertyInterface>> {
        self.props.iter().find(|p| p.id == id).map(|p| p.clone() as Rc<dyn PropertyInterface>)
    }
    fn get_property_u32(&self, _id: u32, _out_property: &mut u32) -> bool {
        unreachable!("get_property_u32")
    }
    fn get_property_string(&self, _id: u32, _out_string: &mut EngineString) -> bool {
        unreachable!("get_property_string")
    }
    fn get_property_ref(&self, _id: u32, _iid: u32) -> Option<std::rc::Rc<dyn framework::Object>> {
        unreachable!("get_property_ref")
    }
    fn get_property_data(&self, _id: u32, _buffer: *mut c_void, _size: &mut u32) -> bool {
        unreachable!("get_property_data")
    }
    fn add_property(&self, _property: Option<&Rc<dyn PropertyInterface>>, _notify: bool) {
        unreachable!("add_property")
    }
    fn add_property_variant(&self, _id: u32, _variant: Option<&Rc<dyn VariantInterface>>, _notify: bool) {
        unreachable!("add_property_variant")
    }
    fn add_property_u32(&self, _id: u32, _value: u32, _is_hidden: bool) {
        unreachable!("add_property_u32")
    }
    fn add_property_string(&self, _id: u32, _string: &EngineString, _notify: bool) {
        unreachable!("add_property_string")
    }
    fn add_property_unknown(&self, _id: u32, _unknown_obj: Option<&Rc<dyn Object>>, _is_hidden: bool) {
        unreachable!("add_property_unknown")
    }
    fn add_property_data(&self, _id: u32, _data_ptr: *mut c_void, _size: u32, _is_hidden: bool) {
        unreachable!("add_property_data")
    }
    fn copy_add_property(&self, _property: Option<&Rc<dyn PropertyInterface>>, _notify: bool) {
        unreachable!("copy_add_property")
    }
    fn remove_property(&self, _id: u32, _notify: bool) -> bool {
        unreachable!("remove_property")
    }
    fn remove_all_properties(&self, _notify: bool) {
        unreachable!("remove_all_properties")
    }
    fn enum_properties(&self, _enum_fn: PropertyHolder_EnumFn, _client_data: *mut c_void) {
        unreachable!("enum_properties")
    }
    fn enum_properties_filtered(
        &self,
        _enum_filter_fn: PropertyHolder_EnumFilterFn,
        _enum_fn: PropertyHolder_EnumFn,
        _client_data: *mut c_void,
    ) {
        unreachable!("enum_properties_filtered")
    }
    fn compact_properties(&self) {
        unreachable!("compact_properties")
    }
}
impl PropertyInterface for Prop {
    fn get_property_id(&self) -> u32 {
        self.id
    }
    fn set_property_id(&self, _property_id: u32) {
        unreachable!("set_property_id")
    }
    fn get_property_value(&self) -> Rc<dyn VariantInterface> {
        self.me.upgrade().unwrap()
    }
    fn get_property_value_mut(&self) -> Rc<dyn VariantInterface> {
        self.me.upgrade().unwrap()
    }
    fn set_property_value(&self, _variant: &dyn VariantInterface) -> bool {
        unreachable!("set_property_value")
    }
    fn write(&self, _stream: &dyn OStream) -> bool {
        unreachable!("write")
    }
    fn read(&self, _stream: &dyn IStream) -> bool {
        unreachable!("read")
    }
}
impl VariantInterface for Prop {
    fn get_type(&self) -> u32 {
        unreachable!("get_type")
    }
    fn get_count(&self) -> u32 {
        self.fv.len().trunc::<u32>()
    }
    fn erase(&self) -> bool {
        unreachable!("erase")
    }
    fn copy_from(&self, _variant: &dyn VariantInterface) -> bool {
        unreachable!("copy_from")
    }
    fn create_copy(&self, _out_variant: &mut Option<Rc<dyn VariantInterface>>) -> bool {
        unreachable!("create_copy")
    }
    fn can_get_val(&self, _get_val: u32) -> bool {
        unreachable!("can_get_val")
    }
    fn get_val_bool(&self, out_val_bool: &mut bool) -> u32 {
        *out_val_bool = self.v != 0;
        1
    }
    fn get_val_bool_2(&self) -> bool {
        unreachable!("get_val_bool_2")
    }
    fn set_val_bool(&self, _val_bool: bool) -> u32 {
        unreachable!("set_val_bool")
    }
    fn get_val_uint8(&self, _out_val: &mut u8) -> u32 {
        unreachable!("get_val_uint8")
    }
    fn get_val_uint8_2(&self) -> u8 {
        unreachable!("get_val_uint8_2")
    }
    fn set_val_uint8(&self, _val: u8) -> u32 {
        unreachable!("set_val_uint8")
    }
    fn get_val_sint8(&self, _out_val: &mut i8) -> u32 {
        unreachable!("get_val_sint8")
    }
    fn get_val_sint8_2(&self) -> i8 {
        unreachable!("get_val_sint8_2")
    }
    fn set_val_sint8(&self, _val: i8) -> u32 {
        unreachable!("set_val_sint8")
    }
    fn get_val_uint16(&self, _out_val_uint16: &mut u16) -> u32 {
        unreachable!("get_val_uint16")
    }
    fn get_val_uint16_2(&self) -> u16 {
        unreachable!("get_val_uint16_2")
    }
    fn set_val_uint16(&self, _val: u16) -> u32 {
        unreachable!("set_val_uint16")
    }
    fn get_val_sint16(&self, _out_val_sint16: &mut i16) -> u32 {
        unreachable!("get_val_sint16")
    }
    fn get_val_sint16_2(&self) -> i16 {
        unreachable!("get_val_sint16_2")
    }
    fn set_val_sint16(&self, _val: i16) -> u32 {
        unreachable!("set_val_sint16")
    }
    fn get_val_uint32(&self, out_val_uint32: &mut u32) -> u32 {
        *out_val_uint32 = self.v;
        1
    }
    fn get_val_uint32_2(&self) -> u32 {
        unreachable!("get_val_uint32_2")
    }
    fn set_val_uint32(&self, _val: u32) -> u32 {
        unreachable!("set_val_uint32")
    }
    fn get_val_sint32(&self, _out_val_sint32: &mut i32) -> u32 {
        unreachable!("get_val_sint32")
    }
    fn get_val_sint32_2(&self) -> i32 {
        unreachable!("get_val_sint32_2")
    }
    fn set_val_sint32(&self, _val: i32) -> u32 {
        unreachable!("set_val_sint32")
    }
    fn get_val_uint64(&self, _out_val_uint64: &mut u64) -> u32 {
        unreachable!("get_val_uint64")
    }
    fn get_val_uint64_2(&self) -> u64 {
        unreachable!("get_val_uint64_2")
    }
    fn set_val_uint64(&self, _val: u64) -> u32 {
        unreachable!("set_val_uint64")
    }
    fn get_val_sint64(&self, _out_val_sint64: &mut i64) -> u32 {
        unreachable!("get_val_sint64")
    }
    fn get_val_sint64_2(&self) -> i64 {
        unreachable!("get_val_sint64_2")
    }
    fn set_val_sint64(&self, _val: i64) -> u32 {
        unreachable!("set_val_sint64")
    }
    fn get_val_uint_ptr(&self, _out_val_uint_ptr: &mut usize) -> u32 {
        unreachable!("get_val_uint_ptr")
    }
    fn get_val_uint_ptr_2(&self) -> usize {
        unreachable!("get_val_uint_ptr_2")
    }
    fn set_val_uint_ptr(&self, _val_uint_ptr: usize) -> u32 {
        unreachable!("set_val_uint_ptr")
    }
    fn get_val_float32(&self, _out_val_float32: &mut f32) -> u32 {
        unreachable!("get_val_float32")
    }
    fn get_val_float32_2(&self) -> f32 {
        unreachable!("get_val_float32_2")
    }
    fn set_val_float32(&self, _val: f32) {
        unreachable!("set_val_float32")
    }
    fn get_val_float64(&self, _out_val_float64: &mut f64) -> u32 {
        unreachable!("get_val_float64")
    }
    fn get_val_float64_2(&self) -> f64 {
        unreachable!("get_val_float64_2")
    }
    fn set_val_float64(&self, _val: f64) {
        unreachable!("set_val_float64")
    }
    fn get_val_char(&self, _out_val_char: &mut i8) -> u32 {
        unreachable!("get_val_char")
    }
    fn get_val_char_2(&self) -> i8 {
        unreachable!("get_val_char_2")
    }
    fn set_val_char(&self, _val_char: i8) -> u32 {
        unreachable!("set_val_char")
    }
    fn get_val_rz_unicode_char(&self, _out_val_rz_unicode_char: &mut u16) -> u32 {
        unreachable!("get_val_rz_unicode_char")
    }
    fn get_val_rz_unicode_char_2(&self) -> u16 {
        unreachable!("get_val_rz_unicode_char_2")
    }
    fn set_val_rz_unicode_char(&self, _val_rz_unicode_char: u16) -> u32 {
        unreachable!("set_val_rz_unicode_char")
    }
    fn get_val_rz_char(&self, _out_val_rz_char: &mut i8) -> u32 {
        unreachable!("get_val_rz_char")
    }
    fn get_val_rz_char_2(&self) -> i8 {
        unreachable!("get_val_rz_char_2")
    }
    fn set_val_rz_char(&self, _val_rz_char: i8) -> u32 {
        unreachable!("set_val_rz_char")
    }
    fn get_val_void_ptr(&self, _out_ptr: &mut *mut c_void) -> bool {
        unreachable!("get_val_void_ptr")
    }
    fn get_val_void_ptr_2(&self) -> *mut c_void {
        unreachable!("get_val_void_ptr_2")
    }
    fn set_val_void_ptr(&self, _void_ptr: *mut c_void) -> u32 {
        unreachable!("set_val_void_ptr")
    }
    fn create_val_string(&self, _out_string: &mut Option<EngineString>) -> bool {
        unreachable!("create_val_string")
    }
    fn get_val_string(&self, _out_string: &mut EngineString) {
        unreachable!("get_val_string")
    }
    fn set_val_string(&self, _string: &EngineString) {
        unreachable!("set_val_string")
    }
    fn get_val_void(&self, _buffer: *mut c_void, _out_val_void: &mut u32) -> bool {
        unreachable!("get_val_void")
    }
    fn set_val_void(&self, _data_ptr: *const c_void, _size: u32) {
        unreachable!("set_val_void")
    }
    fn get_val_unknown(&self, _iid: u32, _out_unknown: &mut Option<Rc<dyn Object>>) -> bool {
        unreachable!("get_val_unknown")
    }
    fn get_val_unknown_2(&self) -> Option<Rc<dyn Object>> {
        unreachable!("get_val_unknown_2")
    }
    fn set_val_unknown(&self, _unknown_obj: Option<&Rc<dyn Object>>) -> u32 {
        unreachable!("set_val_unknown")
    }
    fn as_bool(&self) -> *mut bool {
        unreachable!("as_bool")
    }
    fn as_bool_2(&self) -> bool {
        unreachable!("as_bool_2")
    }
    fn as_uint8(&self) -> *mut u8 {
        unreachable!("as_uint8")
    }
    fn as_uint8_2(&self) -> u8 {
        unreachable!("as_uint8_2")
    }
    fn as_sint8(&self) -> *mut i8 {
        unreachable!("as_sint8")
    }
    fn as_sint8_2(&self) -> i8 {
        unreachable!("as_sint8_2")
    }
    fn as_uint16(&self) -> *mut u16 {
        unreachable!("as_uint16")
    }
    fn as_uint16_2(&self) -> u16 {
        unreachable!("as_uint16_2")
    }
    fn as_sint16(&self) -> *mut i16 {
        unreachable!("as_sint16")
    }
    fn as_sint16_2(&self) -> i16 {
        unreachable!("as_sint16_2")
    }
    fn as_uint32(&self) -> *mut u32 {
        unreachable!("as_uint32")
    }
    fn as_uint32_2(&self) -> u32 {
        unreachable!("as_uint32_2")
    }
    fn as_sint32(&self) -> *mut i32 {
        unreachable!("as_sint32")
    }
    fn as_sint32_2(&self) -> i32 {
        unreachable!("as_sint32_2")
    }
    fn as_uint64(&self) -> *mut u64 {
        unreachable!("as_uint64")
    }
    fn as_uint64_2(&self) -> u64 {
        unreachable!("as_uint64_2")
    }
    fn as_sint64(&self) -> *mut i64 {
        unreachable!("as_sint64")
    }
    fn as_sint64_2(&self) -> i64 {
        unreachable!("as_sint64_2")
    }
    fn as_uint_ptr(&self) -> *mut usize {
        unreachable!("as_uint_ptr")
    }
    fn as_uint_ptr_2(&self) -> usize {
        unreachable!("as_uint_ptr_2")
    }
    fn as_float32(&self) -> *mut f32 {
        unreachable!("as_float32")
    }
    fn as_float32_2(&self) -> f32 {
        unreachable!("as_float32_2")
    }
    fn as_float64(&self) -> *mut f64 {
        unreachable!("as_float64")
    }
    fn as_float64_2(&self) -> f64 {
        unreachable!("as_float64_2")
    }
    fn as_char(&self) -> *mut c_char {
        unreachable!("as_char")
    }
    fn as_char_2(&self) -> i8 {
        unreachable!("as_char_2")
    }
    fn as_rz_unicode_char(&self) -> *mut u16 {
        unreachable!("as_rz_unicode_char")
    }
    fn as_rz_unicode_char_2(&self) -> u16 {
        unreachable!("as_rz_unicode_char_2")
    }
    fn as_rz_char(&self) -> *mut c_char {
        unreachable!("as_rz_char")
    }
    fn as_rz_char_2(&self) -> i8 {
        unreachable!("as_rz_char_2")
    }
    fn as_void_ptr(&self) -> *mut c_void {
        unreachable!("as_void_ptr")
    }
    fn as_void_ptr_2(&self) -> *mut c_void {
        unreachable!("as_void_ptr_2")
    }
    fn ref_bool(&self) -> *mut bool {
        unreachable!("ref_bool")
    }
    fn ref_bool_2(&self, _values: *const bool, _count: u32) {
        unreachable!("ref_bool_2")
    }
    fn ref_uint8(&self) -> *mut u8 {
        unreachable!("ref_uint8")
    }
    fn ref_uint8_2(&self, _bytes: *const u8, _count: u32) {
        unreachable!("ref_uint8_2")
    }
    fn ref_sint8(&self) -> *mut i8 {
        unreachable!("ref_sint8")
    }
    fn ref_sint8_2(&self, _values: *const i8, _count: u32) {
        unreachable!("ref_sint8_2")
    }
    fn ref_uint16(&self) -> *mut u16 {
        unreachable!("ref_uint16")
    }
    fn ref_uint16_2(&self, _values: *const u16, _count: u32) {
        unreachable!("ref_uint16_2")
    }
    fn ref_sint16(&self) -> *mut i16 {
        unreachable!("ref_sint16")
    }
    fn ref_sint16_2(&self, _values: *const i16, _count: u32) {
        unreachable!("ref_sint16_2")
    }
    fn ref_uint32(&self) -> *mut u32 {
        unreachable!("ref_uint32")
    }
    fn ref_uint32_2(&self, _values: *const u32, _count: u32) {
        unreachable!("ref_uint32_2")
    }
    fn ref_sint32(&self) -> *mut i32 {
        unreachable!("ref_sint32")
    }
    fn ref_sint32_2(&self, _values: *const i32, _count: u32) {
        unreachable!("ref_sint32_2")
    }
    fn ref_uint64(&self) -> *mut u64 {
        unreachable!("ref_uint64")
    }
    fn ref_uint64_2(&self, _values: *const u64, _count: u32) {
        unreachable!("ref_uint64_2")
    }
    fn ref_uint_ptr(&self) -> *mut usize {
        unreachable!("ref_uint_ptr")
    }
    fn ref_uint_ptr_2(&self, _values: *const usize, _count: u32) {
        unreachable!("ref_uint_ptr_2")
    }
    fn ref_sint64(&self) -> *mut i64 {
        unreachable!("ref_sint64")
    }
    fn ref_sint64_2(&self, _values: *const i64, _count: u32) {
        unreachable!("ref_sint64_2")
    }
    fn ref_float32(&self) -> *mut f32 {
        self.fv.as_ptr().cast_mut()
    }
    fn ref_float32_2(&self, _values: *const f32, _count: u32) {
        unreachable!("ref_float32_2")
    }
    fn ref_float64(&self) -> *mut f64 {
        unreachable!("ref_float64")
    }
    fn ref_float64_2(&self, _values: *const f64, _count: u32) {
        unreachable!("ref_float64_2")
    }
    fn ref_char(&self) -> *mut c_char {
        unreachable!("ref_char")
    }
    fn ref_char_2(&self, _values: *const c_char, _count: u32) {
        unreachable!("ref_char_2")
    }
    fn ref_rz_unicode_char(&self) -> *mut u16 {
        unreachable!("ref_rz_unicode_char")
    }
    fn ref_rz_unicode_char_2(&self, _values: *const u16, _count: u32) {
        unreachable!("ref_rz_unicode_char_2")
    }
    fn ref_rz_char(&self) -> *mut c_char {
        unreachable!("ref_rz_char")
    }
    fn ref_rz_char_2(&self, _values: *const c_char, _count: u32) {
        unreachable!("ref_rz_char_2")
    }
    fn ref_void_ptr(&self) -> *mut c_void {
        unreachable!("ref_void_ptr")
    }
    fn ref_void_ptr_2(&self, _out_ptr: *mut *const c_void, _count: u32) {
        unreachable!("ref_void_ptr_2")
    }
    fn ref_void(&self) -> *mut c_void {
        unreachable!("ref_void")
    }
    fn ref_void_2(&self, _out_buf: *mut c_void, _count: u32) {
        unreachable!("ref_void_2")
    }
    fn ref_igz_unknown(&self) -> *mut c_void {
        unreachable!("ref_igz_unknown")
    }
    fn ref_igz_unknown_2(&self, _iid: u32, _out_unknown: &mut Option<Rc<dyn Object>>) -> bool {
        unreachable!("ref_igz_unknown_2")
    }
    fn ref_igz_unknown_3(&self, _obj: Option<&Rc<dyn Object>>) -> u32 {
        unreachable!("ref_igz_unknown_3")
    }
}

fn holder(props: &[(u32, u32, bool)]) -> Rc<dyn PropertyHolderInterface> {
    let props =
        props.iter().map(|&(id, v, _)| Rc::new_cyclic(|me| Prop { me: me.clone(), id, v, fv: Vec::new() })).collect();
    Rc::new(Holder { props })
}

/// What the comparison with the original keeps: the sections whose calls still go through the
/// fakes, without the reads the typed messages now make (`msg.*`: the payload is read once, in
/// `DoMessage`) and without the AddRef/Release/the interface lookup the `Rc`s replace (no side effect:
/// Release below 2 deletes, the only use of the count). `-- rail` and `-- init k` are left out:
/// their type test and framework lookups are `DoMessage`'s dispatch and `ctx()` now (unit test
/// [`rail_crossing_posts_the_crossing_sound`], facade tests in `tests/behaviour_ambience.rs`).
/// The typed payload `DoMessage` builds from a message (`msg::OccupantInserted` and the others):
/// the OccupantInterface / LotInterface the interface lookup of its `Object` and the lot's data words.
fn typed(msg: &Obj) -> OccupantMessage {
    let unk = msg.unknown();
    let occ = || unk.as_ref().and_then(framework::object::RoleLookup::role::<dyn OccupantInterface>);
    match msg.v1.get() {
        MSG_OCCUPANT_REMOVED => OccupantMessage::Removed(occ()),
        MSG_OCCUPANT_INSERTED => OccupantMessage::Inserted(occ()),
        MSG_OCCUPANT_MOVED => OccupantMessage::Moved(occ()),
        MSG_LOT_CONDITION_CHANGED => OccupantMessage::LotCondition {
            lot: unk.as_ref().and_then(framework::object::RoleLookup::role::<dyn LotInterface>),
            old_condition: msg.data1(),
            data2: msg.data2(),
        },
        _ => OccupantMessage::LotState,
    }
}

/// Railway crossing message handling: without a sound system it returns true and does nothing; an occupant without the automaton face posts nothing; with the crossing sound (`0xaa87817a`) on the automaton's occupant, it posts `Start(sound, id, 1, 0)` and `Position(id, x, y, z)`, with id being the automaton.
#[test]
fn rail_crossing_posts_the_crossing_sound() {
    LOG.with(|l| l.borrow_mut().clear());
    let m = AudioAmbienceManager::new();
    let trk = Rc::new(Trk { occ: RefCell::new(None), pos: [-0.5, 7.25, 1e10] });
    let o = Rc::new(Occ {
        name: "occ",
        flags: Cell::new(0),
        has_trk: Cell::new(false),
        trk: trk.clone(),
        holder: RefCell::new(Some(holder(&[(PROP_RAILWAY_CROSSING_SOUND, 0x55, false)]))),
        pos: [0.0; 3],
    });
    *trk.occ.borrow_mut() = Some(o.clone() as Rc<dyn OccupantInterface>);
    TRK32.with(|c| c.set(ptr32(&trk)));
    let unk = || Some(o.clone() as Rc<dyn Object>);
    assert!(m.handle_railway_crossing_message(unk()), "no sound system");
    *m.snd_sys.borrow_mut() = Some(obj("snd"));
    assert!(m.handle_railway_crossing_message(unk()));
    assert!(!LOG.with(|l| l.borrow().contains("snd.post")), "no automaton: nothing posted");
    o.has_trk.set(true);
    assert!(m.handle_railway_crossing_message(unk()));
    let log = LOG.with(std::cell::RefCell::take);
    assert!(log.contains("snd.post ea451903 55 trk 1 0\nsnd.post ca45190f trk 0 7 540be400"), "{log}");
    std::mem::forget(m);
}

fn mkocc(name: &'static str) -> Rc<Occ> {
    let trk = Rc::new(Trk { occ: RefCell::new(None), pos: [0.0; 3] });
    Rc::new(Occ {
        name,
        flags: Cell::new(0),
        has_trk: Cell::new(false),
        trk,
        holder: RefCell::new(Some(holder(&[]))),
        pos: [0.0; 3],
    })
}

/// `HandleOccupantMessages` leaves the lot's and the occupant's reference counts as it found them. `query_rc` hands out an `Rc` clone, which stands in for the reference-count increment, and dropping that clone stands in for the release. An explicit release of it would therefore be one release too many: on a lot whose count was 1 (held by the lot manager) it would run shutdown on a lot still in the lot list, and the daily scan would then index its emptied population lists.
#[test]
fn occupant_messages_keep_the_qi_results_ref_counts_balanced() {
    LOG.with(|l| l.borrow_mut().clear());
    let m = AudioAmbienceManager::new();
    let msg = obj("msg");
    let unk = obj("unk");
    let lot = obj("lot");
    let occ = mkocc("occ");
    *unk.lot.borrow_mut() = Some(lot.clone());
    *unk.occ.borrow_mut() = Some(occ.clone() as Rc<dyn OccupantInterface>);
    *msg.unk.borrow_mut() = Some(unk.clone() as Rc<dyn Object>);
    for t in [MSG_LOT_CONDITION_CHANGED, MSG_OCCUPANT_INSERTED, MSG_OCCUPANT_REMOVED, MSG_OCCUPANT_MOVED] {
        msg.v1.set(t);
        assert!(m.handle_occupant_messages_with(Some(&typed(&msg)), &Handlers));
    }
    std::mem::forget(m);
    let log = LOG.with(std::cell::RefCell::take);
    let n = |s: &str| log.lines().filter(|l| *l == s).count();
    assert_eq!(n("lot.addref"), n("lot.release"), "lot AddRef/Release unbalanced:\n{log}");
    assert_eq!(n("occ.addref"), n("occ.release"), "occupant AddRef/Release unbalanced:\n{log}");
    assert_eq!(n("unk.addref"), n("unk.release"), "Object AddRef/Release unbalanced:\n{log}");
}

// ---- T-Audio-02: HandleInsert/Init/Move/RemoveOccupant and _UpdateLotOccupantsForConditionChange ----

thread_local! {
    static THE_LOT2: RefCell<Option<Rc<dyn LotInterface>>> = const { RefCell::new(None) };
}
