//! Tests Read and `GetNetworkInfo` against a reference dump. A harness runs the constructor and Read over streams assembled by [`stream`] (one per version 18..41, plus two consecutive reads and a `GetError` check), then writes the resulting state through Write into a fake stream that joins the bytes. It also captures the fields Write does not emit: the transit switch fields in map order, the ferry maps, and a few other fields. The same dump is produced from this port and compared.
//! Serializable objects are created from a u32 in the stream. The type comes from the id (`kind << 12`), so the QI lookup finds the requested interface.
use super::*;
use ::av_lib::load_save_help::ScanningIterator;
use framework::cast::*;

thread_local! {
    static IDS: RefCell<Vec<(usize, u32)>> = const { RefCell::new(Vec::new()) };
}
fn reg<T: ?Sized>(rc: &Rc<T>, id: u32) {
    IDS.with(|v| v.borrow_mut().push((Rc::as_ptr(rc).cast::<u8>() as usize, id)));
}
fn id_of(o: Option<&Rc<dyn Serializable>>) -> u32 {
    let Some(o) = o else { return 0 };
    let a = Rc::as_ptr(o).cast::<u8>() as usize;
    IDS.with(|v| v.borrow().iter().rev().find(|(x, _)| *x == a).map(|(_, i)| *i)).expect("object without id")
}
/// The object of the id: 1 u8 grid, 2 float grid, 3 u32 grid, 4 budget, 5 occupant.
fn make_obj(id: u32) -> Rc<dyn Serializable> {
    let o: Rc<dyn Serializable> = match id >> 12 {
        1 => ::av_lib::sim_grid::SimGrid::<u8>::new(),
        2 => ::av_lib::sim_grid::SimGrid::<f32>::new(),
        3 => ::av_lib::sim_grid::SimGrid::<u32>::new(),
        4 => crate::department_budget::DepartmentBudget::new(),
        5 => ::av_lib::lot_base_texture_occupant::LotBaseTextureOccupant::new(),
        k => panic!("id {id:#x}: tipo {k}"),
    };
    reg(&o, id);
    o
}

pub(super) struct Is {
    me: Weak<Is>,
    buf: Vec<u8>,
    pub(super) pos: Cell<usize>,
    err: Cell<bool>,
    force: Cell<bool>,
}
impl Is {
    pub(super) fn new(buf: Vec<u8>) -> Rc<Is> {
        Rc::new_cyclic(|me| Is {
            me: me.clone(),
            buf,
            pos: Cell::new(0),
            err: Cell::new(false),
            force: Cell::new(false),
        })
    }
    fn take(&self, n: usize) -> Option<&[u8]> {
        let p = self.pos.get();
        if p + n > self.buf.len() {
            self.err.set(true);
            return None;
        }
        self.pos.set(p + n);
        Some(&self.buf[p..p + n])
    }
}
impl Object for Is {
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        let me = std::rc::Rc::clone(&self);
        match iid {
            IID_DB_SEGMENT_I_STREAM => Some(framework::answer!(dyn DBSegmentIStreamInterface, me)),
            _ => None,
        }
    }
}
impl IStream for Is {
    /// This stream seen as a segment stream, through the self handle.
    fn as_db_segment_i_stream(&self) -> Option<std::rc::Rc<dyn DBSegmentIStreamInterface>> {
        self.me.upgrade().map(|me| me as std::rc::Rc<dyn DBSegmentIStreamInterface>)
    }
    fn skip(&self, _a0: u32) -> bool {
        unreachable!()
    }
    fn get_sint8(&self, out_byte: &mut i8) -> bool {
        match self.take(1) {
            Some(b) => {
                *out_byte = i8::from_le_bytes(b.try_into().unwrap());
                true
            }
            None => false,
        }
    }
    fn get_uint8(&self, out_byte: &mut u8) -> bool {
        match self.take(1) {
            Some(b) => {
                *out_byte = u8::from_le_bytes(b.try_into().unwrap());
                true
            }
            None => false,
        }
    }
    fn get_sint16(&self, out_short: &mut i16) -> bool {
        match self.take(2) {
            Some(b) => {
                *out_short = i16::from_le_bytes(b.try_into().unwrap());
                true
            }
            None => false,
        }
    }
    fn get_uint16(&self, out_word: &mut u16) -> bool {
        match self.take(2) {
            Some(b) => {
                *out_word = u16::from_le_bytes(b.try_into().unwrap());
                true
            }
            None => false,
        }
    }
    fn get_sint32(&self, out_int: &mut i32) -> bool {
        match self.take(4) {
            Some(b) => {
                *out_int = i32::from_le_bytes(b.try_into().unwrap());
                true
            }
            None => false,
        }
    }
    fn get_uint32(&self, out_dword: &mut u32) -> bool {
        match self.take(4) {
            Some(b) => {
                *out_dword = u32::from_le_bytes(b.try_into().unwrap());
                true
            }
            None => false,
        }
    }
    fn get_sint64(&self, out_long: &mut i64) -> bool {
        match self.take(8) {
            Some(b) => {
                *out_long = i64::from_le_bytes(b.try_into().unwrap());
                true
            }
            None => false,
        }
    }
    fn get_uint64(&self, _a0: &mut u64) -> bool {
        unreachable!()
    }
    fn get_float32(&self, out_float: &mut f32) -> bool {
        match self.take(4) {
            Some(b) => {
                *out_float = f32::from_le_bytes(b.try_into().unwrap());
                true
            }
            None => false,
        }
    }
    fn get_float64(&self, out_double: &mut f64) -> bool {
        match self.take(8) {
            Some(b) => {
                *out_double = f64::from_le_bytes(b.try_into().unwrap());
                true
            }
            None => false,
        }
    }
    fn get_rz_char_str(&self, _: &mut [u8]) -> u32 {
        unreachable!()
    }
    fn get_gz_str(&self, _a0: &mut EngineString) -> bool {
        unreachable!()
    }
    fn get_gz_serializable(&self, _a0: &dyn Serializable) -> bool {
        unreachable!()
    }
    fn get_void(&self, _: &mut [u8]) -> bool {
        unreachable!()
    }
    fn get_error(&self) -> bool {
        self.err.get() || self.force.get()
    }
    fn set_user_data(&self, _a0: Option<&Rc<dyn VariantInterface>>) {
        unreachable!()
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        unreachable!()
    }
}
impl DBSegmentIStreamInterface for Is {
    fn skip(&self, _a0: u32) -> bool {
        unreachable!()
    }
    fn get_sint8(&self, out_byte: &mut i8) -> bool {
        IStream::get_sint8(self, out_byte)
    }
    fn get_uint8(&self, out_byte: &mut u8) -> bool {
        IStream::get_uint8(self, out_byte)
    }
    fn get_sint16(&self, out_short: &mut i16) -> bool {
        IStream::get_sint16(self, out_short)
    }
    fn get_uint16(&self, out_word: &mut u16) -> bool {
        IStream::get_uint16(self, out_word)
    }
    fn get_sint32(&self, out_int: &mut i32) -> bool {
        IStream::get_sint32(self, out_int)
    }
    fn get_uint32(&self, out_dword: &mut u32) -> bool {
        IStream::get_uint32(self, out_dword)
    }
    fn get_sint64(&self, out_long: &mut i64) -> bool {
        IStream::get_sint64(self, out_long)
    }
    fn get_uint64(&self, _a0: &mut u64) -> bool {
        unreachable!()
    }
    fn get_float32(&self, out_float: &mut f32) -> bool {
        IStream::get_float32(self, out_float)
    }
    fn get_float64(&self, out_double: &mut f64) -> bool {
        IStream::get_float64(self, out_double)
    }
    fn get_rz_char_str(&self, _a0: &mut [u8]) -> bool {
        unreachable!()
    }
    fn get_gz_str(&self, _a0: &mut EngineString) -> bool {
        unreachable!()
    }
    fn get_gz_serializable(&self, _a0: &dyn Serializable) -> bool {
        unreachable!()
    }
    fn get_void(&self, _a0: &mut [u8]) -> bool {
        unreachable!()
    }
    fn get_error(&self) -> bool {
        IStream::get_error(self)
    }
    fn set_user_data(&self, _a0: Option<&Rc<dyn VariantInterface>>) {
        unreachable!()
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        unreachable!()
    }
    fn open(&self, _a0: Option<&Rc<dyn DBSegmentInterface>>, _a1: &PersistResourceKey) -> bool {
        unreachable!()
    }
    fn close(&self) -> bool {
        unreachable!()
    }
    fn is_open(&self) -> bool {
        unreachable!()
    }
    fn get_record(&self) -> Option<Rc<dyn PersistDBSerialRecord>> {
        unreachable!()
    }
    fn get_segment(&self) -> Option<Rc<dyn DBSegmentInterface>> {
        unreachable!()
    }
    /// The `ReadSerializable` diverted by the driver: a u32; 0 is null, otherwise the object of the id.
    fn read_gz_serializable(&self, out_serializable: &mut Option<Rc<dyn Serializable>>, _add_ref: bool) -> bool {
        *out_serializable = None;
        let mut id = 0u32;
        if !IStream::get_uint32(self, &mut id) {
            return false;
        }
        *out_serializable = (id != 0).then(|| make_obj(id));
        true
    }
    fn read_res_key(&self, _a0: &mut PersistResourceKey) -> bool {
        unreachable!()
    }
    fn read_variant(&self, _a0: &dyn VariantInterface) -> bool {
        unreachable!()
    }
}
struct Os {
    me: Weak<Os>,
    buf: RefCell<Vec<u8>>,
}
impl Object for Os {
    fn by_id(self: std::rc::Rc<Self>, iid: u32) -> Option<framework::DynObj> {
        let me = std::rc::Rc::clone(&self);
        match iid {
            IID_DB_SEGMENT_O_STREAM => Some(framework::answer!(dyn DBSegmentOStreamInterface, me)),
            _ => None,
        }
    }
}
impl OStream for Os {
    /// This stream seen as a segment stream, through the self handle.
    fn as_db_segment_o_stream(&self) -> Option<std::rc::Rc<dyn DBSegmentOStreamInterface>> {
        self.me.upgrade().map(|me| me as std::rc::Rc<dyn DBSegmentOStreamInterface>)
    }
    fn flush(&self) {}
    fn set_sint8(&self, byte: i8) -> bool {
        self.buf.borrow_mut().extend_from_slice(&byte.to_le_bytes());
        true
    }
    fn set_uint8(&self, byte: u8) -> bool {
        self.buf.borrow_mut().extend_from_slice(&byte.to_le_bytes());
        true
    }
    fn set_sint16(&self, short: i16) -> bool {
        self.buf.borrow_mut().extend_from_slice(&short.to_le_bytes());
        true
    }
    fn set_uint16(&self, word: u16) -> bool {
        self.buf.borrow_mut().extend_from_slice(&word.to_le_bytes());
        true
    }
    fn set_sint32(&self, int: i32) -> bool {
        self.buf.borrow_mut().extend_from_slice(&int.to_le_bytes());
        true
    }
    fn set_uint32(&self, dword: u32) -> bool {
        self.buf.borrow_mut().extend_from_slice(&dword.to_le_bytes());
        true
    }
    fn set_sint64(&self, sint64_value: i64) -> bool {
        self.buf.borrow_mut().extend_from_slice(&sint64_value.to_le_bytes());
        true
    }
    fn set_uint64(&self, uint64_value: u64) -> bool {
        self.buf.borrow_mut().extend_from_slice(&uint64_value.to_le_bytes());
        true
    }
    fn set_float32(&self, float32_value: f32) -> bool {
        self.buf.borrow_mut().extend_from_slice(&float32_value.to_le_bytes());
        true
    }
    fn set_float64(&self, float64_value: f64) -> bool {
        self.buf.borrow_mut().extend_from_slice(&float64_value.to_le_bytes());
        true
    }
    fn set_rz_char_str(&self, _: &std::ffi::CStr) -> u32 {
        unreachable!()
    }
    fn set_gz_str(&self, _a0: &EngineString) -> bool {
        unreachable!()
    }
    fn set_gz_serializable(&self, _a0: &dyn Serializable) -> bool {
        unreachable!()
    }
    fn set_void(&self, _: &[u8]) -> bool {
        unreachable!()
    }
    fn get_error(&self) -> bool {
        false
    }
    fn set_user_data(&self, _a0: Option<&Rc<dyn VariantInterface>>) {
        unreachable!()
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        unreachable!()
    }
}
impl DBSegmentOStreamInterface for Os {
    fn flush(&self) {}
    fn set_sint8(&self, sint8_value: i8) -> bool {
        OStream::set_sint8(self, sint8_value)
    }
    fn set_uint8(&self, uint8_value: u8) -> bool {
        OStream::set_uint8(self, uint8_value)
    }
    fn set_sint16(&self, sint16_value: i16) -> bool {
        OStream::set_sint16(self, sint16_value)
    }
    fn set_uint16(&self, uint16_value: u16) -> bool {
        OStream::set_uint16(self, uint16_value)
    }
    fn set_sint32(&self, sint32_value: i32) -> bool {
        OStream::set_sint32(self, sint32_value)
    }
    fn set_uint32(&self, uint32_value: u32) -> bool {
        OStream::set_uint32(self, uint32_value)
    }
    fn set_sint64(&self, sint64_value: i64) -> bool {
        OStream::set_sint64(self, sint64_value)
    }
    fn set_uint64(&self, uint64_value: u64) -> bool {
        OStream::set_uint64(self, uint64_value)
    }
    fn set_float32(&self, float32_value: f32) -> bool {
        OStream::set_float32(self, float32_value)
    }
    fn set_float64(&self, float64_value: f64) -> bool {
        OStream::set_float64(self, float64_value)
    }
    fn set_rz_char_str(&self, _a0: &str) -> bool {
        unreachable!()
    }
    fn set_gz_str(&self, _a0: &EngineString) -> bool {
        unreachable!()
    }
    fn set_gz_serializable(&self, _a0: &dyn Serializable) -> bool {
        unreachable!()
    }
    fn set_void(&self, _a0: &[u8]) -> bool {
        unreachable!()
    }
    fn get_error(&self) -> bool {
        false
    }
    fn set_user_data(&self, _a0: Option<&Rc<dyn VariantInterface>>) {
        unreachable!()
    }
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        unreachable!()
    }
    fn open(&self, _a0: Option<&Rc<dyn DBSegmentInterface>>, _a1: &PersistResourceKey, _a2: bool) -> bool {
        unreachable!()
    }
    fn close(&self) -> bool {
        unreachable!()
    }
    fn is_open(&self) -> bool {
        unreachable!()
    }
    fn get_record(&self) -> Option<Rc<dyn PersistDBSerialRecord>> {
        unreachable!()
    }
    fn get_segment(&self) -> Option<Rc<dyn DBSegmentInterface>> {
        unreachable!()
    }
    /// Unlike the original game, this does not go through the driver: it writes the object's id (0
    /// for null).
    fn write_gz_serializable(&self, serializable: Option<&Rc<dyn Serializable>>) -> bool {
        OStream::set_uint32(self, id_of(serializable))
    }
    fn write_res_key(&self, _a0: &PersistResourceKey) -> bool {
        unreachable!()
    }
    fn write_variant(&self, _a0: &dyn VariantInterface) -> bool {
        unreachable!()
    }
}

pub(super) fn write_bytes(s: &TrafficSimulator) -> Vec<u8> {
    let os = Rc::new_cyclic(|me| Os { me: me.clone(), buf: RefCell::new(Vec::new()) });
    assert!(s.write_to(&*os));
    os.buf.take()
}

/// Version below 19 (`cmpl $0x13`): false after reading only the u16.
#[test]
fn old_version_is_rejected() {
    let is = Is::new(vec![18, 0, 1, 2, 3, 4]);
    assert!(!TrafficSimulator::new().read_from(&*is));
    assert_eq!(is.pos.get(), 2);
}

/// Containers with no defined order are compared by content, sorted by key. The iteration order after Read is the standard library's own, not the order the written data had.
pub(super) fn canon(s: &TrafficSimulator) -> String {
    let mut d: Vec<String> = s.edge_densities.borrow().iter().map(|(k, v)| format!("{k} {v:?}")).collect();
    let mut t: Vec<String> = s
        .transit_switches
        .borrow()
        .iter()
        .map(|(k, v)| {
            format!(
                "{k} {} {:x} {} {} {} {} {} {:x} {} {:?} {} {}",
                v.occupant.is_some(),
                v.traffic_load_bits,
                v.entry_cost_factor,
                v.capacity,
                v.exit_cell_valid,
                v.exit_cell_x,
                v.exit_cell_z,
                v.last_load_bits,
                v.congestion.0,
                v.rules,
                v.value_3c,
                v.flag_40
            )
        })
        .collect();
    let mut a: Vec<u32> = s.road_potholes.borrow().iter().copied().collect();
    let mut b: Vec<u32> = s.rail_fixed.borrow().iter().copied().collect();
    let mut n: Vec<String> = s.tunnels.borrow().iter().map(|(k, v)| format!("{k} {v:?}")).collect();
    d.sort();
    t.sort();
    a.sort_unstable();
    b.sort_unstable();
    n.sort();
    format!("{d:?}\n{t:?}\n{a:?}\n{b:?}\n{n:?}")
}

/// Reads a version 0x29 stream written by Write and checks that it yields the same content.
/// The containers are compared without regard to order, using [`canon`]; the rest is compared byte by byte, with those
/// containers emptied on both sides.
/// Write does not store the `TransitSwitch` masks (rule 7/6 with the `base` value: 0x08|0x40 and the OR of 7; rule 3:
/// 0x02), the ferry maps, or the counter of type 1.
#[test]
fn read_inverts_write() {
    let a = TrafficSimulator::new();
    *a.scanning_iterator.borrow_mut() = Some(Box::new(ScanningIterator {
        byte_0: 1,
        value_4: 2,
        value_8: 3,
        value_c: 4,
        rect: IntRect { left: 5, top: 6, right: 7, bottom: 8 },
    }));
    *a.boundary_iterator.borrow_mut() = Some(Box::new(BoundaryIterator {
        state: 1,
        byte_1: 2,
        cur_x: 3,
        cur_z: 4,
        step: 5,
        rect: IntRect { left: -1, top: -2, right: 9, bottom: 10 },
    }));
    *a.commute_bits_grid.borrow_mut() = vec![vec![1, 2, 3], vec![4, 5, 6]];
    for k in [7u32, 3, 300, 41] {
        let mut d = TrafficEdgeDensity::default();
        d.grid[1][2] = k.trunc::<u16>();
        d.total = 9;
        d.grid_22[3][3] = 0xfffe;
        a.edge_densities.borrow_mut().insert(k, d);
        let mut t = TransitSwitch {
            traffic_load_bits: 0x3f80_0000,
            entry_cost_factor: 2.5,
            exit_cell_valid: 1,
            exit_cell_x: 3,
            exit_cell_z: 4,
            last_load_bits: 7,
            congestion: Percentage(0.5),
            value_3c: 1.25,
            flag_40: true,
            ..Default::default()
        };
        t.rules = vec![
            TransitSwitchRule { is_special: 1, edges: [1, 0, 1, 0], source_network: 6, dest_network: 7 },
            TransitSwitchRule { is_special: 0, edges: [0; 4], source_network: 1, dest_network: 3 },
        ];
        a.transit_switches.borrow_mut().insert(k, t);
        a.road_potholes.borrow_mut().insert(k);
        a.rail_fixed.borrow_mut().insert(k + 1);
        a.tunnels.borrow_mut().insert(
            k,
            TunnelInfo {
                other_x: 1,
                other_z: 2,
                travel_type_mask: 3,
                travel_costs: [k.to_f32_lossy(); 9],
                network_type: 4,
            },
        );
    }
    a.traffic_stats.borrow_mut().network_rows[5].worst_cell_x = -3;
    a.work_stats.borrow_mut().station_stats[11].mean_utilization = Percentage(0.25);
    a.traffic_stats.borrow_mut().value_23c = 1.5;
    a.put_trip_counter(4, 1);
    a.put_trip_counter(23, 77);
    a.put_route_cost_sum(1e300);
    a.put_passenger_count(u64::MAX - 5);
    a.values_ad4.borrow_mut()[2][8] = 99;
    a.mode_stats_590.borrow_mut()[8] = 5;
    a.ferry_terminals.borrow_mut().push(FerryTerminal {
        end_cells: [1, 2, 3, 4],
        water_x: 5,
        water_z: 6,
        ferry_type: 1,
        transit_networks: 0x1234,
        use_count_prev: 7,
        use_count_cur: 8,
        lot_x: 9,
        lot_z: 10,
        terminal_links: vec![FerryTerminalLink {
            other_key: 1,
            other_exit_x: -2,
            other_exit_z: 3,
            length: 0.5,
            route: vec![1, 2],
            use_forward_prev: 4,
            use_forward_cur: 5,
            use_back_prev: 6,
            use_back_cur: 7,
        }],
        neighbor_links: vec![FerryNeighborLink {
            conn_x: 1,
            conn_z: 2,
            edge_x: 3,
            edge_z: 4,
            length: 0.75,
            route_forward: vec![9],
            route_back: vec![8, 7],
            use_forward_prev: 1,
            use_forward_cur: 2,
            use_back_prev: 3,
            use_back_cur: 4,
        }],
        ..Default::default()
    });
    let bytes = write_bytes(&a);
    let b = TrafficSimulator::new();
    let is = Is::new(bytes.clone());
    assert!(b.read_from(&*is));
    assert_eq!(is.pos.get(), bytes.len());
    assert_eq!(canon(&b), canon(&a));
    let t = b.transit_switches.borrow().get(&3).unwrap().clone();
    assert_eq!((t.rule_bits, t.common_networks_mask), (0x4a, 7));
    assert_eq!(b.ferry_by_first_end.borrow().get(&0x0102).copied(), Some(0));
    assert_eq!(b.ferry_by_second_end.borrow().get(&0x0304).copied(), Some(0));
    assert_eq!((b.ferry_terminal_count_type0(), b.ferry_terminal_count_type1()), (0, 1));
    assert_eq!(b.old_transit_switch_version_read(), 0);
    for s in [&a, &b] {
        s.edge_densities.borrow_mut().clear();
        s.transit_switches.borrow_mut().clear();
        s.road_potholes.borrow_mut().clear();
        s.rail_fixed.borrow_mut().clear();
        s.tunnels.borrow_mut().clear();
    }
    assert_eq!(write_bytes(&b), write_bytes(&a));
}

/// A version 0x29 record ending in one ferry terminal with one terminal link and one neighbor link, all routes empty.
fn ferry_record() -> Vec<u8> {
    let a = TrafficSimulator::new();
    *a.scanning_iterator.borrow_mut() = Some(Box::new(ScanningIterator::default()));
    *a.boundary_iterator.borrow_mut() = Some(Box::new(BoundaryIterator::default()));
    *a.commute_bits_grid.borrow_mut() = vec![vec![1, 2, 3], vec![4, 5, 6]];
    a.ferry_terminals.borrow_mut().push(FerryTerminal {
        terminal_links: vec![FerryTerminalLink::default()],
        neighbor_links: vec![FerryNeighborLink::default()],
        ..Default::default()
    });
    write_bytes(&a)
}

/// Reads [`ferry_record`] with the vector count `from_end` bytes before its end replaced by one no vector may have.
fn read_with_bad_route_count(from_end: usize) -> bool {
    let mut rec = ferry_record();
    let at = rec.len() - from_end;
    assert_eq!(rec[at..at + 4], [0; 4], "an empty route's count");
    rec[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    TrafficSimulator::new().read_from(&*Is::new(rec))
}

/// Behaviour: the unchanged ferry record loads. Why: it is what the writer produces.
#[test]
fn ferry_record_loads() {
    assert!(TrafficSimulator::new().read_from(&*Is::new(ferry_record())));
}

/// Behaviour: a terminal link whose route cannot be read fails the load. Why: the original writes a count and that many bytes, so a refused count is a broken record.
#[test]
fn bad_terminal_link_route_fails_the_load() {
    assert!(!read_with_bad_route_count(44));
}

/// Behaviour: a neighbor link whose forward route cannot be read fails the load. Why: as for the terminal link.
#[test]
fn bad_neighbor_link_forward_route_fails_the_load() {
    assert!(!read_with_bad_route_count(16));
}

/// Behaviour: a neighbor link whose back route cannot be read fails the load. Why: as for the terminal link.
#[test]
fn bad_neighbor_link_back_route_fails_the_load() {
    assert!(!read_with_bad_route_count(12));
}

/// A version 0x29 record of a simulator with empty iterators and a 2 x 3 commute grid, after `fill`.
fn record_with(fill: impl FnOnce(&TrafficSimulator)) -> Vec<u8> {
    let a = TrafficSimulator::new();
    *a.scanning_iterator.borrow_mut() = Some(Box::new(ScanningIterator::default()));
    *a.boundary_iterator.borrow_mut() = Some(Box::new(BoundaryIterator::default()));
    *a.commute_bits_grid.borrow_mut() = vec![vec![1, 2, 3], vec![4, 5, 6]];
    fill(&a);
    write_bytes(&a)
}

/// Reads `rec` cut right after the 32-bit count at `at`, with that count replaced by `count`; the read must fail.
fn read_cut_after_count(mut rec: Vec<u8>, at: usize, count: u32) -> Rc<TrafficSimulator> {
    rec[at..at + 4].copy_from_slice(&count.to_le_bytes());
    rec.truncate(at + 4);
    let s = TrafficSimulator::new();
    assert!(!s.read_from(&*Is::new(rec)), "count {count} at {at}");
    s
}

/// Behaviour: a ferry terminal count past the limit or past the record fails the load and adds no terminal. Why: the original writes the number of terminals it holds; a count the record cannot supply is a broken record.
#[test]
fn ferry_terminal_count_past_the_record_adds_nothing() {
    for count in [1000, u32::MAX] {
        let rec = record_with(|_| ());
        let at = rec.len() - 4;
        assert_eq!(rec[at..], [0; 4], "the terminal count");
        assert!(read_cut_after_count(rec, at, count).ferry_terminals.borrow().is_empty());
    }
}

/// Behaviour: a ferry link count past the limit or past the record fails the load without keeping the half-read terminal. Why: as for the terminal count.
#[test]
fn ferry_link_count_past_the_record_adds_nothing() {
    // The record ends with the terminal link count and the neighbor link count.
    for from_end in [8, 4] {
        for count in [1000, u32::MAX] {
            let rec = record_with(|a| a.ferry_terminals.borrow_mut().push(FerryTerminal::default()));
            let at = rec.len() - from_end;
            assert_eq!(rec[at..at + 4], [0; 4], "an empty link list's count");
            assert!(read_cut_after_count(rec, at, count).ferry_terminals.borrow().is_empty());
        }
    }
}

/// Behaviour: a commute grid size past the limit or past the record fails the load without sizing the grid from it. Why: as for the terminal count.
#[test]
fn commute_grid_size_past_the_record_is_not_allocated() {
    // Version, four header counts, six null grids; then the row count and the row length.
    const ROWS: usize = 2 + 16 + 24;
    for (at, was) in [(ROWS, 2u32), (ROWS + 4, 3)] {
        let rec = record_with(|_| ());
        assert_eq!(rec[at..at + 4], was.to_le_bytes(), "the grid size");
        let s = read_cut_after_count(rec, at, 1_000_000);
        let grid = s.commute_bits_grid.borrow();
        let cells: usize = grid.iter().map(Vec::len).sum();
        assert!(grid.len() <= 1 && cells <= 1, "{} rows, {cells} cells", grid.len());
    }
}

/// Behaviour: a transit switch rule count past the limit or past the record fails the load and adds no switch. Why: as for the terminal count.
#[test]
fn transit_switch_rule_count_past_the_record_adds_nothing() {
    let with_rules = |n: usize| {
        record_with(|a| {
            let t = TransitSwitch { rules: vec![TransitSwitchRule::default(); n], ..Default::default() };
            a.transit_switches.borrow_mut().insert(1, t);
        })
    };
    for count in [1000, 1_000_000] {
        let rec = with_rules(0);
        let at = rec.iter().zip(with_rules(1).iter()).position(|(a, b)| a != b).expect("the rule count differs");
        assert!(read_cut_after_count(rec, at, count).transit_switches.borrow().is_empty());
    }
}

/// The position of the 32-bit count of the list `add_one` adds an entry to, in [`record_with`]'s record.
fn count_position(add_one: impl FnOnce(&TrafficSimulator)) -> usize {
    record_with(|_| ()).iter().zip(record_with(add_one).iter()).position(|(a, b)| a != b).expect("the count differs")
}

/// Reads an empty record cut right after the count of the list `add_one` adds to, with that count replaced by one the
/// record cannot supply. The smaller count comes first so that a reader running the whole count fails quickly.
fn each_count_past_the_record(add_one: impl Fn(&TrafficSimulator), check: impl Fn(&TrafficSimulator)) {
    let at = count_position(&add_one);
    for count in [1000, u32::MAX] {
        let rec = record_with(|_| ());
        assert_eq!(rec[at..at + 4], [0; 4], "an empty list's count");
        check(&read_cut_after_count(rec, at, count));
    }
}

/// Behaviour: an edge density count past the record fails the load at the first entry it cannot supply and adds none. Why: the original writes the number of entries it holds; a count the record cannot supply is a broken record.
#[test]
fn edge_density_count_past_the_record_adds_nothing() {
    each_count_past_the_record(
        |a| {
            a.edge_densities.borrow_mut().insert(1, TrafficEdgeDensity::default());
        },
        |s| assert!(s.edge_densities.borrow().iter().next().is_none()),
    );
}

/// Behaviour: a pothole or rail hole set count past the record fails the load and adds nothing to the set. Why: as for the edge densities.
#[test]
fn pothole_and_rail_hole_counts_past_the_record_add_nothing() {
    type Set = fn(&TrafficSimulator) -> &RefCell<UnorderedSet<u32>>;
    let sets: [Set; 4] = [|s| &s.road_potholes, |s| &s.road_fixed_potholes, |s| &s.rail_holes, |s| &s.rail_fixed];
    for set in sets {
        each_count_past_the_record(
            |a| {
                set(a).borrow_mut().insert(1);
            },
            |s| assert!(set(s).borrow().iter().next().is_none()),
        );
    }
}

/// Behaviour: a transit switch count past the record fails the load and adds no switch. Why: as for the edge densities.
#[test]
fn transit_switch_count_past_the_record_adds_nothing() {
    each_count_past_the_record(
        |a| {
            a.transit_switches.borrow_mut().insert(1, TransitSwitch::default());
        },
        |s| assert!(s.transit_switches.borrow().iter().next().is_none()),
    );
}

/// Behaviour: a tunnel count past the record fails the load and adds no tunnel. Why: as for the edge densities.
#[test]
fn tunnel_count_past_the_record_adds_nothing() {
    each_count_past_the_record(
        |a| {
            a.tunnels.borrow_mut().insert(1, TunnelInfo::default());
        },
        |s| assert!(s.tunnels.borrow().iter().next().is_none()),
    );
}

/// Behaviour: a neighbor pool property holder count past the record fails the load and adds no holder. Why: as for the edge densities.
#[test]
fn property_holder_count_past_the_record_adds_nothing() {
    each_count_past_the_record(
        |a| {
            a.neighbor_pool_holders.borrow_mut().insert(1, ::av_lib::property::PropertyHolder::new().into_rc());
        },
        |s| assert!(s.neighbor_pool_holders.borrow().is_empty()),
    );
}

/// Behaviour: a traffic grid the record cannot supply, or a null one, fails the load. Why: the original writes only the grids it holds and falls over on a null one.
#[test]
fn null_traffic_grid_fails_the_load() {
    // Version, four header counts, six null grids, the commute grid's two sizes and its six cells; then the count.
    const AT: usize = 2 + 16 + 24 + 8 + 6;
    let rec = record_with(|_| ());
    assert_eq!(rec[AT..AT + 4], [0; 4], "the traffic grid count");
    for count in [1, u32::MAX] {
        read_cut_after_count(rec.clone(), AT, count);
    }
    let mut null_grid = rec;
    null_grid[AT] = 1;
    null_grid.splice(AT + 4..AT + 4, [0; 4]);
    assert!(!TrafficSimulator::new().read_from(&*Is::new(null_grid)));
}

/// Behaviour: the discarded byte list of a transit switch (versions up to 28), cut short, fails the load and adds no switch. Why: as for the edge densities.
#[test]
fn old_transit_switch_byte_list_past_the_record_adds_nothing() {
    let at = count_position(|a| {
        a.transit_switches.borrow_mut().insert(1, TransitSwitch::default());
    });
    for count in [1000, u32::MAX] {
        let mut rec = record_with(|_| ());
        rec.truncate(at);
        // Version 28 has the same layout up to here, without the second header count.
        rec[..2].copy_from_slice(&28u16.to_le_bytes());
        rec.drain(6..10);
        // One switch: key, null occupant, three floats, then the byte list's count.
        for word in [1, 1, 0, 0, 0, 0, count] {
            rec.extend_from_slice(&u32::to_le_bytes(word));
        }
        let s = TrafficSimulator::new();
        assert!(!s.read_from(&*Is::new(rec)), "count {count}");
        assert!(s.transit_switches.borrow().iter().next().is_none(), "count {count}");
    }
}

/// Reads a record made of `version`, the header counts the version stores, and zeros (empty lists, null objects).
fn read_zero_record(version: u16, header: &[i32]) -> bool {
    let mut rec = version.to_le_bytes().to_vec();
    for n in header {
        rec.extend_from_slice(&n.to_le_bytes());
    }
    rec.resize(rec.len() + 8192, 0);
    TrafficSimulator::new().read_from(&*Is::new(rec))
}

/// Behaviour: header counts at their array sizes load, in version 41 and below version 35 (no extra count there). Why:
/// version 41 counts are the ones the writer stores; the old type table has 8 entries.
#[test]
fn header_counts_at_their_array_sizes_load() {
    assert!(read_zero_record(41, &[13, 1, 13, 9]));
    assert!(read_zero_record(34, &[13, 8, 9]));
}

/// Behaviour: a stats count past the 13 network counts fails the load. Why: the original writes 13; a larger count is a
/// broken record.
#[test]
fn stats_count_past_the_array_fails_the_load() {
    for n in [14, i32::MAX] {
        assert!(!read_zero_record(41, &[n, 1, 13, 9]), "{n}");
    }
}

/// Behaviour: an extra stats count past the single bridge row fails the load. Why: the original writes 1.
#[test]
fn extra_stats_count_past_the_array_fails_the_load() {
    for n in [2, i32::MAX] {
        assert!(!read_zero_record(41, &[13, n, 13, 9]), "{n}");
    }
}

/// Behaviour: below version 35 an old stats count past the type conversion table fails the load. Why: each counted row
/// is converted through that table of 8.
#[test]
fn old_stats_count_past_the_table_fails_the_load() {
    for n in [9, i32::MAX] {
        assert!(!read_zero_record(34, &[13, n, 9]), "{n}");
    }
}

/// Behaviour: a column count past the 9 cost columns, or negative, fails the load. Why: the original writes 9.
#[test]
fn column_count_outside_the_array_fails_the_load() {
    for n in [10, i32::MAX, -1] {
        assert!(!read_zero_record(41, &[13, 1, 13, n]), "{n}");
    }
}

/// Reads [`record_with`]'s empty record with the 32-bit count before the field `mark` changes, which must be `was`,
/// replaced by `count`.
fn read_with_count_before(mark: impl FnOnce(&TrafficSimulator), was: u32, count: u32) -> bool {
    let at = count_position(mark) - 4;
    let mut rec = record_with(|_| ());
    assert_eq!(rec[at..at + 4], was.to_le_bytes(), "the stored count");
    rec[at..at + 4].copy_from_slice(&count.to_le_bytes());
    TrafficSimulator::new().read_from(&*Is::new(rec))
}

/// Behaviour: a station count past the 12 station entries fails the load. Why: the original writes 12.
#[test]
fn station_count_past_the_array_fails_the_load() {
    for count in [13, i32::MAX.cast_unsigned()] {
        let mark = |a: &TrafficSimulator| a.traffic_stats.borrow_mut().station_stats[0].station_count = 1;
        assert!(!read_with_count_before(mark, 12, count), "{count}");
    }
}

/// Behaviour: a commute count past the 4 commute counters fails the load. Why: the original writes 4.
#[test]
fn commute_count_past_the_array_fails_the_load() {
    for count in [5, u32::MAX] {
        assert!(!read_with_count_before(|a| a.put_commute_count_0(1), 4, count), "{count}");
    }
}

/// Density for version 19 rounds according to the current rounding mode (round-to-even). Negative values, which wrap to large unsigned values, and values of 65535 or more saturate to 0xffff.
#[test]
fn density_rounding() {
    assert_eq!(density_from_f32(2.5), 2);
    assert_eq!(density_from_f32(3.5), 4);
    assert_eq!(density_from_f32(65534.4), 65534);
    assert_eq!(density_from_f32(65535.0), 0xffff);
    assert_eq!(density_from_f32(-1.0), 0xffff);
}
