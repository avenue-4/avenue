//! The flora simulator's pure helpers, its constructor values, and the registry of static flora data: how types are added, linked, grouped in families and looked up.
use super::*;

/// Empties the shared flora tables before and after a test, so tests do not see each other's types.
struct Clean;

fn reset() {
    global_init();
    STATIC_FLORA_DATA_MAP.with(|m| m.borrow_mut().clear());
    STATIC_INITIALIZED.with(|b| b.set(false));
}

impl Clean {
    fn new() -> Clean {
        reset();
        Clean
    }
}

impl Drop for Clean {
    fn drop(&mut self) {
        reset();
    }
}

/// Static flora data of type `key` that links to `link` (its `f4`) and belongs to the given families.
fn data(key: u32, link: u32, families: &[u32]) -> Rc<StaticFloraData> {
    let mut d = StaticFloraData::new();
    d.flora_type = key;
    d.dword_4 = link;
    d.values_158 = families.to_vec();
    Rc::new(d)
}

/// Behaviour: the floor trick gives the integer at or below the value, for positive and negative inputs and for exact integers. Why: the original floors with a rounding constant: it rounds (v - 0.5) to nearest even, and adds one when the value equals that result plus one.
#[test]
fn floor_magic_is_floor() {
    let cases = [
        (0.0, 0),
        (0.5, 0),
        (1.0, 1),
        (1.5, 1),
        (2.0, 2),
        (2.5, 2),
        (3.0, 3),
        (3.99, 3),
        (15.0, 15),
        (-0.5, -1),
        (-1.0, -1),
        (-1.5, -2),
    ];
    for (v, want) in cases {
        assert_eq!(floor_magic(v), want, "floor({v})");
    }
}

/// Behaviour: a point above sea level has the index of its height above the sea, scaled and floored. Why: the original multiplies altitude minus sea level by the elevation scale and floors it.
#[test]
fn elevation_index_above_sea() {
    assert_eq!(elevation_index(10.0, 14.5, 1.0, false), 4);
    assert_eq!(elevation_index(10.0, 14.5, 0.5, false), 2);
    assert_eq!(elevation_index(10.0, 10.0, 1.0, false), 0);
}

/// Behaviour: a point below sea level has index 0 unless the type is inverted. Why: the original clamps the index to 0 at the low end.
#[test]
fn elevation_index_below_sea_is_zero() {
    assert_eq!(elevation_index(10.0, 4.0, 1.0, false), 0);
}

/// Behaviour: the index never exceeds 15. Why: the propagation table has 16 elevation rows, and the original clamps to the last.
#[test]
fn elevation_index_is_at_most_fifteen() {
    assert_eq!(elevation_index(0.0, 500.0, 1.0, false), 15);
    assert_eq!(elevation_index(0.0, 15.5, 1.0, false), 15);
    assert_eq!(elevation_index(0.0, 14.5, 1.0, false), 14);
}

/// Behaviour: an inverted type measures depth below the sea instead of height above it. Why: the original swaps the subtraction when the type's inversion flag is set, so water plants prefer lower ground.
#[test]
fn elevation_index_inverted_counts_depth() {
    assert_eq!(elevation_index(10.0, 7.2, 1.0, true), 2);
    assert_eq!(elevation_index(10.0, 14.0, 1.0, true), 0);
}

/// Behaviour: cells visited per month is the cell count divided by the months per pass, then divided by four. Why: the original spreads a pass over its months and takes a quarter of that share: 4096 / 6 = 682, 682 / 4 = 170.
#[test]
fn cells_per_month_values() {
    assert_eq!(cells_per_month(64, 64, 6), 170);
    assert_eq!(cells_per_month(8, 8, 6), 2);
    assert_eq!(cells_per_month(8, 8, 1), 16);
    assert_eq!(cells_per_month(1, 1, 6), 0);
}

/// Behaviour: the seeds per month scale with the city area: seeds times the X size, times the Z size, shifted down 20 bits (a million square metres). Why: the original multiplies by each size in float, truncating in between, so a 1024 m city gets the tunable number itself.
#[test]
fn seeds_per_month_scale_with_the_area() {
    assert_eq!(seeds_per_month(5, 1024.0, 1024.0), 5);
    assert_eq!(seeds_per_month(10, 512.0, 512.0), 2);
    assert_eq!(seeds_per_month(5, 256.0, 256.0), 0);
    assert_eq!(seeds_per_month(8, 2048.0, 2048.0), 32);
}

/// Behaviour: the default static data has the original's 16 numbers: 730 days to mature and to start seeding, 365 between seedings, 2 seeds, radius 128, maximum ages 1460 and 1560, and so on. Why: they are what the flora simulator uses for a type before its exemplar fills the values in.
#[test]
fn default_static_flora_data_numbers() {
    let mut d = StaticFloraData::new();
    FloraSimulator::make_default_static_flora_data(&mut d);
    assert_eq!((d.maturity_age, d.seeding_start_age, d.seeding_interval), (730.0, 730.0, 365.0));
    assert_eq!((d.seeds_per_seeding, d.seeding_radius), (2.0, 128.0));
    assert_eq!((d.max_age_24, d.max_age_28, d.float_2c), (1460.0, 1560.0, 0.5));
    assert_eq!((d.min_propagation_score, d.seeding_probability), (0.3, 0.5));
    assert_eq!(
        (d.float_38, d.float_3c, d.float_40, d.float_44, d.float_48, d.float_4c),
        (1.0, 4.0, 3.0, 3.0, 0.0, 0.0)
    );
}

/// Behaviour: the default propagation table is 153 (0.6 of 255) where both the elevation and moisture indices are from 5 to 12, and 0 elsewhere. Why: the original fills a middle square of the 16 by 16 table, so a default plant likes middling ground and moisture.
#[test]
fn default_static_flora_data_table() {
    let mut d = StaticFloraData::new();
    FloraSimulator::make_default_static_flora_data(&mut d);
    for i in 0..16 {
        for j in 0..16 {
            let want = if (5..=12).contains(&i) && (5..=12).contains(&j) { 153 } else { 0 };
            assert_eq!(d.table[i][j], want, "table[{i}][{j}]");
        }
    }
}

/// Behaviour: filling in the defaults also clears the type, the links and the trailing field, and overwrites an old table. Why: the original zeroes the leading fields and the last word and writes every table cell.
#[test]
fn default_static_flora_data_resets_old_values() {
    let mut d = StaticFloraData::new();
    d.flora_type = 9;
    d.dword_4 = 8;
    d.seed_type.set(7);
    d.elevation_inverted = 1;
    d.dword_150 = 5;
    d.table = [[7; 16]; 16];
    FloraSimulator::make_default_static_flora_data(&mut d);
    assert_eq!((d.flora_type, d.dword_4, d.seed_type.get(), d.elevation_inverted, d.dword_150), (0, 0, 0, 0, 0));
    assert_eq!((d.table[0][0], d.table[6][6]), (0, 153));
}

/// Behaviour: a new simulator has flora and seeding both on, a 1 by 1 city with one cell, 6 months per pass, one cell and 5 seeds a month, one day per day and 4 removals a day. Why: these are the constructor's values, kept until Init reads the tunables and the city size.
#[test]
fn constructor_values() {
    let s = FloraSimulator::new();
    assert_eq!((s.flora_enabled(), s.seeding_enabled()), (1, 1));
    assert_eq!((s.seeding_cheat(), s.preserve_flora(), s.init_done()), (0, 0, 0));
    assert_eq!((s.city_size_x(), s.city_size_z()), (1.0, 1.0));
    assert_eq!((s.cell_count_x(), s.cell_count_z()), (1, 1));
    assert_eq!((s.sim_day(), s.months_per_pass()), (0, 6));
    assert_eq!((s.cells_per_month(), s.seeds_per_month()), (1, 5));
    assert_eq!((s.days_per_day(), s.removals_per_day()), (1.0, 4.0));
    assert_eq!((s.day_fraction(), s.burnt_to_remove()), (0.0, 0.0));
    assert_eq!(s.elevation_scale().to_bits(), 0x3da3_d70a);
    assert!(s.burnt.borrow().is_empty());
}

/// Behaviour: the cell iterator starts in mode 1, dirty, with step 1 and the random iterator's state 1. Why: the constructor sets these bytes the same way, so the first monthly pass walks the cells with prime steps.
#[test]
fn constructor_iterator() {
    let s = FloraSimulator::new();
    let it = s.st.borrow().iterator.clone();
    assert_eq!((it.valid, it.flags, it.state, it.step), (1, 1, 1, 1));
}

/// Behaviour: adding static flora data registers the type: it becomes valid, is listed in insertion order, and can be fetched. Why: the original stores it in the type map and appends its key to the type array.
#[test]
fn adding_data_registers_the_type() {
    let _c = Clean::new();
    let s = FloraSimulator::new();
    assert!(s.add_static_flora_data_rc(&data(0x100, 0, &[])));
    assert!(s.add_static_flora_data_rc(&data(0x050, 0, &[])));
    assert!(FloraSimulatorInterface::is_flora_type_valid(&*s, 0x100));
    assert!(FloraSimulatorInterface::is_flora_type_valid(&*s, 0x050));
    assert!(!FloraSimulatorInterface::is_flora_type_valid(&*s, 0x999));
    let mut all = Vec::new();
    FloraSimulatorInterface::get_all_flora_types_vec(&*s, &mut all);
    assert_eq!(all, vec![0x100, 0x050], "insertion order, not key order");
    assert_eq!(FloraSimulatorInterface::get_static_flora_data(&*s, 0x050).unwrap().flora_type, 0x050);
    assert!(FloraSimulatorInterface::get_static_flora_data(&*s, 0x999).is_none());
}

/// Behaviour: adding a type twice is refused the second time and changes nothing. Why: the original returns false when the key is already in the map, before touching the array or the reference count.
#[test]
fn adding_a_duplicate_type_is_refused() {
    let _c = Clean::new();
    let s = FloraSimulator::new();
    let first = data(0x100, 0, &[]);
    assert!(s.add_static_flora_data_rc(&first));
    let again = data(0x100, 0, &[]);
    assert!(!s.add_static_flora_data_rc(&again));
    let mut all = Vec::new();
    FloraSimulatorInterface::get_all_flora_types_vec(&*s, &mut all);
    assert_eq!(all, vec![0x100]);
    assert_eq!(again.ref_count.get(), 1, "the refused data is not referenced");
    assert!(Rc::ptr_eq(&FloraSimulatorInterface::get_static_flora_data(&*s, 0x100).unwrap(), &first));
}

/// Behaviour: the registry takes a reference on the data it stores. Why: the original increments the data's count after storing it, so the map owns one share.
#[test]
fn adding_data_takes_a_reference() {
    let _c = Clean::new();
    let s = FloraSimulator::new();
    let d = data(0x100, 0, &[]);
    assert_eq!(d.ref_count.get(), 1);
    s.add_static_flora_data_rc(&d);
    assert_eq!(d.ref_count.get(), 2);
}

/// Behaviour: a newly added type is its own seed type. Why: the original sets the data's seed type to its own key after storing it.
#[test]
fn a_new_type_seeds_itself() {
    let _c = Clean::new();
    let s = FloraSimulator::new();
    let d = data(0x100, 0x77, &[]);
    s.add_static_flora_data_rc(&d);
    assert_eq!(d.seed_type.get(), 0x100);
}

/// Behaviour: when a type is added whose link names an earlier type's seed type, that earlier type now seeds the new one. Why: the original walks the whole map after the insert, and any entry whose seed type equals the new data's link gets the new key, so a chain of cluster types ends up seeding its newest member.
#[test]
fn a_later_type_takes_over_the_seed_of_its_link() {
    let _c = Clean::new();
    let s = FloraSimulator::new();
    let a = data(0x100, 0, &[]);
    s.add_static_flora_data_rc(&a);
    assert_eq!(a.seed_type.get(), 0x100);
    let b = data(0x200, 0x100, &[]);
    s.add_static_flora_data_rc(&b);
    assert_eq!(a.seed_type.get(), 0x200);
    assert_eq!(b.seed_type.get(), 0x200);
}

/// Behaviour: a type that lists families is added to each family's list, and the families become valid. Why: the original appends the key to the family map entry of every family on the data, creating the entry when missing.
#[test]
fn families_collect_their_types() {
    let _c = Clean::new();
    let s = FloraSimulator::new();
    s.add_static_flora_data_rc(&data(0x100, 0, &[0xf1, 0xf2]));
    s.add_static_flora_data_rc(&data(0x200, 0, &[0xf1]));
    let mut fams = Vec::new();
    FloraSimulatorInterface::get_all_flora_family_types(&*s, &mut fams);
    fams.sort_unstable();
    assert_eq!(fams, vec![0xf1, 0xf2]);
    let mut set = UnorderedSet::<u32>::default();
    assert_eq!(FloraSimulatorInterface::get_flora_types_by_family(&*s, &mut set, 0xf1), 2);
    assert!(set.contains(&0x100u32) && set.contains(&0x200u32));
    assert_eq!(FloraSimulatorInterface::get_flora_types_by_family(&*s, &mut set, 0xf2), 1);
    assert_eq!(FloraSimulatorInterface::get_flora_types_by_family(&*s, &mut set, 0xf9), 0, "an unknown family");
}

/// Behaviour: a family type is valid when it is a family, or failing that when it is a type key. Why: the original looks in the family map first and then in the type map.
#[test]
fn family_validity_falls_back_to_the_type_map() {
    let _c = Clean::new();
    let s = FloraSimulator::new();
    s.add_static_flora_data_rc(&data(0x100, 0, &[0xf1]));
    assert!(FloraSimulatorInterface::is_flora_family_type_valid(&*s, 0xf1));
    assert!(FloraSimulatorInterface::is_flora_family_type_valid(&*s, 0x100));
    assert!(!FloraSimulatorInterface::is_flora_family_type_valid(&*s, 0x555));
}

/// Behaviour: asking for the type list without a buffer gives the count; with a buffer it copies up to the requested count and reports it. Why: the original supports the usual size query, then fill pattern, and never copies more than there are types.
#[test]
fn all_types_size_query_and_copy() {
    let _c = Clean::new();
    let s = FloraSimulator::new();
    for k in [0x10, 0x20, 0x30] {
        s.add_static_flora_data_rc(&data(k, 0, &[]));
    }
    let mut n = 0;
    assert_eq!(FloraSimulatorInterface::get_all_flora_types(&*s, None, &mut n), 3);
    assert_eq!(n, 3);
    let mut buf = [0u32; 8];
    let mut want = 2;
    assert_eq!(FloraSimulatorInterface::get_all_flora_types(&*s, Some(&mut buf[..]), &mut want), 2);
    assert_eq!(&buf[..3], &[0x10, 0x20, 0]);
    let mut want = 9;
    FloraSimulatorInterface::get_all_flora_types(&*s, Some(&mut buf[..]), &mut want);
    assert_eq!(want, 3, "the request is cut down to the number of types");
    assert_eq!(&buf[..3], &[0x10, 0x20, 0x30]);
}

/// Behaviour: the cluster type that follows a pair of related types is the next link after the later one. Why: the original follows each type's link chain until it meets the other; the answer is the link of the type met. With links 0x10 -> 0x20 -> 0x30 -> none, the pair (0x10, 0x20) gives 0x30, in either order.
#[test]
fn advance_cluster_type_follows_the_chain() {
    let _c = Clean::new();
    let s = FloraSimulator::new();
    s.add_static_flora_data_rc(&data(0x10, 0x20, &[]));
    s.add_static_flora_data_rc(&data(0x20, 0x30, &[]));
    s.add_static_flora_data_rc(&data(0x30, 0, &[]));
    s.add_static_flora_data_rc(&data(0x40, 0, &[]));
    assert_eq!(s.advance_cluster_type(0x10, 0x20), 0x30);
    assert_eq!(s.advance_cluster_type(0x20, 0x10), 0x30);
    assert_eq!(s.advance_cluster_type(0x10, 0x30), 0, "the end of the chain has no next link");
    assert_eq!(s.advance_cluster_type(0x10, 0x10), 0x20, "the same type gives its own link");
    assert_eq!(s.advance_cluster_type(0x10, 0x40), 0, "unrelated types");
}
