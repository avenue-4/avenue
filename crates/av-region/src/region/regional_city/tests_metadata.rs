//! Behaviour of the regional city summary the region screen and the neighbour deals read: construction defaults,
//! the population, mayor and treasury metadata, the commodity statistics and the trade deals that feed them, the
//! city's footprint and position (vanilla and giant), the record stream's boundaries, and the message handling
//! that runs without a loaded city.

use super::tests_read::{bytes_of, sample};
use super::*;
use ::av_sim::neighbors_simulator::{NeighborConnection, NeighborDeal};
use framework::message2::{MessageServer2, StandardMessage};

/// The twelve tax-rate codes, in the order of the stored rates.
const TAX_CODES: [u32; 12] =
    [0x1010, 0x1020, 0x1030, 0x3110, 0x3120, 0x3130, 0x3320, 0x3330, 0x4100, 0x4200, 0x4300, 0x4400];

/// The trade deal types: water, power and garbage, each as an import and an export.
const DEAL_FIRST: i32 = 0x4773_ffe0;

fn read(bytes: Vec<u8>) -> (bool, Rc<RegionalCity>) {
    let c = RegionalCity::new();
    let ok = c.read_stream(&BytesIStream::new(bytes));
    (ok, c)
}

fn deal(deal_type: i32, amount: i32, other_cell: (i32, i32), flags: i32) -> Rc<NeighborDeal> {
    let d = NeighborDeal::new();
    d.type_.set(deal_type);
    d.amount.set(amount);
    d.other_cell.set(other_cell);
    d.flags.set(flags);
    d
}

/// Restores the service slots a test filled, even when it fails.
struct Services;

impl Drop for Services {
    fn drop(&mut self) {
        ctx().set_app(None);
        ctx().set_city(None);
        ctx().set_ms2(None);
    }
}

/// A region that answers `GetCity` from a cell table.
struct CellRegion(Vec<((i32, i32), Rc<dyn RegionalCityInterface>)>);

impl Object for CellRegion {}

impl FakeRegionInterface for CellRegion {
    fn get_city(&self, x: i32, z: i32) -> Option<Rc<dyn RegionalCityInterface>> {
        self.0.iter().find(|(c, _)| *c == (x, z)).map(|(_, city)| city.clone())
    }
}

/// An app whose only service is the region.
struct RegionApp(Rc<CellRegion>);

impl Object for RegionApp {}

impl FakeApplicationInterface for RegionApp {
    fn get_region(&self) -> Option<Rc<dyn RegionInterface>> {
        Some(self.0.clone())
    }
}

/// A city that answers only its cell counts.
struct CountCity(i32);

impl Object for CountCity {}

impl FakeCityInterface for CountCity {
    fn cell_count_x(&self) -> i32 {
        self.0
    }
}

/// Installs a region in which `me` sits at cell (0, 0) and `other` at cell (1, 0).
fn region_with(me: &Rc<RegionalCity>, other: &Rc<RegionalCity>) -> Services {
    let region = Rc::new(CellRegion(vec![
        ((0, 0), me.clone() as Rc<dyn RegionalCityInterface>),
        ((1, 0), other.clone() as Rc<dyn RegionalCityInterface>),
    ]));
    ctx().set_app(Some(Rc::new(RegionApp(region)) as Rc<dyn ApplicationInterface>));
    Services
}

/// Behaviour: a new city is a 1x1 footprint at the origin, unestablished, with a 50% workforce, no tutorial, every
/// tax rate at 7%, the water, power and garbage commodities present and zeroed, seven empty strings, and the
/// difficulty from the preferences (0 when none are installed).
/// Why: the region screen shows a never-founded city from these defaults, and the original's constructor sets
/// exactly them.
#[test]
fn new_city_defaults() {
    let c = RegionalCity::new();
    let d = c.data.borrow();
    assert_eq!((d.tile_x, d.tile_y, d.size_x, d.size_y), (0, 0, 1, 1));
    assert_eq!(d.workforce_percentage, 0.5);
    assert_eq!(d.tutorial_guid, -1);
    assert_eq!(d.tax_rates, [7.0; 12]);
    assert_eq!(d.commodities.keys().copied().collect::<Vec<_>>(), [1, 2, 3]);
    assert!(d.commodities.values().all(|c| *c == CommodityStats::default()));
    assert_eq!(d.strings, vec![String::new(); 7]);
    assert_eq!(d.difficulty_level, 0);
    assert_eq!(d.established, 0);
    assert!(!d.initialized);
    drop(d);
    assert!(!c.get_established());
    assert!(!c.is_tutorial());
    assert_eq!(Serializable::get_gzclsid(&*c), CLSID_REGIONALCITY);
}

/// Behaviour: each of the twelve tax codes reads its own stored rate; any other code reads 7%.
/// Why: the region screen asks rates by code; an unknown code falls back to the game's default rate rather than
/// another slot's rate.
#[test]
fn tax_rate_codes_map_to_their_slots() {
    let c = RegionalCity::new();
    for (i, r) in c.data.borrow_mut().tax_rates.iter_mut().enumerate() {
        *r = i as f32 + 0.5;
    }
    for (i, code) in TAX_CODES.iter().enumerate() {
        assert_eq!(c.get_tax_rate(*code), i as f32 + 0.5, "code {code:#x}");
    }
    for code in [0, 0x1000, 0x1011, 0x3100, 0x4500, u32::MAX] {
        assert_eq!(c.get_tax_rate(code), 7.0, "code {code:#x}");
    }
}

/// Behaviour: the population of a type that was never recorded is 0 and asking does not record it; the
/// extrapolated population falls back to the current one when it was never extrapolated, but a stored 0 is kept.
/// Why: the demand simulator polls many types per tick; the read path must not grow the saved maps.
#[test]
fn population_lookups_do_not_insert() {
    let c = RegionalCity::new();
    assert_eq!(c.get_population_by_type(0x1010), 0);
    assert!(c.data.borrow().population_by_type.is_empty());
    c.data.borrow_mut().population_by_type.insert(0x1010, 500);
    assert_eq!(c.get_extrapolated_population(0x1010), 500);
    assert!(c.data.borrow().extrapolated_population.is_empty());
    c.data.borrow_mut().extrapolated_population.insert(0x1010, 0);
    assert_eq!(c.get_extrapolated_population(0x1010), 0, "a stored zero wins over the current population");
    assert_eq!(c.get_extrapolated_population(0x2020), 0);
}

/// Behaviour: the allowable extrapolation is the potential minus the extrapolated population, never below 0; a
/// type never seen is recorded as 0 in both maps.
/// Why: a neighbour that has already grown past its potential must not be offered negative growth.
#[test]
fn allowable_extrapolation_is_floored_at_zero() {
    let c = RegionalCity::new();
    {
        let mut d = c.data.borrow_mut();
        d.potential_population.insert(1, 100);
        d.extrapolated_population.insert(1, 30);
        d.potential_population.insert(2, 100);
        d.extrapolated_population.insert(2, 150);
        d.potential_population.insert(3, 0);
        d.extrapolated_population.insert(3, i32::MAX);
    }
    assert_eq!(c.get_allowable_extrapolation(1), 70);
    assert_eq!(c.get_allowable_extrapolation(2), 0);
    assert_eq!(c.get_allowable_extrapolation(3), 0);
    assert_eq!(c.get_allowable_extrapolation(9), 0);
    let d = c.data.borrow();
    assert_eq!((d.potential_population.get(&9), d.extrapolated_population.get(&9)), (Some(&0), Some(&0)));
}

/// Behaviour: growth is added to the extrapolated population and the sum truncated toward zero; a type never seen
/// starts at 0; a NaN growth gives the x86 "integer indefinite" value.
/// Why: the original converts with `cvttss2si`, so fractional growth is lost on every call and NaN gives
/// `i32::MIN`, which the port keeps bit-exact.
#[test]
fn extrapolate_growth_truncates() {
    let c = RegionalCity::new();
    c.extrapolate_growth(7, 2.9);
    assert_eq!(c.data.borrow().extrapolated_population[&7], 2);
    c.extrapolate_growth(7, -0.5);
    assert_eq!(c.data.borrow().extrapolated_population[&7], 1);
    c.extrapolate_growth(8, -1.7);
    assert_eq!(c.data.borrow().extrapolated_population[&8], -1);
    c.extrapolate_growth(9, f32::NAN);
    assert_eq!(c.data.borrow().extrapolated_population[&9], i32::MIN);
}

/// Behaviour: a positive population's potential is 110% of it but at least 1000; zero and negative populations get
/// 0; potentials of types without a population are left alone.
/// Why: a small neighbour can always grow to 1000, and an empty one cannot grow at all.
#[test]
fn potential_population_rules() {
    let c = RegionalCity::new();
    {
        let mut d = c.data.borrow_mut();
        for (k, v) in [(1, 1), (2, 909), (3, 2000), (4, 0), (5, -50)] {
            d.population_by_type.insert(k, v);
        }
        d.potential_population.insert(99, 1234);
    }
    c.calculate_potential_populations(None);
    let d = c.data.borrow();
    let got: Vec<(u32, i32)> = d.potential_population.iter().map(|(k, v)| (*k, *v)).collect();
    assert_eq!(got, [(1, 1000), (2, 1000), (3, 2200), (4, 0), (5, 0), (99, 1234)]);
}

/// Behaviour: updating the extrapolated populations copies every current population over it and keeps types that
/// only exist in the extrapolated map.
/// Why: the update refreshes the neighbour's numbers after a city session without forgetting other types.
#[test]
fn update_extrapolated_populations_copies_current_values() {
    let c = RegionalCity::new();
    {
        let mut d = c.data.borrow_mut();
        d.population_by_type.insert(1, 10);
        d.population_by_type.insert(2, 20);
        d.extrapolated_population.insert(2, 999);
        d.extrapolated_population.insert(3, 30);
    }
    c.update_extrapolated_populations(None);
    let got: Vec<(u32, i32)> = c.data.borrow().extrapolated_population.iter().map(|(k, v)| (*k, *v)).collect();
    assert_eq!(got, [(1, 10), (2, 20), (3, 30)]);
}

/// Behaviour: the commodity setters store a negative amount as 0 and keep NaN; reading an unknown commodity creates
/// it zeroed; the balance is (produced + imported) - (demanded + exported).
/// Why: the original's setters test `!(x < 0)`, which NaN passes; the region screen shows the balance as stored.
#[test]
fn commodity_statistics_and_balance() {
    let c = RegionalCity::new();
    c.set_produced(1, 10.0);
    c.set_imported(1, 5.0);
    c.set_demanded(1, 3.0);
    c.set_exported(1, 4.0);
    c.set_cost_per_unit(1, 0.25);
    assert_eq!(c.get_commodity_balance(1), 8.0);
    assert_eq!(c.get_cost_per_unit(1), 0.25);
    for set in [RegionalCity::set_produced, RegionalCity::set_imported, RegionalCity::set_demanded] {
        set(&c, 2, -1.0);
    }
    c.set_exported(2, -0.0001);
    c.set_cost_per_unit(2, -3.0);
    assert_eq!(c.data.borrow().commodities[&2], CommodityStats::default());
    c.set_imported(3, f64::NAN);
    assert!(c.get_imported(3).is_nan());
    assert!(!c.data.borrow().commodities.contains_key(&42));
    assert_eq!(c.get_exported(42), 0.0);
    assert_eq!(c.data.borrow().commodities.get(&42), Some(&CommodityStats::default()));
}

/// Behaviour: the treasury (budget and income) is stored as given, including negative values.
/// Why: a city in debt has a negative budget, and the region screen shows it as such.
#[test]
fn treasury_values_are_stored_as_given() {
    let c = RegionalCity::new();
    c.set_budget(-12_345.75);
    c.set_income(-0.5);
    assert_eq!((c.get_budget(), c.get_income()), (-12_345.75, -0.5));
    c.set_budget(f64::MAX);
    assert_eq!(c.get_budget(), f64::MAX);
}

/// Behaviour: the hemisphere is 1 only when the world z is strictly positive; zero, negative zero, negative values
/// and NaN give 2.
/// Why: the original compares `z > 0`, and the seasons of the city follow the answer.
#[test]
fn world_hemisphere_boundary() {
    let c = RegionalCity::new();
    for (z, want) in [(0.001, 1), (1e9, 1), (0.0, 2), (-0.0, 2), (-5.0, 2), (f32::NAN, 2)] {
        c.set_world_position(3.0, z);
        assert_eq!(c.get_world_hemisphere(), want, "z = {z}");
    }
    let (mut x, mut z) = (0.0, 0.0);
    c.set_world_position(-1.5, 2.25);
    c.get_world_position(&mut x, &mut z);
    assert_eq!((x, z), (-1.5, 2.25));
    c.set_world_base_elevation(-30.0);
    assert_eq!(c.get_world_base_elevation(), -30.0);
}

/// Behaviour: the city name, mayor name, utility advisor and description each round-trip through their own slot,
/// also on a city whose string list was emptied.
/// Why: the record stores seven strings by position; a setter writing the wrong slot would rename the mayor.
#[test]
fn strings_round_trip_through_their_own_slots() {
    let c = RegionalCity::new();
    c.data.borrow_mut().strings.clear();
    let mut out = EngineString::new();
    c.get_city_name(&mut out);
    assert_eq!(out.as_str(), "", "a missing slot reads empty");
    c.set_city_name(&EngineString::from_str("Avenue City"));
    c.set_mayor_name(&EngineString::from_str("Mayor Ana"));
    c.set_utility_advisor_name(&EngineString::from_str("Advisor"));
    c.set_city_description(&EngineString::from_str("A long description"));
    let d = c.data.borrow().strings.clone();
    assert_eq!(d.len(), 7);
    assert_eq!(d[CITY_NAME], "Avenue City");
    assert_eq!(d[MAYOR_NAME], "Mayor Ana");
    assert_eq!(d[UTILITY_ADVISOR_NAME], "Advisor");
    assert_eq!(d[CITY_DESCRIPTION], "A long description");
    for (get, want) in [
        (RegionalCity::get_city_name as fn(&RegionalCity, &mut EngineString), "Avenue City"),
        (RegionalCity::get_mayor_name, "Mayor Ana"),
        (RegionalCity::get_utility_advisor_name, "Advisor"),
        (RegionalCity::get_city_description, "A long description"),
    ] {
        get(&c, &mut out);
        assert_eq!(out.as_str(), want);
    }
}

/// Behaviour: the serial number and birth date are stored as u32 and read back as i32 (bit-identical); the
/// language and country getters always succeed.
/// Why: serial numbers above `i32::MAX` exist in real saves and must not be clamped.
#[test]
fn serial_birth_date_and_language_are_bit_identical() {
    let c = RegionalCity::new();
    c.set_city_serial_number(u32::MAX);
    assert_eq!(c.get_city_serial_number(), -1);
    c.set_birth_date(0x8000_0001);
    assert_eq!(c.get_birth_date(), i32::MIN + 1);
    {
        let mut d = c.data.borrow_mut();
        (d.original_language, d.original_country, d.last_language, d.last_country) = (1, 2, 3, 4);
    }
    let (mut l, mut k) = (0, 0);
    assert!(c.get_original_language_and_country(&mut l, &mut k));
    assert_eq!((l, k), (1, 2));
    assert!(c.get_last_language_and_country(&mut l, &mut k));
    assert_eq!((l, k), (3, 4));
    c.set_established(true);
    assert_eq!(c.data.borrow().established, 1);
    c.set_established(false);
    assert!(!c.get_established());
    c.set_tutorial_guid(0);
    assert!(c.is_tutorial(), "GUID 0 is a tutorial; only -1 means none");
}

/// Behaviour: the footprint is stored as given for vanilla sizes (1, 2, 4) and giant ones (8x8, 16x16 and
/// rectangles such as 10x6).
/// Why: the region places cities by this footprint; with a raised size limit a city can cover the whole region
/// or a non-square block, and the summary must not assume squares.
#[test]
fn city_size_accepts_vanilla_and_giant_footprints() {
    let c = RegionalCity::new();
    for (w, h) in [(1, 1), (2, 2), (4, 4), (8, 8), (16, 16), (10, 6), (1, 16)] {
        c.set_city_size(w, h);
        let (mut gw, mut gh) = (0, 0);
        c.get_city_size(&mut gw, &mut gh);
        assert_eq!((gw, gh), (w, h));
    }
}

/// Behaviour: moving a city without its deals changes only its position; moving it with its deals marks its
/// connections for repair and shifts both region cells of every deal, in both deal lists, by the same offset.
/// Why: a city moved on the region map keeps its trade deals with the same neighbours, whose cells move with it.
#[test]
fn set_position_moves_deals_only_when_asked() {
    let c = RegionalCity::new();
    let a = deal(DEAL_FIRST, 1, (5, 6), 1);
    a.city_cell.set((1, 2));
    let b = deal(DEAL_FIRST, 1, (-1, 0), 1);
    b.city_cell.set((0, 0));
    c.deals.borrow_mut().push(a.clone());
    c.local_deals.borrow_mut().push(b.clone());
    c.set_position(3, 4, false);
    assert_eq!((c.data.borrow().tile_x, c.data.borrow().tile_y), (3, 4));
    assert!(!c.data.borrow().connections_pending_repair);
    assert_eq!((a.city_cell.get(), a.other_cell.get()), ((1, 2), (5, 6)));
    c.set_position(5, 1, true);
    assert!(c.data.borrow().connections_pending_repair);
    assert_eq!((a.city_cell.get(), a.other_cell.get()), ((3, -1), (7, 3)));
    assert_eq!((b.city_cell.get(), b.other_cell.get()), ((2, -3), (1, -3)));
    let (mut x, mut y) = (0, 0);
    c.get_position(&mut x, &mut y);
    assert_eq!((x, y), (5, 1));
}

/// Behaviour: a connection is found by its type and cell together; the first match wins and a near miss is none;
/// listing the connections replaces the output list.
/// Why: the neighbour simulator pairs connections across a border by exactly that key.
#[test]
fn find_connection_matches_type_and_cell() {
    let c = RegionalCity::new();
    let mk = |t: i32, cell: (i32, i32)| {
        let k = NeighborConnection::new();
        k.type_.set(t);
        k.cell.set(cell);
        k as Rc<dyn NeighborConnectionInterface>
    };
    let first = mk(1, (-1, 10));
    c.connections.borrow_mut().extend([mk(2, (-1, 10)), first.clone(), mk(1, (-1, 10)), mk(1, (-1, 11))]);
    assert!(Rc::ptr_eq(&c.find_connection(1, -1, 10).unwrap(), &first));
    assert!(c.find_connection(1, 0, 10).is_none());
    assert!(c.find_connection(3, -1, 10).is_none());
    let mut out = vec![mk(9, (0, 0))];
    c.get_all_connections(&mut out);
    assert_eq!(out.len(), 4);
    assert_eq!(out.iter().map(|k| k.get_type()).collect::<Vec<_>>(), [2, 1, 1, 1]);
}

/// Behaviour: a point-of-interest type the city does not have leaves the caller's list unchanged; a present type
/// replaces it.
/// Why: the original assigns only when it finds the type, and the region screen relies on the list it passed in.
#[test]
fn points_of_interest_of_a_missing_type_leave_the_list() {
    let c = RegionalCity::new();
    let p = RegionalCity_PointOfInterest { x: 1.0, y: 2.0, z: 3.0 };
    let mut out = vec![p, p];
    c.get_points_of_interest(RegionalCity_PointOfInterestType::AIRPORT, &mut out);
    assert_eq!(out.len(), 2);
    c.data.borrow_mut().points_of_interest.insert(RegionalCity_PointOfInterestType::AIRPORT, Vec::new());
    c.get_points_of_interest(RegionalCity_PointOfInterestType::AIRPORT, &mut out);
    assert!(out.is_empty());
}

/// Behaviour: a saved city keeps a giant footprint, a negative position, extreme mayor ratings, a negative
/// treasury and a full serial number through a write and a read.
/// Why: the record is the only copy of a neighbour's summary; any field it cannot carry is lost from the region.
#[test]
fn save_round_trip_keeps_giant_and_extreme_values() {
    for (size, pos, rating) in [((16, 16), (-3, 40), i8::MIN), ((10, 6), (0, -1), i8::MAX), ((1, 1), (15, 15), 0)] {
        let src = sample(1);
        {
            let mut d = src.data.borrow_mut();
            (d.size_x, d.size_y) = size;
            (d.tile_x, d.tile_y) = pos;
            d.mayor_rating = rating;
            d.budget = -9_999_999.5;
            d.income = -1.0;
            d.city_serial_number = u32::MAX;
            d.population = i32::MAX;
        }
        let (ok, c) = read(bytes_of(&src));
        assert!(ok);
        let d = c.data.borrow();
        assert_eq!((d.size_x, d.size_y), size);
        assert_eq!((d.tile_x, d.tile_y), pos);
        assert_eq!(c.get_mayor_rating(), i32::from(rating));
        assert_eq!((d.budget, d.income), (-9_999_999.5, -1.0));
        assert_eq!(d.city_serial_number, u32::MAX);
        assert_eq!(d.population, i32::MAX);
    }
}

/// Behaviour: the difficulty is saved in one byte, so a level of 258 reads back as 2.
/// Why: the original writes `(u8)difficulty`; the port keeps the same truncation so saves stay byte-identical.
#[test]
fn difficulty_is_saved_in_one_byte() {
    let src = sample(1);
    src.data.borrow_mut().difficulty_level = 258;
    let (ok, c) = read(bytes_of(&src));
    assert!(ok);
    assert_eq!(c.get_difficulty_level(), 2);
}

/// Behaviour: a record with fewer than twelve tax rates is read, and the rates it does not hold keep their
/// previous values.
/// Why: the count is a bound, not a fixed size; older records with fewer rates must still load.
#[test]
fn fewer_tax_rates_leave_the_rest_unchanged() {
    let bytes = bytes_of(&sample(1));
    // The tax-rate count sits after the head and the three one-entry population maps.
    let head =
        2 + 7 * 4 + 4 + 1 + 1 + 1 + 4 + 4 * 4 + 4 + 1 + [4, 4, 5, 4, 4, 4, 4].iter().sum::<usize>() + 7 * 4 + 3 * 4 + 4;
    let tax = head + 3 * 12;
    assert_eq!(u32::from_le_bytes(bytes[tax..tax + 4].try_into().unwrap()), 12);
    let mut b = bytes.clone();
    b[tax..tax + 4].copy_from_slice(&3u32.to_le_bytes());
    b.drain(tax + 4 + 3 * 4..tax + 4 + 12 * 4);
    let (ok, c) = read(b);
    assert!(ok);
    let rates = c.data.borrow().tax_rates;
    assert_eq!(rates[0], 9.0);
    assert_eq!(rates[1..], [7.0; 11]);
    let mut zero = bytes.clone();
    zero[tax..tax + 4].copy_from_slice(&0u32.to_le_bytes());
    zero.drain(tax + 4..tax + 4 + 12 * 4);
    let (ok, c) = read(zero);
    assert!(ok);
    assert_eq!(c.data.borrow().tax_rates, [7.0; 12]);
}

/// Behaviour: a record of a newer version (14) is refused before any field is touched; an empty or too-short
/// record is refused.
/// Why: a save from a newer game must not half-overwrite the summary the region already shows.
#[test]
fn newer_or_empty_records_are_refused_untouched() {
    let c = RegionalCity::new();
    c.data.borrow_mut().population = 77;
    let before = c.data.borrow().clone();
    let mut b = bytes_of(&sample(1));
    b[..2].copy_from_slice(&14u16.to_le_bytes());
    assert!(!c.read_stream(&BytesIStream::new(b)));
    assert_eq!(*c.data.borrow(), before);
    assert!(!RegionalCity::new().read(&[]));
    assert!(!RegionalCity::new().read(&[1, 0]));
    assert!(!RegionalCity::new().read(&[1, 0, 13, 0]));
}

/// Behaviour: the record stream reads little-endian values; a read past the end fails, leaves its destination
/// alone and makes every later read fail too, even one that would fit.
/// Why: the reader checks the error once per block, so the error must be sticky or a truncated record could be
/// read as a shorter valid one.
#[test]
fn record_stream_errors_are_sticky() {
    let s = BytesIStream::new(vec![0x34, 0x12, 0xff, 0xff, 0xff, 0x7f, 9]);
    let mut a = 0u16;
    assert!(s.get_uint16(&mut a));
    assert_eq!(a, 0x1234);
    let mut b = 0i32;
    assert!(s.get_sint32(&mut b));
    assert_eq!(b, i32::MAX);
    let mut c = 55u32;
    assert!(!s.get_uint32(&mut c));
    assert_eq!(c, 55, "the destination is left alone");
    assert!(s.get_error());
    let mut d = 0u8;
    assert!(!s.get_uint8(&mut d), "one byte is left, but the error is sticky");
    assert!(!s.skip(0));
}

/// Behaviour: a string longer than the bytes left fails; a C string that does not fit the caller's buffer (with
/// its terminator) fails with length 0; `get_void` copies exactly the requested bytes.
/// Why: names come from untrusted saves; a bad length must fail the read instead of slicing past the record.
#[test]
fn record_stream_string_bounds() {
    let mut rec = 100u32.to_le_bytes().to_vec();
    rec.extend_from_slice(b"abc");
    let s = BytesIStream::new(rec);
    let mut out = EngineString::from_str("kept");
    assert!(!s.get_gz_str(&mut out));
    assert_eq!(out.as_str(), "kept");
    assert!(s.get_error());

    let mut rec = 3u32.to_le_bytes().to_vec();
    rec.extend_from_slice(b"abc");
    let s = BytesIStream::new(rec.clone());
    let mut buf = [0xffu8; 3];
    assert_eq!(s.get_rz_char_str(&mut buf), 0, "3 bytes plus the terminator do not fit in 3");
    let s = BytesIStream::new(rec);
    let mut buf = [0xffu8; 4];
    assert_eq!(s.get_rz_char_str(&mut buf), 3);
    assert_eq!(&buf, b"abc\0");

    let s = BytesIStream::new(vec![1, 2, 3, 4, 5]);
    let mut v = [0u8; 4];
    assert!(s.get_void(&mut v));
    assert_eq!(v, [1, 2, 3, 4]);
    assert!(!s.get_void(&mut v));
}

/// Behaviour: init subscribes the city to its five messages once, a second init does nothing, and shutdown
/// unsubscribes it and empties its connections and both deal lists; shutting down an uninitialised city keeps
/// them.
/// Why: a regional city stays alive across city sessions; a double subscription would run each handler twice.
#[test]
fn init_and_shutdown_manage_subscriptions_and_lists() {
    let _services = Services;
    let ms2 = MessageServer2::new();
    ctx().set_ms2(Some(ms2.clone() as Rc<dyn MessageServer2Interface>));
    let subscribed = || {
        let (by_type, _, _) = ms2.census_notifications().unwrap();
        by_type.iter().filter(|(_, targets)| !targets.is_empty()).count()
    };
    let c = RegionalCity::new();
    c.connections.borrow_mut().push(NeighborConnection::new());
    c.deals.borrow_mut().push(NeighborDeal::new());
    c.local_deals.borrow_mut().push(NeighborDeal::new());
    assert!(RegionalCityInterface::shutdown(&*c));
    assert_eq!(c.connections.borrow().len(), 1, "an uninitialised city keeps its lists");
    assert!(RegionalCityInterface::init(&*c));
    assert!(RegionalCityInterface::init(&*c));
    assert_eq!(subscribed(), 5);
    assert!(RegionalCityInterface::shutdown(&*c));
    assert_eq!(subscribed(), 0);
    assert!(c.connections.borrow().is_empty() && c.deals.borrow().is_empty() && c.local_deals.borrow().is_empty());
    assert!(RegionalCityInterface::shutdown(&*c));
}

/// Behaviour: on the load-end message, and on the post-shutdown message when no city is loaded, the local deals
/// are moved onto the deal list, taken from the back.
/// Why: local deals live apart only while their city is open; once it closes they must be saved with the others.
#[test]
fn load_end_and_post_shutdown_merge_local_deals() {
    for id in [<msg::LoadCityEnd as MessageId>::ID, <msg::CityPostShutdown as MessageId>::ID] {
        let c = RegionalCity::new();
        let (kept, a, b) = (NeighborDeal::new(), NeighborDeal::new(), NeighborDeal::new());
        c.deals.borrow_mut().push(kept.clone());
        c.local_deals.borrow_mut().extend([a.clone() as Rc<dyn NeighborDealInterface>, b.clone()]);
        let m = StandardMessage::with_type(id) as MessageRef;
        assert!(MessageTarget2Interface::do_message(&*c, &m));
        assert!(c.local_deals.borrow().is_empty());
        let order: Vec<*const ()> = c.deals.borrow().iter().map(|d| Rc::as_ptr(d).cast::<()>()).collect();
        let want: Vec<*const ()> = [&kept, &b, &a].iter().map(|d| Rc::as_ptr(d).cast::<()>()).collect();
        assert_eq!(order, want, "message {id:#x}");
    }
}

/// Behaviour: each trade deal type adds its amount to one commodity: types e0/e1 water (1), e2/e3 power (2),
/// e4/e5 garbage (3); an even type is an import for the city that is not on the other side and an export for the
/// one that is, an odd type the reverse. Deals of other types, with a suspended or pending flag, or without a city
/// on the other side are ignored.
/// Why: both cities of a deal hold a copy, and each must book the same deal on opposite sides of its balance.
#[test]
fn import_export_deals_book_each_commodity_on_the_right_side() {
    let me = RegionalCity::new();
    let other = RegionalCity::new();
    let _services = region_with(&me, &other);
    for t in 0..6 {
        // The other side is the neighbour at (1, 0): even types import, odd types export.
        me.update_import_export_deal(&*deal(DEAL_FIRST + t, 10 + t, (1, 0), 1));
        // The other side is this city at (0, 0): the sides flip.
        me.update_import_export_deal(&*deal(DEAL_FIRST + t, 100 + t, (0, 0), 1));
    }
    let side = |k: i32| (me.get_imported(k), me.get_exported(k));
    assert_eq!(side(1), (10.0 + 101.0, 11.0 + 100.0));
    assert_eq!(side(2), (12.0 + 103.0, 13.0 + 102.0));
    assert_eq!(side(3), (14.0 + 105.0, 15.0 + 104.0));
    let before = me.data.borrow().commodities.clone();
    for ignored in [
        deal(DEAL_FIRST + 6, 1, (1, 0), 1),
        deal(DEAL_FIRST - 1, 1, (1, 0), 1),
        deal(DEAL_FIRST, 1, (1, 0), 0x81),
        deal(DEAL_FIRST, 1, (1, 0), 0x04),
        deal(DEAL_FIRST, 1, (9, 9), 1),
    ] {
        me.update_import_export_deal(&*ignored);
    }
    assert_eq!(me.data.borrow().commodities, before);
}

/// Behaviour: recomputing the imports and exports resets commodities 1 to 3 and sums both deal lists; other
/// commodities keep their values; with no city open, setting the local deals keeps none of them.
/// Why: the totals are rebuilt from the deals on every update, so stale totals must never accumulate.
#[test]
fn update_import_export_rebuilds_the_totals_from_both_lists() {
    let me = RegionalCity::new();
    let other = RegionalCity::new();
    let _services = region_with(&me, &other);
    for k in 1..=4 {
        me.set_imported(k, 1000.0);
        me.set_exported(k, 1000.0);
    }
    me.deals.borrow_mut().push(deal(DEAL_FIRST, 5, (1, 0), 1));
    me.local_deals.borrow_mut().push(deal(DEAL_FIRST + 3, 7, (1, 0), 1));
    assert!(me.update_import_export());
    assert_eq!((me.get_imported(1), me.get_exported(1)), (5.0, 0.0));
    assert_eq!((me.get_imported(2), me.get_exported(2)), (0.0, 7.0));
    assert_eq!((me.get_imported(3), me.get_exported(3)), (0.0, 0.0));
    assert_eq!((me.get_imported(4), me.get_exported(4)), (1000.0, 1000.0));
    let mut given: Vec<Rc<dyn NeighborDealInterface>> = vec![deal(DEAL_FIRST, 1, (1, 0), 1)];
    assert!(me.set_local_deals(&mut given));
    assert_eq!(given.len(), 1, "without an open city the given list is left alone");
    let mut out = Vec::new();
    assert!(me.get_local_deals(&mut out));
    assert!(out.is_empty());
    assert_eq!((me.get_imported(2), me.get_exported(2)), (0.0, 0.0));
}

/// Behaviour: changes on the west edge (x < 0) sort first, then the north edge (z < 0), then the cities past the
/// east column, then the rest; on one edge the smaller x comes first and, for equal x, the smaller z.
/// Why: symmetric connections are rebuilt in this order, and the alternating bits depend on it.
#[test]
fn connection_changes_sort_along_the_edges() {
    let _services = Services;
    ctx().set_city(Some(Rc::new(CountCity(64)) as Rc<dyn CityInterface>));
    let cc = |x: i32, z: i32| ConnectionChange { conn_type: 1, x, z, flag: true };
    let mut v = vec![cc(5, 64), cc(64, 3), cc(3, -1), cc(-1, 9), cc(-1, 2), cc(1, -1), cc(64, 1), cc(2, 64)];
    framework::libcxx::sort(&mut v, order_along_edge);
    assert_eq!(v, vec![cc(-1, 2), cc(-1, 9), cc(1, -1), cc(3, -1), cc(64, 1), cc(64, 3), cc(2, 64), cc(5, 64)]);
    assert!(!order_along_edge(&cc(-1, 2), &cc(-1, 2)), "equal changes are not ordered");
}

/// Behaviour: on a giant city (256 cells a side) the edge cells of a change follow the larger counts: the last
/// column is 255 and the inside test uses 256.
/// Why: the edge rectangle is where the symmetric connection is rebuilt; a 64-cell assumption would rebuild it in
/// the middle of a giant city.
#[test]
fn edge_cells_follow_giant_cell_counts() {
    let cc = |x: i32, z: i32| ConnectionChange { conn_type: 1, x, z, flag: true };
    assert_eq!(connection_edge_cells(&cc(255, 256), 256, 256), ([255, 255, 255, 253], 24));
    assert_eq!(connection_edge_cells(&cc(256, 100), 256, 256), ([255, 253, 100, 100], 16));
    assert_eq!(connection_edge_cells(&cc(0, 0), 256, 128), ([0, 0, 127, 125], 24));
    assert_eq!(connection_edge_cells(&cc(-1, -1), 256, 256), ([0, 2, -1, -1], 0), "x < 0 wins over z < 0");
}

/// Behaviour: negative and out-of-range connection types never count in the alternating first pass.
/// Why: the type is tested as unsigned, so a negative type is a huge one and must not index the alternating bits.
#[test]
fn symmetric_bits_ignore_negative_and_large_types() {
    let cc = |t: i32| ConnectionChange { conn_type: t, x: -1, z: 0, flag: true };
    let v = [cc(-1), cc(i32::MIN), cc(13), cc(32), cc(3)];
    let (remove, flag) = symmetric_connection_bits(&v, 64, 0);
    assert_eq!(remove, vec![true, true, true, true, false]);
    assert_eq!(flag, vec![false, false, false, false, true]);
}
