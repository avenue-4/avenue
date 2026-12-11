//! Transient effects and the effects of occupants placed or removed.

use super::tests_support::*;
use super::*;
use ::av_lib::property::Property;
use av_testkit::api::FakeBudgetSimulatorInterface;
use av_testkit::{FakeCity, FakeOccupant, Msg, World};

const PARK: u32 = 0x2781_2850;
const BUDGET: u32 = 0x2781_284f;
const LOCAL: u32 = 0xca5b_9305;

struct Budget(Option<u32>);
impl Object for Budget {}
impl FakeBudgetSimulatorInterface for Budget {
    fn get_budget_item_for_purpose(
        &self,
        _holder: Option<&Rc<dyn PropertyHolderInterface>>,
        purpose: u32,
        out: &mut BudgetSimulator_BudgetItem,
    ) -> bool {
        assert_eq!(purpose, 0xaa59_670c);
        let Some(id) = self.0 else { return false };
        out.department_id = id;
        true
    }
}

fn effect(o: &Rc<FakeOccupant>, id: u32, value: i32, radius: i32) {
    let p = Property::new(id);
    p.get_property_value_mut().set_sint32_values(&[value, radius]);
    let p: Rc<dyn PropertyInterface> = p.into_rc();
    PropertyHolderInterface::add_property(&*o.holder, Some(&p), true);
}

struct Setup {
    sim: Rc<AuraSimulator>,
    _world: World,
}

fn setup(department: Option<u32>) -> Setup {
    let city = FakeCity::new().with_size(256.0, 256.0).rc();
    let world = World::builder()
        .city(city.clone())
        .lot_manager(Lots::new(Vec::new()))
        .budget_sim(Rc::new(Budget(department)))
        .build();
    let sim = AuraSimulator::new();
    *sim.city.borrow_mut() = Some(city);
    *sim.grid_80.borrow_mut() = Some(grid::<i16>(4, 16, 0));
    *sim.grid_78.borrow_mut() = Some(grid::<i8>(4, 16, 0));
    *sim.transient_aura_grid.borrow_mut() = Some(grid::<i8>(4, 16, 0));
    Setup { sim, _world: world }
}

fn sum<T: Copy + Into<i32> + 'static>(g: &Rc<dyn SimGridInterface<T>>) -> i32 {
    let mut s = 0;
    for x in 0..4 {
        for z in 0..4 {
            s += get(g, x, z).into().abs();
        }
    }
    s
}

/// The 4x4 tract values, indexed `[x][z]`.
fn cells<T: Copy + Into<i32> + 'static>(g: &Rc<dyn SimGridInterface<T>>) -> [[i32; 4]; 4] {
    let mut out = [[0; 4]; 4];
    for (x, row) in out.iter_mut().enumerate() {
        for (z, c) in row.iter_mut().enumerate() {
            *c = get(g, x, z).into();
        }
    }
    out
}

/// The cells `AddRadiusEffect` writes for a radius of 2 tracts around tract (`cx`, `cz`) of a 4x4 grid, with the given
/// center, orthogonal-neighbour and diagonal values; the cells 2 or more tracts away stay 0 (the effect needs radius > distance).
fn three_by_three(cx: usize, cz: usize, center: i32, side: i32, diagonal: i32) -> [[i32; 4]; 4] {
    let mut out = [[0; 4]; 4];
    for (x, row) in out.iter_mut().enumerate() {
        for (z, c) in row.iter_mut().enumerate() {
            *c = match (x.abs_diff(cx), z.abs_diff(cz)) {
                (0, 0) => center,
                (0, 1) | (1, 0) => side,
                (1, 1) => diagonal,
                _ => 0,
            };
        }
    }
    out
}

/// Behaviour: building a park (value 40, radius 8 cells) at cell (5, 5) adds 40 to its tract (1, 1), 20 to the four next to it and 12 to the diagonals; bulldozing it takes them back.
/// Why: the original's `DoOccupantChanged` divides the radius by the tract size (8 / 4 = 2 tracts), shifts the cell by the tract shift, and `AddRadiusEffect` adds `round(40 - d * (40 - 0) / 2)` to each cell with 2 > d: d = 0, 1 and 1.414 give 40, 20 and 12 (11.72 rounded); removal adds the effect of -40.
#[test]
fn park_effect_is_removed_with_the_park() {
    let s = setup(None);
    let o = FakeOccupant::at_cell(1, 5, 5);
    effect(&o, PARK, 40, 8);
    s.sim.do_occupant_changed(&o.occupant(), true);
    let g = s.sim.grid_80.borrow().clone().unwrap();
    assert_eq!(cells(&g), three_by_three(1, 1, 40, 20, 12));
    s.sim.do_occupant_changed(&o.occupant(), false);
    assert_eq!(sum(&g), 0);
}

/// Behaviour: a funded landmark gets a grid for its department. Why: the original takes the department of the budget item and creates the missing grid on insertion.
#[test]
fn funded_effect_creates_its_department_grid() {
    let s = setup(Some(0x1234));
    let o = FakeOccupant::at_cell(1, 5, 5);
    effect(&o, BUDGET, 40, 8);
    s.sim.do_occupant_changed(&o.occupant(), true);
    let map = s.sim.grid_map.borrow();
    assert_eq!(map.keys().copied().collect::<Vec<_>>(), vec![0x1234]);
    let g = map[&0x1234].clone().unwrap();
    assert_eq!(g.get_instance_id(), 0x1234);
}

/// Behaviour: removing an unknown landmark creates nothing. Why: the original creates a department grid only on insertion.
#[test]
fn removal_never_creates_a_department_grid() {
    let s = setup(Some(7));
    let o = FakeOccupant::at_cell(1, 5, 5);
    effect(&o, BUDGET, 40, 8);
    s.sim.do_occupant_changed(&o.occupant(), false);
    assert!(s.sim.grid_map.borrow().is_empty());
}

/// Behaviour: a local effect (value 30, radius 8 cells) at cell (9, 9) adds 30 to its tract (2, 2), 15 next to it and 9 on the diagonals of the local effects grid, and reverses on removal.
/// Why: the original applies property 0xca5b9305 at the tract holding the occupant's position (152 / 64 = 2) with the sign of the change: radius 8 / 4 = 2 tracts, `round(30 - d * 30 / 2)` = 30, 15 and 9 (8.79 rounded) for d = 0, 1 and 1.414.
#[test]
fn local_effect_is_reversible() {
    let s = setup(None);
    let o = FakeOccupant::at_cell(1, 9, 9);
    effect(&o, LOCAL, 30, 8);
    s.sim.do_occupant_changed(&o.occupant(), true);
    let g = s.sim.grid_78.borrow().clone().unwrap();
    assert_eq!(cells(&g), three_by_three(2, 2, 30, 15, 9));
    s.sim.do_occupant_changed(&o.occupant(), false);
    assert_eq!(sum(&g), 0);
}

/// Behaviour: occupants flagged to be ignored have no aura effect, others do, through the insert message. Why: the original skips holders carrying property 0x029244db.
#[test]
fn flagged_occupants_are_ignored_by_the_message() {
    let s = setup(None);
    let insert = (-1_712_385_726_i32).cast_unsigned();
    let o = FakeOccupant::at_cell(1, 9, 9);
    effect(&o, LOCAL, 30, 8);
    o.holder.set(0x0292_44db, av_testkit::FakeValue::Bool(true));
    let _ = o.occupant();
    s.sim.do_message_impl(&Msg::new().unknown(o.clone()).message(insert));
    let g = s.sim.grid_78.borrow().clone().unwrap();
    assert_eq!(sum(&g), 0);
    PropertyHolderInterface::remove_property(&*o.holder, 0x0292_44db, true);
    s.sim.do_message_impl(&Msg::new().unknown(o.clone()).message(insert));
    assert_eq!(cells(&g), three_by_three(2, 2, 30, 15, 9));
}

/// Behaviour: a transient effect kind without a radius or an amount does nothing; with both (amount 20, radius 128) at (88, 88) it adds 20 to tract (1, 1), 10 next to it and 6 on the diagonals.
/// Why: the original forwards only when both tunables are non-zero; the four-float `AddTransientEffect` divides the radius by the tract width (128 / 64 = 2 tracts) and `AddRadiusEffect` adds `round(20 - d * 20 / 2)` = 20, 10 and 6 (5.86 rounded).
#[test]
fn transient_kind_needs_radius_and_amount() {
    let s = setup(None);
    let kind = AuraSimulator_TransientAuraEffect(1);
    s.sim.set_transient_a([0.0, 20.0, 0.0, 0.0]);
    AuraSimulatorInterface::add_transient_effect_kind(&*s.sim, 88.0, 88.0, kind);
    s.sim.set_transient_a([0.0; 4]);
    s.sim.set_transient_b([0.0, 128.0, 0.0, 0.0]);
    AuraSimulatorInterface::add_transient_effect_kind(&*s.sim, 88.0, 88.0, kind);
    assert_eq!(sum(&s.sim.transient_aura_grid.borrow().clone().unwrap()), 0);
    s.sim.set_transient_a([0.0, 20.0, 0.0, 0.0]);
    AuraSimulatorInterface::add_transient_effect_kind(&*s.sim, 88.0, 88.0, kind);
    assert_eq!(cells(&s.sim.transient_aura_grid.borrow().clone().unwrap()), three_by_three(1, 1, 20, 10, 6));
}

/// Behaviour: a certain event type triggers its transient effect only when it appears: amount 25, radius 128 at (88, 88) adds 25 to tract (1, 1), 12 next to it and 7 on the diagonals.
/// Why: on insertion of occupant type 0xc772bf98 the original adds transient effect 3 at its position; removal adds nothing. The side value is 12.5, which the rounding trick (`+ 12582912.0f`) rounds to the even 12; the diagonal is 7.32, rounded to 7.
#[test]
fn special_occupant_adds_transient_effect_three_on_insert_only() {
    let s = setup(None);
    s.sim.set_transient_a([0.0, 0.0, 0.0, 25.0]);
    s.sim.set_transient_b([0.0, 0.0, 0.0, 128.0]);
    let o = FakeOccupant::at_cell(0xc772_bf98, 5, 5);
    let g = s.sim.transient_aura_grid.borrow().clone().unwrap();
    s.sim.do_occupant_changed(&o.occupant(), false);
    assert_eq!(sum(&g), 0);
    s.sim.do_occupant_changed(&o.occupant(), true);
    assert_eq!(cells(&g), three_by_three(1, 1, 25, 12, 7));
}
