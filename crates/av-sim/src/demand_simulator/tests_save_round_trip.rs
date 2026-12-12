//! Checks that the demand simulator's save record, read back into a fresh simulator, reproduces the same state (tracked as B0325). The round trip goes through the in-memory `RamSegment` facade, with objects keyed by CLSID so each demand is written and read by its own serializer. What a reload recomputes afterwards, such as restarting the census and resetting regional demands, is not covered by this test.
use super::*;
use ::av_lib::demand::CLSID_DEMAND;
use ::av_lib::demand::Demand;
use av_testkit::RamSegment;

const KEY: (u32, u32, u32) = (CLSID_DEMAND_SIMULATOR, 0, 1);

/// Lists every field a demand's save routine writes, in save order: the id, then the state fields, including the bool flag.
fn saved_fields(d: &Demand) -> Vec<u32> {
    let mut v = vec![d.id.get()];
    for f in [
        &d.supply_value,
        &d.demand_value,
        &d.new_supply,
        &d.new_demand,
        &d.accumulator_2c,
        &d.accumulator_30,
        &d.active_min,
        &d.active_max,
        &d.active_demand,
    ] {
        v.push(f.get().to_bits());
    }
    v.push(u32::from(d.flag_40.get()));
    v.push(d.economy_modifier.get().to_bits());
    v.push(d.tax_modifier.get().to_bits());
    v.push(d.percentage.borrow().0.to_bits());
    v
}

fn demand(id: u32, seed: f32) -> Rc<Demand> {
    let d = Demand::gzcom_create();
    d.id.set(id);
    // Fractions as the regional twins carry them before a save (B0325: 457.9599).
    let vals = [457.9599, 12_115.639, 0.25, -3.5, 7.75, 1e-3, -6000.0, 6000.0, -2907.0];
    for (f, v) in [
        &d.supply_value,
        &d.demand_value,
        &d.new_supply,
        &d.new_demand,
        &d.accumulator_2c,
        &d.accumulator_30,
        &d.active_min,
        &d.active_max,
        &d.active_demand,
    ]
    .into_iter()
    .zip(vals)
    {
        f.set(v + seed);
    }
    d.flag_40.set(0);
    d.economy_modifier.set(0.125 + seed);
    d.tax_modifier.set(-0.5 + seed);
    *d.percentage.borrow_mut() = Percentage(0.33 + seed);
    d.region_use.set(2);
    d
}

type State = (Vec<u32>, Vec<(u32, Vec<u32>)>, Vec<(u32, u32)>);

fn state(t: &DemandSimulator) -> State {
    let f128 = t.economy_modifiers().iter().map(|f| f.to_bits()).collect();
    let demands = t
        .demands
        .borrow()
        .iter()
        .map(|(k, d)| {
            let any: &dyn Any = &**d;
            let d = any.downcast_ref::<Demand>().expect("a cSC4Demand read back");
            (*k, saved_fields(d))
        })
        .collect();
    let census = t.st.borrow().census.iter().map(|(k, v)| (*k, v.to_bits())).collect();
    (f128, demands, census)
}

fn segment() -> Rc<RamSegment> {
    let seg = RamSegment::new();
    seg.register_class(CLSID_DEMAND, || Demand::gzcom_create() as Rc<dyn Serializable>);
    seg
}

/// Behaviour: a Write followed by a Read gives back the four floats, every demand under its id with every field its save routine writes, and the census, bit for bit. Read also restores one per-demand field. The record starts with version 2 (u16) and the four floats and ends with the census; each demand's record has the original's field order. Why: a save and reload must keep the demand state, since B0325 was filed as save data corruption, and the layout is the one DemandSimulator::Write and Demand::Write produce, so an original save reads back the same.
#[test]
fn write_then_read_gives_the_same_demand_state() {
    let a = DemandSimulator::new();
    a.set_economy_modifiers([1.5, -2.25, 1e6, 0.1]);
    for (i, id) in [0x1000u32, 0x1001, 0x13121, 0x21000].into_iter().enumerate() {
        a.demands.borrow_mut().insert(id, demand(id, i.to_f32_lossy()) as Rc<dyn DemandInterface>);
    }
    DemandSimulator::zero_census_info(&mut a.st.borrow_mut().census);
    a.st.borrow_mut().census.insert(0x1011, 2927.5);
    a.st.borrow_mut().census.insert(0x3001, -0.75);

    let seg = segment();
    assert!(seg.write(&*a, KEY.0, KEY.1, KEY.2), "Write answers true without a stream error");
    let rec = seg.record(KEY.0, KEY.1, KEY.2).unwrap();
    assert_eq!(&rec[..2], &2u16.to_le_bytes(), "version 2 first");
    assert_eq!(&rec[2..6], &1.5f32.to_le_bytes(), "then +0x128");
    assert_eq!(&rec[18..22], &4u32.to_le_bytes(), "then the demand count");

    // The census closes the record as the original's Write lays it out: a u32 count, then each
    // (u32 id, f32 value) pair in ascending id order (std::map iteration).
    let census = a.st.borrow().census.clone();
    let mut tail = (u32::try_from(census.len()).unwrap()).to_le_bytes().to_vec();
    for (k, v) in census.iter() {
        tail.extend_from_slice(&k.to_le_bytes());
        tail.extend_from_slice(&v.to_le_bytes());
    }
    assert_eq!(&rec[rec.len() - tail.len()..], &tail[..], "the census closes the record");
    // Each demand's own record follows Demand::Write: version 2 (u16), the id, then f1c, f20,
    // f24, f28, f2c, f30, f38 (active minimum) before f34 (active maximum), f3c, the flag as one
    // byte, the economy and tax modifiers and the percentage.
    let mut demand_rec = 2u16.to_le_bytes().to_vec();
    demand_rec.extend_from_slice(&0x1000u32.to_le_bytes());
    for v in [457.9599f32, 12_115.639, 0.25, -3.5, 7.75, 1e-3, -6000.0, 6000.0, -2907.0] {
        demand_rec.extend_from_slice(&v.to_le_bytes());
    }
    demand_rec.push(0);
    for v in [0.125f32, -0.5, 0.33] {
        demand_rec.extend_from_slice(&v.to_le_bytes());
    }
    let objects: Vec<Vec<u8>> =
        seg.records().into_iter().filter(|(k, _)| k.1 == av_testkit::ram::OBJECT_GROUP).map(|(_, v)| v).collect();
    assert!(objects.contains(&demand_rec), "demand 0x1000 is written in the original's field order");

    let b = DemandSimulator::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2), "Read answers true");
    assert_eq!(b.loaded_from_save(), 1, "Read sets +0x18, so Init keeps what it read");
    assert_eq!(state(&b), state(&a), "the reloaded demand state equals the saved one");
    for d in b.demands.borrow().values() {
        let any: &dyn Any = &**d;
        let d = any.downcast_ref::<Demand>().unwrap();
        assert_eq!(d.values_loaded.get(), 1, "cSC4Demand::Read sets +0x10: its Init keeps the values");
        assert_eq!(d.region_use.get(), 0, "+0x50 is not saved: CreateDemandFromExemplar sets it again");
    }

    // Saved again, the reloaded simulator writes the same records.
    let seg2 = segment();
    assert!(seg2.write(&*b, KEY.0, KEY.1, KEY.2));
    assert_eq!(seg2.records(), seg.records(), "write, read, write: the same records");
}

/// Neighbours that report one connected city, both as the connected list and as the full list.
struct OneNeighbour(Rc<dyn RegionalCityInterface>);
impl Object for OneNeighbour {}
impl av_testkit::api::FakeNeighborsSimulatorInterface for OneNeighbour {
    fn get_connected_cities(&self, out: &mut Vec<Rc<dyn RegionalCityInterface>>, _include_unestablished: bool) {
        out.push(self.0.clone());
    }
    fn get_all_connected_cities(&self, out: &mut Vec<Rc<dyn RegionalCityInterface>>, _include_unestablished: bool) {
        out.push(self.0.clone());
    }
}

/// Behaviour: the regional twin 0x12000 of demand 0x2000 (region use 2) is saved and read back with its fraction
/// (14729.9062), and then the reset that Init runs after a load sets its demand plus new demand to the integer sum of
/// the neighbours' extrapolated populations (14729), so the fraction is gone after the next end of cycle. Why: the
/// original's Init calls ResetRegionalDemands(true) on every start, loaded or not, and the connected-city list it diffs
/// against is not saved; the extrapolated populations are integers (ExtrapolateGrowth truncates). The fraction the
/// twin carries before a save comes from the float shares that the census extrapolations add to the regional demands
/// between resets, so a save and reload drops it in the original too (B0651).
#[test]
fn reload_reset_puts_the_regional_twin_on_the_neighbours_integer_sum() {
    use ::av_networks::fakes::{FakeApplicationInterface, FakeRegionalCityInterface, Val};
    use av_iface::prelude::{Ctx, enter};
    use av_iface::{ApplicationInterface, NeighborsSimulatorInterface};
    let _guard = enter(Rc::new(Ctx::new()));

    let a = DemandSimulator::new();
    let local = demand(0x2000, 0.0);
    let twin = demand(0x1_2000, 0.0);
    twin.demand_value.set(14_729.906);
    twin.new_demand.set(0.0);
    a.demands.borrow_mut().insert(0x2000, local as Rc<dyn DemandInterface>);
    a.demands.borrow_mut().insert(0x1_2000, twin as Rc<dyn DemandInterface>);
    DemandSimulator::zero_census_info(&mut a.st.borrow_mut().census);

    let seg = segment();
    assert!(seg.write(&*a, KEY.0, KEY.1, KEY.2));
    let b = DemandSimulator::new();
    assert!(seg.read(&*b, KEY.0, KEY.1, KEY.2));
    let read_twin = |b: &DemandSimulator| {
        let d = b.demands.borrow().get(&0x1_2000).cloned().unwrap();
        (d.query_demand_value(), d.query_new_demand())
    };
    assert_eq!(read_twin(&b), (14_729.906, 0.0), "the save keeps the fraction as a float");

    // The region use is not saved; the exemplar sets it again before Init.
    for id in [0x2000u32, 0x1_2000] {
        b.demands.borrow().get(&id).unwrap().set_region_use(Demand_RegionUse(2));
    }
    let neighbour = FakeRegionalCityInterface::new("neighbour");
    neighbour.on("GetExtrapolatedPopulation", |c| {
        c.ret = Val::from(if c.int(0) == 0x2000 { 14_729i32 } else { 0 });
    });
    let own: Rc<dyn RegionalCityInterface> = FakeRegionalCityInterface::new("own");
    let app = FakeApplicationInterface::new("app");
    app.ret("GetRegionalCity", Val::obj(own));
    ctx().set_app(Some(app as Rc<dyn ApplicationInterface>));
    *b.neighbors_sim.borrow_mut() =
        Some(Rc::new(OneNeighbour(neighbour as Rc<dyn RegionalCityInterface>)) as Rc<dyn NeighborsSimulatorInterface>);

    b.reset_regional_demands(true);
    let (demand, new_demand) = read_twin(&b);
    assert_eq!(demand, 14_729.906, "the reset only feeds the accumulator");
    assert_eq!(demand + new_demand, 14_729.0, "demand plus new demand is the neighbours' integer sum");
}

/// Behaviour: the cap relief of each demand is left out of the save: with 300 on demand 0x4c10 and 50 on the I-HT cap
/// the save holds their supplies without the relief (2000 and 1000), the running supplies keep it (2300 and 1050),
/// and the save equals the one written with no relief at all. Why: the relief is never saved (`SetDemandCapRelief`),
/// so a save holds the original's supply whichever demand a mod relieved.
#[test]
fn every_demands_cap_relief_is_left_out_of_the_save() {
    let sim = |relief: bool| {
        let t = DemandSimulator::new();
        for (id, supply) in [(DEMAND_IHT_CAP, 1000.0), (0x4c10, 2000.0)] {
            let d = demand(id, 0.0);
            d.supply_value.set(supply);
            t.demands.borrow_mut().insert(id, d as Rc<dyn DemandInterface>);
        }
        DemandSimulator::zero_census_info(&mut t.st.borrow_mut().census);
        if relief {
            t.set_demand_cap_relief(0x4c10, 0x10, 300.0);
            t.set_demand_cap_relief(DEMAND_IHT_CAP, 0x10, 50.0);
        }
        t
    };
    let supply = |t: &DemandSimulator, id: u32| t.demands.borrow()[&id].query_supply_value();
    let relieved = sim(true);
    assert_eq!((supply(&relieved, DEMAND_IHT_CAP), supply(&relieved, 0x4c10)), (1050.0, 2300.0));
    let seg = segment();
    assert!(seg.write(&*relieved, KEY.0, KEY.1, KEY.2));
    assert_eq!((supply(&relieved, DEMAND_IHT_CAP), supply(&relieved, 0x4c10)), (1050.0, 2300.0), "still relieved");
    let plain = segment();
    assert!(plain.write(&*sim(false), KEY.0, KEY.1, KEY.2));
    assert_eq!(seg.records(), plain.records(), "the save holds no relief");
    let back = DemandSimulator::new();
    assert!(seg.read(&*back, KEY.0, KEY.1, KEY.2));
    assert_eq!((supply(&back, DEMAND_IHT_CAP), supply(&back, 0x4c10)), (1000.0, 2000.0));
}
