use super::*;
use ::av_sim::neighbors_simulator::{NeighborConnection, NeighborDeal};
use av_iface::prelude::ctx;
thread_local!(static CLOSES: Cell<u32> = const { Cell::new(0) });

/// Little-endian bytes, as the segment stream writes them (`Str`: u32 length + bytes).
#[derive(Default)]
struct MemO(RefCell<Vec<u8>>);
impl MemO {
    fn put(&self, b: &[u8]) -> bool {
        self.0.borrow_mut().extend_from_slice(b);
        true
    }
}
impl Object for MemO {}
impl OStream for MemO {
    fn flush(&self) {}
    fn set_sint8(&self, v: i8) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_uint8(&self, v: u8) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_sint16(&self, v: i16) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_uint16(&self, v: u16) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_sint32(&self, v: i32) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_uint32(&self, v: u32) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_sint64(&self, v: i64) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_uint64(&self, v: u64) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_float32(&self, v: f32) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_float64(&self, v: f64) -> bool {
        self.put(&v.to_le_bytes())
    }
    fn set_rz_char_str(&self, _: &std::ffi::CStr) -> u32 {
        unreachable!()
    }
    fn set_gz_str(&self, s: &EngineString) -> bool {
        self.set_uint32(s.as_str().len().trunc::<u32>());
        self.put(s.as_str().as_bytes())
    }
    fn set_gz_serializable(&self, o: &dyn Serializable) -> bool {
        o.write(self)
    }
    fn set_void(&self, _: &[u8]) -> bool {
        unreachable!()
    }
    fn get_error(&self) -> bool {
        false
    }
    fn set_user_data(&self, _: Option<&Rc<dyn VariantInterface>>) {}
    fn get_user_data(&self) -> Option<Rc<dyn VariantInterface>> {
        None
    }
}

pub(super) fn sample(f260: u8) -> Rc<RegionalCity> {
    let c = RegionalCity::new();
    {
        let mut d = c.data.borrow_mut();
        d.tile_x = 3;
        d.tile_y = 5;
        d.size_x = 2;
        d.size_y = 4;
        d.population = 1234;
        d.commercial_jobs = 55;
        d.industrial_jobs = 66;
        d.workforce_percentage = 0.75;
        d.mayor_rating = -7;
        d.difficulty_level = 3;
        d.connections_pending_repair = true;
        d.city_serial_number = 0xdead_beef;
        d.original_language = 8;
        d.original_country = 12;
        d.last_language = 16;
        d.last_country = 20;
        d.birth_date = 730_000;
        d.established = f260;
        d.strings = ["City", "s160", "Mayor", "s1b0", "Util", "Desc", "s200"]
            .iter()
            .map(std::string::ToString::to_string)
            .collect();
        d.world_position_x = 1.5;
        d.world_position_z = 2.5;
        d.world_base_elevation = 250.0;
        d.tutorial_guid = 1;
        d.population_by_type.insert(0x1010, 100);
        d.extrapolated_population.insert(0x2020, 200);
        d.potential_population.insert(0x3030, 300);
        d.tax_rates[0] = 9.0;
        d.tax_rates[11] = 11.0;
        d.connection_changes.push(ConnectionChange { conn_type: 4, x: -1, z: 9, flag: true });
        d.budget = 1e6;
        d.income = -250.5;
        d.commodities.insert(
            1,
            CommodityStats { produced: 1.0, demanded: 2.0, exported: 3.0, imported: 4.0, cost_per_unit: 5.0 },
        );
        d.points_of_interest.insert(
            RegionalCity_PointOfInterestType::SEAPORT,
            vec![RegionalCity_PointOfInterest { x: 1.0, y: 2.0, z: 3.0 }],
        );
    }
    let conn = NeighborConnection::new();
    conn.type_.set(7);
    c.connections.borrow_mut().push(conn as Rc<dyn NeighborConnectionInterface>);
    let d1 = NeighborDeal::new();
    d1.type_.set(0x4773_ffe0);
    c.deals.borrow_mut().push(d1 as Rc<dyn NeighborDealInterface>);
    let d2 = NeighborDeal::new();
    d2.type_.set(0x4773_ffe3);
    c.local_deals.borrow_mut().push(d2 as Rc<dyn NeighborDealInterface>);
    c
}

pub(crate) fn bytes_of(c: &RegionalCity) -> Vec<u8> {
    let o = MemO::default();
    assert!(c.write_impl(&o));
    o.0.into_inner()
}

/// Every field back; tutorialGUID 1 through `WhichToGUID`; both deal lists with
/// flag 128; the connection read into a new neighbor connection; difficulty taken
/// when its flag is set; no segment, so the names stay as read.
#[test]
fn read_round_trip() {
    let src = sample(1);
    let bytes = bytes_of(&src);
    let c = RegionalCity::new();
    assert!(c.read_stream(&BytesIStream::new(bytes.clone())));
    let d = c.data.borrow().clone();
    let mut want = src.data.borrow().clone();
    want.version = 13;
    want.tutorial_guid = -362975800;
    assert_eq!(d, want);
    let conns = c.connections.borrow();
    assert_eq!(conns.len(), 1);
    assert_eq!(conns[0].get_type(), 7);
    let deals = c.deals.borrow();
    assert_eq!(deals.iter().map(|d| d.get_type().cast_unsigned()).collect::<Vec<_>>(), [0x4773_ffe0, 0x4773_ffe3]);
    assert!(deals.iter().all(|d| d.get_flags() & 128 != 0));
    assert!(c.local_deals.borrow().is_empty());
    // The record bytes of a .sc4 carry a u16 ahead of the version.
    let mut rec = vec![1, 0];
    rec.extend_from_slice(&bytes);
    let e = RegionalCity::new();
    assert!(e.read(&rec));
    assert_eq!(e.data.borrow().population, 1234);
    assert!(!e.read(&[1]));
}

/// Version over 13 and every count over its limit stop the read with false; a short stream
/// is false through `GetError`.
#[test]
fn read_rejects_bad_counts() {
    let bytes = bytes_of(&sample(1));
    let c = RegionalCity::new();
    assert!(!c.read_stream(&BytesIStream::new(14u16.to_le_bytes().to_vec())));
    assert!(!c.read_stream(&BytesIStream::new(bytes[..bytes.len() - 1].to_vec())));
    // The population count sits after the head: patch it to 0x20000001.
    let head =
        2 + 7 * 4 + 4 + 1 + 1 + 1 + 4 + 4 * 4 + 4 + 1 + [4, 4, 5, 4, 4, 4, 4].iter().sum::<usize>() + 7 * 4 + 3 * 4 + 4;
    let mut b = bytes.clone();
    b[head..head + 4].copy_from_slice(&0x2000_0001u32.to_le_bytes());
    assert!(!c.read_stream(&BytesIStream::new(b)));
    // The tax-rate count (after the three one-entry maps) at 13.
    let tax = head + 3 * 12;
    let mut b = bytes.clone();
    assert_eq!(u32::from_le_bytes(b[tax..tax + 4].try_into().unwrap()), 12);
    b[tax..tax + 4].copy_from_slice(&13u32.to_le_bytes());
    assert!(!c.read_stream(&BytesIStream::new(b)));
}

/// Version 10 scales that value by 0.01, version < 10 gives 0.5; version < 13 has no
/// difficulty byte (2), and with the difficulty flag == 0 it is not stored and the city
/// name is a looked-up default string; without POIs below version 12.
#[test]
fn read_old_versions_and_unfounded_name() {
    struct Env;
    impl ::av_lib::sl_string::SLStringEnv for Env {
        fn current_language(&self) -> u32 {
            0
        }
        fn get_ltext(&self, _rm: &Rc<dyn PersistResourceManagerInterface>, k: &PersistResourceKey) -> Option<String> {
            (k.group_id == 0x6a23_1eaa && k.instance_id == 0xaa73_8c4e).then(|| "New City".to_string())
        }
    }
    ctx().set_sl_string_env(Some(Rc::new(Env)));
    ctx().set_rm(Some(Rc::new(sl::FnResourceManager::default()) as Rc<dyn PersistResourceManagerInterface>));
    let bytes = bytes_of(&sample(0));
    // Version 13 layout to version 10/9: drop the difficulty byte (after mayorRating at 34)
    // and, below 12, the POI tail (u32 count 1, type, n 1, 3 floats = 24 bytes).
    let mk = |v: u16, f3c: bool| {
        let mut b = bytes.clone();
        b[0..2].copy_from_slice(&v.to_le_bytes());
        b.remove(2 + 7 * 4 + 4 + 1);
        if !f3c {
            b.drain(2 + 7 * 4..2 + 7 * 4 + 4);
        }
        b.truncate(b.len() - 24);
        b
    };
    let c = RegionalCity::new();
    assert!(c.read_stream(&BytesIStream::new(mk(10, true))));
    {
        let d = c.data.borrow();
        assert_eq!(d.workforce_percentage, 0.75f32 * 0.01f32);
        assert_eq!(d.difficulty_level, 0);
        assert_eq!(d.mayor_rating, -7);
        assert_eq!(d.strings[CITY_NAME], "New City");
        assert_eq!(d.strings[MAYOR_NAME], "Mayor");
        assert!(d.points_of_interest.is_empty());
    }
    let c = RegionalCity::new();
    assert!(c.read_stream(&BytesIStream::new(mk(9, false))));
    assert_eq!(c.data.borrow().workforce_percentage, 0.5);
    assert_eq!(c.data.borrow().population, 1234);
    ctx().set_sl_string_env(None);
    ctx().set_rm(None);
}
