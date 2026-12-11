//! Tests for the demand index links (how demand and supply move between demand groups and how the demand caps are set) and for the tax and economy modifiers.
use super::*;
use ::av_lib::demand::Demand;
use ::av_networks::fakes::{FakeApplicationInterface, FakeNationInterface, Val};
use av_iface::prelude::{Ctx, ctx, enter};
use av_iface::{ApplicationInterface, DateInterface, HistoryWarehouseInterface, NationInterface, SimulatorInterface};
use av_testkit::api::{FakeHistoryWarehouseInterface, FakeOrdinanceSimulatorInterface, FakeSimulatorInterface};

/// A simulator holding demands with these ids, each wired to a message server (the end of a cycle posts a message).
fn sim_with(ids: &[u32]) -> (Rc<DemandSimulator>, Vec<Rc<Demand>>) {
    let t = DemandSimulator::new();
    let mut v = Vec::new();
    for &id in ids {
        let d = Demand::gzcom_create();
        DemandInterface::set_id(&*d, id);
        *d.message_server.borrow_mut() = Some(framework::message2::MessageServer2::new());
        let i: Rc<dyn DemandInterface> = d.clone();
        t.add_demand_to_simulator(Some(i));
        v.push(d);
    }
    (t, v)
}

fn identity_curve() -> ResponseCurve {
    let mut c = ResponseCurve::new();
    for (x, y) in [(0.0f32, 0.0f32), (1000.0, 1000.0)] {
        c.data.push(ResponseCurve_ResponseCurveData { x, y, ..Default::default() });
    }
    c.count = 2;
    c
}

/// Behaviour: a "new supply to demand" link adds the source's new supply times the factor to the target's new demand, and the pass repeats until nothing moves. Why: the original adds source new supply (10) times factor (0.5) = 5 to the target's demand accumulator, then ends the cycle of every demand (supply 10 on the source, demand 5 on the target); the second pass finds 0 new supply and stops.
#[test]
fn new_supply_to_demand_link_moves_half_of_the_supply() {
    let (t, d) = sim_with(&[1, 2]);
    t.add_link(1, 50000, 2, LINK_NEW_SUPPLY_TO_DEMAND, 0.5);
    d[0].new_supply.set(10.0);
    t.do_demand_index_links();
    assert_eq!((d[0].supply_value.get(), d[0].demand_value.get()), (10.0, 0.0));
    assert_eq!((d[1].supply_value.get(), d[1].demand_value.get()), (0.0, 5.0));
    assert_eq!((d[0].new_supply.get(), d[1].new_demand.get()), (0.0, 0.0));
}

/// Behaviour: a "new supply to supply" link feeds the target's supply. Why: the original adds source new supply (8) times factor (0.25) = 2 to the target's supply accumulator, which the target's end of cycle then folds into its supply.
#[test]
fn new_supply_to_supply_link_feeds_the_target_supply() {
    let (t, d) = sim_with(&[1, 2]);
    t.add_link(1, 50000, 2, LINK_NEW_SUPPLY_TO_SUPPLY, 0.25);
    d[0].new_supply.set(8.0);
    t.do_demand_index_links();
    assert_eq!(d[0].supply_value.get(), 8.0);
    assert_eq!(d[1].supply_value.get(), 2.0);
    assert_eq!(d[1].demand_value.get(), 0.0);
}

/// Behaviour: a change of 0.01 or less in magnitude is not moved through a link. Why: the original only adds when the absolute value of (new demand * factor) is greater than 0.01 (0.01 itself does not count); the source's own end of cycle still runs.
#[test]
fn demand_link_ignores_a_change_of_exactly_one_hundredth() {
    let (t, d) = sim_with(&[1, 2]);
    t.add_link(1, 50000, 2, LINK_NEW_DEMAND_TO_DEMAND, 1.0);
    d[0].new_demand.set(0.01);
    t.do_demand_index_links();
    assert_eq!(d[1].new_demand.get(), 0.0);
    assert_eq!(d[1].demand_value.get(), 0.0);
    assert_eq!(d[0].demand_value.get(), 0.01);
}

/// Behaviour: a change just above 0.01 moves, and a negative change moves too. Why: the original compares the absolute value with 0.01: 0.011 * 1 moves into the target (0.011), and a -3 * 0.5 = -1.5 moves as -1.5.
#[test]
fn demand_link_moves_small_and_negative_changes_over_the_threshold() {
    let (t, d) = sim_with(&[1, 2, 3]);
    t.add_link(1, 50000, 2, LINK_NEW_DEMAND_TO_DEMAND, 1.0);
    t.add_link(3, 50000, 2, LINK_NEW_DEMAND_TO_DEMAND, 0.5);
    d[0].new_demand.set(0.011);
    d[2].new_demand.set(-3.0);
    t.do_demand_index_links();
    // 0.011f32 + (-1.5) in the order the original adds them: demand 1 first, then demand 3.
    assert_eq!(d[1].demand_value.get(), (0.011f32 + 0.0) + -1.5);
}

/// Behaviour: a cap link sets the target's cap to demand / supply when the demand is below the supply. Why: the original reads the source supply (8, floored at 0.01) and demand (2, floored at 0) before the end of cycle and stores 2 / 8 = 0.25 as the target's cap.
#[test]
fn cap_link_is_demand_over_supply() {
    let (t, d) = sim_with(&[1, 2]);
    t.add_link(1, 40000, 2, LINK_DEMAND_CAP, 1.0);
    d[0].supply_value.set(8.0);
    d[0].demand_value.set(2.0);
    t.do_demand_index_links();
    assert_eq!(d[1].percentage.borrow().0, 0.25);
}

/// Behaviour: a cap link answers 1 when the demand reaches the supply, and 0 for a negative demand. Why: the original stores 1 unless demand < supply; demand is floored at 0, so a demand of -3 against a supply of 8 gives 0 / 8 = 0.
#[test]
fn cap_link_is_one_at_full_demand_and_zero_for_negative_demand() {
    let (t, d) = sim_with(&[1, 2, 3, 4]);
    t.add_link(1, 40000, 2, LINK_DEMAND_CAP, 1.0);
    t.add_link(3, 40000, 4, LINK_DEMAND_CAP, 1.0);
    d[0].supply_value.set(-5.0);
    d[0].demand_value.set(20.0);
    d[2].supply_value.set(8.0);
    d[2].demand_value.set(-3.0);
    t.do_demand_index_links();
    // Supply -5 is floored at 0.01 and 20 >= 0.01, so the cap is 1.
    assert_eq!(d[1].percentage.borrow().0, 1.0);
    assert_eq!(d[3].percentage.borrow().0, 0.0);
}

/// Behaviour: a sum link makes the source's supply and demand the sum of its targets'. Why: the original adds the targets' supplies (3 + 4 = 7) and demands (1 + 2 = 3), ends the cycle, then adds the difference to the source (7 - 0, 3 - 0) in the accumulators; the next pass folds them in and the differences are 0.
#[test]
fn sum_link_makes_the_source_the_sum_of_its_targets() {
    let (t, d) = sim_with(&[1, 2, 3]);
    t.add_link(1, 50000, 2, LINK_SUM, 1.0);
    t.add_link(1, 50000, 3, LINK_SUM, 1.0);
    d[1].supply_value.set(3.0);
    d[1].demand_value.set(1.0);
    d[2].supply_value.set(4.0);
    d[2].demand_value.set(2.0);
    t.do_demand_index_links();
    assert_eq!((d[0].supply_value.get(), d[0].demand_value.get()), (7.0, 3.0));
    assert_eq!((d[1].supply_value.get(), d[1].demand_value.get()), (3.0, 1.0));
}

/// Behaviour: demand moves from jobs to residents and the residents' cap follows the new demand pass by pass. Why: the original, in pass 1, adds 6 * 0.5 = 3 to the residents' demand accumulator, sets the cap from the residents' demand 2 and supply 8 (0.25), and ends their cycle (demand 5); in pass 2 the cap is 5 / 8 = 0.625 and nothing moves, so it stops.
#[test]
fn jobs_to_residents_with_cap_iterate_until_stable() {
    let (t, d) = sim_with(&[1, 2, 3]);
    t.add_link(1, 50000, 2, LINK_NEW_DEMAND_TO_DEMAND, 0.5);
    t.add_link(2, 40000, 3, LINK_DEMAND_CAP, 1.0);
    d[0].new_demand.set(6.0);
    d[1].supply_value.set(8.0);
    d[1].demand_value.set(2.0);
    t.do_demand_index_links();
    assert_eq!(d[0].demand_value.get(), 6.0);
    assert_eq!((d[1].supply_value.get(), d[1].demand_value.get()), (8.0, 5.0));
    assert_eq!(d[2].percentage.borrow().0, 0.625);
}

// --- UpdateTaxAndEconomyModifiers ---------------------------------------------------------------

const TODAY: u32 = 5000;

/// Today's date.
struct Clock;
impl Object for Clock {}
impl FakeSimulatorInterface for Clock {
    fn get_sim_date(&self) -> Option<Rc<dyn DateInterface>> {
        Some(framework::date::SharedDate::new_rc(TODAY))
    }
}

type HistoryCalls = Rc<RefCell<Vec<(u32, u32, u32)>>>;

/// A history whose maximum for the history key `0xaabaaa9f + i` is 50 * (i + 1); the minimum and the average are decoys. Logs the key and the day numbers asked for.
struct History(HistoryCalls);
impl Object for History {}
impl FakeHistoryWarehouseInterface for History {
    fn get_min_max_average(
        &self,
        value: u32,
        date: &dyn DateInterface,
        date2: &dyn DateInterface,
        out_x: &mut f32,
        out_y: &mut f32,
        out_z: &mut f32,
    ) -> bool {
        self.0.borrow_mut().push((value, date.day_number(), date2.day_number()));
        *out_x = 7777.0;
        *out_y = 50.0 * f32::from(u16::try_from(value - 0xaaba_aa9f + 1).unwrap());
        *out_z = 8888.0;
        true
    }
}

/// Ordinance factors: 0.5 for the first demand's ordinance id, 1 for every other.
struct Laws;
impl Object for Laws {}
impl FakeOrdinanceSimulatorInterface for Laws {
    fn get_cumulative_factor(&self, id: u32, index: u32) -> f32 {
        assert_eq!(index, 0);
        if id == 0x2a65_1010 { 0.5 } else { 1.0 }
    }
}

/// Behaviour: the tax modifier of a demand is the tax curve of (history maximum * 0.1 / neutral tax rate) plus (ordinance factor - 1); the economy modifier is the nation's modifier for its type, plus a stored value for commercial and industrial types. Why: the original takes the middle output of the history query over the last 90 days, floors the neutral rate (5 here) at 0.1, evaluates the curve, adds the cumulative ordinance factor minus 1, and for the demands 0x3320, 0x3330 and 0x4100 to 0x4400 adds the stored modifier 0 or 1 to the nation's value.
#[test]
fn tax_and_economy_modifiers_follow_the_history_curve_and_the_nation() {
    let _guard = enter(Rc::new(Ctx::new()));
    let ids: Vec<u32> = TAX_BLOCKS.iter().map(|b| b.1).collect();
    let mut all = vec![0x1001, 0x3001, 0x4001];
    all.extend(ids.iter().copied());
    let (t, d) = sim_with(&all);
    // The neutral tax rate is the identity curve of the three supplies: 5.
    d[0].supply_value.set(5.0);
    t.st.borrow_mut().curve_138 = Some(Box::new(identity_curve()));
    t.st.borrow_mut().curve_140 = Some(Box::new(identity_curve()));
    *t.ordinance_sim.borrow_mut() = Some(Rc::new(Laws));
    t.set_economy_modifiers([100.0, 1000.0, 0.0, 0.0]);

    let nation = FakeNationInterface::new("nation");
    // The nation answers (type >> 8) * 0.5.
    nation.on("GetEconomyModifier", |c| {
        c.ret = Val::from(f32::from(u16::try_from(c.int(0) >> 8).unwrap()) * 0.5);
    });
    let app = FakeApplicationInterface::new("app");
    app.ret("GetNation", Val::obj(nation.clone() as Rc<dyn NationInterface>));
    let calls: HistoryCalls = Rc::default();
    ctx().set_app(Some(app.clone() as Rc<dyn ApplicationInterface>));
    ctx().set_simulator(Some(Rc::new(Clock) as Rc<dyn SimulatorInterface>));
    ctx().set_history_warehouse(Some(Rc::new(History(calls.clone())) as Rc<dyn HistoryWarehouseInterface>));

    t.update_tax_and_economy_modifiers();

    // History maxima 50k give x = 50k * 0.1 / 5 = k (exact in f32), and the identity curve answers k.
    for (i, demand) in d[3..].iter().enumerate() {
        let k = f32::from(u16::try_from(i + 1).unwrap());
        let law = if i == 0 { 0.5f32 + -1.0f32 } else { 0.0 };
        assert_eq!(demand.tax_modifier.get(), k + law, "tax modifier of block {i}");
    }
    let expected_economy: [f32; 12] = [
        8.0,
        8.0,
        8.0,
        24.0,
        24.0,
        24.0,
        100.0 + 25.5,
        100.0 + 25.5,
        1000.0 + 32.5,
        1000.0 + 33.0,
        1000.0 + 33.5,
        1000.0 + 34.0,
    ];
    // 0x1010 >> 8 = 16 -> 8; 0x1020 and 0x1030 also 16 -> 8; 0x3110.. >> 8 = 0x31 = 49 -> 24.5.
    let expected_economy = {
        let mut e = expected_economy;
        for v in &mut e[3..6] {
            *v = 24.5;
        }
        e
    };
    for (i, demand) in d[3..].iter().enumerate() {
        assert_eq!(demand.economy_modifier.get(), expected_economy[i], "economy modifier of block {i}");
    }
    let log = calls.borrow();
    assert_eq!(log.len(), 12);
    assert_eq!(log[0], (0xaaba_aa9f, TODAY - 90, TODAY));
}
