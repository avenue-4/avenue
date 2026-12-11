//! `GetMayorRatingPercent` of the query tool: the mean of `aura + 128` over the occupant's lot rectangle, as a percent
//! of 255 (`cSC4ViewInputControlQuery::GetMayorRatingPercent`).
use super::*;
use framework::cast::*;

/// The queried occupant, standing at a fixed position.
struct Occ([f32; 3]);
impl Object for Occ {}
impl FakeOccupantInterface for Occ {
    fn get_position(&self, out: &mut [f32; 3]) {
        *out = self.0;
    }
}

/// The city: 16 m cells, recording the positions it converts.
#[derive(Default)]
struct City(RefCell<Vec<(f32, f32)>>);
impl Object for City {}
impl FakeCityInterface for City {
    fn position_to_cell(&self, x: f32, z: f32, out_x: &mut i32, out_z: &mut i32) {
        self.0.borrow_mut().push((x, z));
        *out_x = (x / 16.0).floor().trunc_sat::<i32>();
        *out_z = (z / 16.0).floor().trunc_sat::<i32>();
    }
}

/// A lot with a fixed bounding rectangle.
struct Lot(GridRect<i32>);
impl Object for Lot {}
impl FakeLotInterface for Lot {
    fn get_bounding_rect(&self, out: &mut GridRect<i32>) {
        *out = self.0;
    }
}

/// The lot manager: one lot at one cell, recording the lookups.
struct Lots {
    at: (i32, i32),
    lot: Option<Rc<dyn LotInterface>>,
    asked: RefCell<Vec<(i32, i32, bool)>>,
}
impl Object for Lots {}
impl FakeLotManager for Lots {
    fn get_lot(&self, x: i32, z: i32, include_hidden: bool) -> Option<Rc<dyn LotInterface>> {
        self.asked.borrow_mut().push((x, z, include_hidden));
        if (x, z) == self.at { self.lot.clone() } else { None }
    }
}

/// The aura map: a value per cell, recording the cells read in order.
struct Aura {
    value: fn(i32, i32) -> i8,
    read: RefCell<Vec<(i32, i32)>>,
}
impl Object for Aura {}
impl FakeAuraSimulatorInterface for Aura {
    fn get_aura_value(&self, x: i32, z: i32) -> i8 {
        self.read.borrow_mut().push((x, z));
        (self.value)(x, z)
    }
}

struct Run {
    percent: f32,
    positions: Vec<(f32, f32)>,
    lookups: Vec<(i32, i32, bool)>,
    cells: Vec<(i32, i32)>,
}

/// Queries an occupant at (40, 7, 72), cell (2, 4), whose cell holds a lot with `rect` (when `rect` is set).
fn query(rect: Option<GridRect<i32>>, value: fn(i32, i32) -> i8) -> Run {
    let city = Rc::new(City::default());
    let lots = Rc::new(Lots {
        at: (2, 4),
        lot: rect.map(|r| Rc::new(Lot(r)) as Rc<dyn LotInterface>),
        asked: RefCell::new(Vec::new()),
    });
    let aura = Rc::new(Aura { value, read: RefCell::new(Vec::new()) });
    ctx().set_city(Some(city.clone() as Rc<dyn CityInterface>));
    ctx().set_lot_manager(Some(lots.clone() as Rc<dyn LotManager>));
    ctx().set_aura_sim(Some(aura.clone() as Rc<dyn AuraSimulatorInterface>));
    let percent = ViewInputControlQuery::get_mayor_rating_percent(&Occ([40.0, 7.0, 72.0]));
    ctx().set_aura_sim(None);
    ctx().set_lot_manager(None);
    ctx().set_city(None);
    let positions = city.0.borrow().clone();
    let lookups = lots.asked.borrow().clone();
    let cells = aura.read.borrow().clone();
    Run { percent, positions, lookups, cells }
}

fn rect(x1: i32, y1: i32, x2: i32, y2: i32) -> GridRect<i32> {
    GridRect { x1, y1, x2, y2 }
}

/// Behaviour: a one-cell lot with aura 1 rates `129 / 1 * 100 / 255` in single precision, the lot being looked up at
/// the occupant's own cell without hidden lots.
/// Why: the original converts the occupant's x/z with `PositionToCell`, asks `GetLot(x, z, false)`, sums
/// `aura + 128` as an unsigned 32-bit value and returns `(float)sum / (float)count * 100.0f / 255.0f`, left to right.
#[test]
fn one_cell_lot_rates_its_aura_plus_128() {
    let r = query(Some(rect(2, 4, 2, 4)), |_, _| 1);
    assert_eq!(r.percent.to_bits(), (129.0f32 / 1.0f32 * 100.0f32 / 255.0f32).to_bits());
    assert_eq!(r.positions, [(40.0, 72.0)]);
    assert_eq!(r.lookups, [(2, 4, false)]);
    assert_eq!(r.cells, [(2, 4)]);
}

/// Behaviour: a 2 x 3 lot reads every cell once, column by column (x outer, z inner), and averages the shifted aura:
/// the extremes -128 and 127 count as 0 and 255.
/// Why: the original's outer loop runs x from x1 to x2 and its inner loop z from y1 to y2, both inclusive, adding
/// the sign-extended aura byte plus 128 per cell.
#[test]
fn a_lot_rectangle_is_read_column_by_column() {
    let r = query(Some(rect(1, 5, 2, 7)), |x, z| match (x, z) {
        (1, 5) => -128,
        (1, 6) => 127,
        (2, 7) => -1,
        _ => 30,
    });
    assert_eq!(r.cells, [(1, 5), (1, 6), (1, 7), (2, 5), (2, 6), (2, 7)]);
    // 0 + 255 + 158 + 158 + 158 + 127
    assert_eq!(r.percent.to_bits(), (856.0f32 / 6.0f32 * 100.0f32 / 255.0f32).to_bits());
}

/// Behaviour: a lot whose rectangle is empty (x1 > x2) rates the negative quiet NaN, bit pattern 0xffc00000, and
/// reads no aura.
/// Why: the original skips both loops, leaving sum and count at 0, and the x86 division 0.0f / 0.0f gives the
/// default NaN, whose sign bit is set.
#[test]
fn an_empty_rectangle_rates_the_x86_default_nan() {
    let r = query(Some(rect(3, 4, 2, 4)), |_, _| unreachable!("no cell is read"));
    assert_eq!(r.percent.to_bits(), 0xffc0_0000);
    assert!(r.cells.is_empty());
}

/// Behaviour: a rectangle with columns but no rows (y1 > y2) is also 0 / 0, the same NaN.
/// Why: the original's outer loop still walks the columns, but its inner loop never runs, so the count stays 0.
#[test]
fn a_rectangle_without_rows_also_rates_nan() {
    let r = query(Some(rect(2, 5, 4, 4)), |_, _| unreachable!("no cell is read"));
    assert_eq!(r.percent.to_bits(), 0xffc0_0000);
}

/// Behaviour: without a lot under the occupant the rating is +0.0 and no aura is read.
/// Why: the original returns 0.0f as soon as `GetLot` answers null.
#[test]
fn no_lot_rates_zero() {
    let r = query(None, |_, _| unreachable!("no cell is read"));
    assert_eq!(r.percent.to_bits(), 0);
    assert_eq!(r.lookups, [(2, 4, false)]);
    assert!(r.cells.is_empty());
}
