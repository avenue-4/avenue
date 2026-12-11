//! The left-hand-drive swap in the path transform (entry and exit swapped, points reversed) applies only when `(type | 4) == 5`, i.e. to types 1 and 5.
//! With `GetLanguageRoadDrivingSide` at 0, car paths therefore move to the left, while train, subway, elevated rail and monorail stay right-hand.
//! One-way roads are type 1 and are returned to their signed direction by `RemoveWrongWayPaths`.
use super::*;
use av_iface::FakeNetworkOccupantInterface;

/// The occupant `CreateTransformedCopy` and `RemoveWrongWayPaths` read: rotation 0, no flip, no
/// OccupantInterface (position 0), identity `TransformNode`; one-way data for the one-way case.
#[derive(Default)]
struct Occ {
    one_way_directions: i32,
    active_edges: i32,
}

impl Object for Occ {}

impl FakeNetworkOccupantInterface for Occ {
    fn piece_id(&self) -> i32 {
        0
    }
    fn get_rotation(&self) -> i32 {
        0
    }
    fn get_flip(&self) -> bool {
        false
    }
    fn as_occupant(&self) -> Option<Rc<dyn OccupantInterface>> {
        None
    }
    fn transform_node(&self, _out_vector: &mut Vector3) {}
    fn get_altitude(&self, _x: f32, _z: f32) -> f32 {
        0.0
    }
    fn get_one_way_directions(&self) -> i32 {
        self.one_way_directions
    }
    fn get_active_edges_for_type(&self, _network_type: NetworkManager_eNetworkType) -> i32 {
        self.active_edges
    }
    fn get_active_edges_for_type_no_group(&self, _network_type: NetworkManager_eNetworkType) -> i32 {
        self.active_edges
    }
}

/// `GetLanguageRoadDrivingSide`: false (0) is left-hand drive.
struct Side(bool);
impl av_win::controls::value_support::LanguageUtility for Side {
    fn make_money_string(&self, _v: i64, _o: &mut String, _s: Option<&str>) -> bool {
        unreachable!()
    }
    fn make_number_string(&self, _v: i64, _o: &mut String) -> bool {
        unreachable!()
    }
    fn get_language_road_driving_side(&self) -> bool {
        self.0
    }
}

/// Installs the driving side, the forced switch and the rule values for one test; all restored on drop.
struct Setup {
    _rules: crate::test_support::PublishedRules,
}
impl Setup {
    fn new(right_hand: bool) -> Setup {
        Setup::with_rules(right_hand, framework::extension::RuleSet::default())
    }
    fn with_rules(right_hand: bool, rules: framework::extension::RuleSet) -> Setup {
        let rules = crate::test_support::publish_rules(rules);
        av_win::controls::value_support::set_language_utility(Some(Rc::new(Side(right_hand))));
        Setup { _rules: rules }
    }
}
impl Drop for Setup {
    fn drop(&mut self) {
        av_win::controls::value_support::set_language_utility(None);
    }
}

const A: Vector3 = Vector3 { x: 1.0, y: 0.0, z: -8.0 };
const B: Vector3 = Vector3 { x: 1.0, y: 0.0, z: 8.0 };

/// The path key packs exit, entry << 8, lane << 16 and type << 24.
fn key(ptype: u32, entry: u8, exit: u8) -> u32 {
    u32::from(exit) | u32::from(entry) << 8 | ptype << 24
}

/// One path of `ptype` from edge 0 to edge 2 (A -> B), with elevation (no terrain reads).
fn source(ptype: u32) -> Rc<PathInfo> {
    let pi = PathInfo::new_empty();
    pi.set_use_elevation_flag(true);
    pi.new_path(key(ptype, 0, 2)).expect("new key").points = vec![A, B];
    pi
}

/// The keys and point order after `CreateTransformedCopy` with this occupant.
fn transformed(ptype: u32, occ: &Rc<dyn NetworkOccupantInterface>) -> Rc<dyn PathInfoInterface> {
    source(ptype).create_transformed_copy(Some(occ)).expect("copy")
}

fn only_path(pi: &dyn PathInfoInterface) -> (u32, Vec<Vector3>) {
    let m = pi.get_path_map();
    let keys: Vec<u32> = m.keys().copied().collect();
    assert_eq!(keys.len(), 1, "one path: {keys:x?}");
    (keys[0], pi.get_path_by_key(keys[0], None).expect("path").points)
}

/// Under left-hand drive, car (1) and type 5 paths swap; sim (2), train (3), subway (4), elevated rail (6) and monorail (7) do not.
#[test]
fn left_hand_drive_swaps_only_types_1_and_5() {
    let _s = Setup::new(false);
    let occ: Rc<dyn NetworkOccupantInterface> = Rc::new(Occ::default());
    for ptype in [1, 5] {
        assert_eq!(only_path(&*transformed(ptype, &occ)), (key(ptype, 2, 0), vec![B, A]), "type {ptype}");
    }
    for ptype in [2, 3, 4, 6, 7] {
        assert_eq!(only_path(&*transformed(ptype, &occ)), (key(ptype, 0, 2), vec![A, B]), "type {ptype}");
    }
}

/// Right-hand drive (`GetLanguageRoadDrivingSide` 1) never swaps.
#[test]
fn right_hand_drive_never_swaps() {
    {
        let _s = Setup::new(true);
        let occ: Rc<dyn NetworkOccupantInterface> = Rc::new(Occ::default());
        for ptype in [1, 2, 3, 4, 5, 6, 7] {
            assert_eq!(only_path(&*transformed(ptype, &occ)), (key(ptype, 0, 2), vec![A, B]), "type {ptype}");
        }
    }
}

/// A one-way piece signed 0 -> 2 (forbidden: entry at 2, exit at 0; `kForbiddenEntryBit`, `kForbiddenExitBit`) with edges 0 and 2 active. Under left-hand drive its car path is swapped to 2 -> 0, then `RemoveWrongWayPaths` reverses it back to 0 -> 2 in its pre-swap order: the signed direction wins, and the switch changes nothing.
#[test]
fn one_way_car_path_keeps_the_signed_direction() {
    let one_way =
        Occ { one_way_directions: i32::from(FORBIDDEN_ENTRY_BIT[2] | FORBIDDEN_EXIT_BIT[0]), active_edges: 0b0101 };
    let occ: Rc<dyn NetworkOccupantInterface> = Rc::new(one_way);
    {
        let _s = Setup::new(false);
        let pi = transformed(1, &occ);
        assert_eq!(only_path(&*pi), (key(1, 2, 0), vec![B, A]), "swapped first");
        pi.remove_wrong_way_paths(Some(&occ));
        assert_eq!(only_path(&*pi), (key(1, 0, 2), vec![A, B]), "signed direction");
    }
}

/// Behaviour: the `left_hand_mirrored_path_types` rule decides which path types
/// swap under left-hand drive: a set of car, type 5 and the rail types swaps them all and leaves sim
/// paths, a set of sim paths only swaps them and leaves the car paths, and right-hand drive never swaps whatever the
/// rule; the default rule (types 1 and 5) is the original.
/// Why: port-only (E1 rule `LeftHandMirroredPathTypes`): a mod picks the mirrored path types through the rule
/// values, and with no mod the paths are the original's.
#[test]
fn the_mirroring_rule_picks_the_swapped_path_types() {
    use framework::extension::RuleSet;
    let occ: Rc<dyn NetworkOccupantInterface> = Rc::new(Occ::default());
    let mirrored = |mask: u32| RuleSet { left_hand_mirrored_path_types: mask, ..RuleSet::default() };
    let rail_too = (1 << 1) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 7);
    for (mask, swapped) in [(rail_too, vec![1, 3, 4, 5, 6, 7]), (1 << 2, vec![2]), (0x22, vec![1, 5])] {
        let _s = Setup::with_rules(false, mirrored(mask));
        for ptype in 1..=7 {
            let want =
                if swapped.contains(&ptype) { (key(ptype, 2, 0), vec![B, A]) } else { (key(ptype, 0, 2), vec![A, B]) };
            assert_eq!(only_path(&*transformed(ptype, &occ)), want, "type {ptype}, rule {mask:#x}");
        }
    }
    let _s = Setup::with_rules(true, mirrored(rail_too));
    for ptype in 1..=7 {
        assert_eq!(only_path(&*transformed(ptype, &occ)), (key(ptype, 0, 2), vec![A, B]), "right-hand, type {ptype}");
    }
}
