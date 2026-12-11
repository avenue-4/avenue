//! Network lot manager and lot state that needs no city services: configuration defaults, lot object arrays, the configuration lists, lot lookup keys, lot object placement, and the save header.
use super::*;
use crate::fakes::{FakeIStream, FakeNetworkOccupantInterface, FakeOStream};

fn cfg_with(id: u32, piece: i32) -> Rc<NetworkLotConfiguration> {
    let c = NetworkLotConfiguration::new();
    c.id_set(id);
    c.network_piece_id_set(piece);
    c
}

fn as_dyn(c: &Rc<NetworkLotConfiguration>) -> Rc<dyn NetworkLotConfigurationInterface> {
    c.clone()
}

fn objects(n: usize) -> Rc<Vec<Rc<LotConfigObject>>> {
    Rc::new(
        (0..n)
            .map(|i| Rc::new(LotConfigObject { object_id: u32::try_from(i).unwrap(), ..Default::default() }))
            .collect(),
    )
}

fn compatible_cfg() -> Rc<NetworkLotConfiguration> {
    let c = NetworkLotConfiguration::new();
    *c.compatible_bits_60.borrow_mut() = vec![true; 16];
    *c.compatible_bits_78.borrow_mut() = vec![true; 4];
    c
}

// ---- configuration defaults ------------------------------------------------------------

/// Behaviour: a new configuration accepts every cell of a 4 x 4 period, every rotation, any flip and slopes from 0 to 64. Why: the original constructor fills the mask rows with 0x0f, the period with 4, the rotation mask with 15, the flip rule with 0 and the slope bounds with 0 and 64.0.
#[test]
fn new_configuration_defaults() {
    let c = NetworkLotConfiguration::new();
    assert_eq!(c.cell_mask_rows_get(), [0x0f; 4]);
    assert_eq!(c.mask_period_get(), 4);
    assert_eq!(c.rotation_mask_get(), 15);
    assert_eq!(c.flip_rule_get(), 0);
    assert!((c.min_area_slope_get() - 0.0).abs() < f32::EPSILON);
    assert!((c.max_area_slope_get() - 64.0).abs() < f32::EPSILON);
    assert_eq!(c.get_id(), 0);
    assert_eq!(c.get_network_piece_id(), 0);
}

/// Behaviour: the compatibility lists start with 16 and 4 false entries. Why: the original assigns 16 and 4 false booleans, so nothing is compatible until the configuration file says so.
#[test]
fn new_configuration_bit_lists_are_false() {
    let c = NetworkLotConfiguration::new();
    assert_eq!(*c.compatible_bits_60.borrow(), vec![false; 16]);
    assert_eq!(*c.compatible_bits_78.borrow(), vec![false; 4]);
}

/// Behaviour: a new configuration has no objects and an empty name. Why: the original zeroes the object list and the name string.
#[test]
fn new_configuration_is_empty() {
    let c = NetworkLotConfiguration::new();
    assert!(c.get_object_array().is_empty());
    let mut name = EngineString::from_str("x");
    c.get_name(&mut name);
    assert_eq!(name.as_str(), "");
}

/// Behaviour: the id is returned as a signed number and the name is copied out. Why: the original getters return the stored id and copy the string.
#[test]
fn configuration_getters_return_stored_values() {
    let c = NetworkLotConfiguration::new();
    c.id_set(0xffff_fff0);
    *c.name.borrow_mut() = EngineString::from_str("Avenue corner");
    c.network_piece_id_set(-5);
    assert_eq!(c.get_id(), -16);
    assert_eq!(c.get_network_piece_id(), -5);
    let mut name = EngineString::from_str("");
    c.get_name(&mut name);
    assert_eq!(name.as_str(), "Avenue corner");
}

// ---- lot object count and array --------------------------------------------------------

/// Behaviour: a lot without a configuration has zero objects and an empty array. Why: the original returns 0 and a shared empty array when the configuration pointer is null.
#[test]
fn lot_without_configuration_has_no_objects() {
    let lot = NetworkLot::new(None, None);
    assert_eq!(lot.get_lot_configuration_object_count(), 0);
    assert!(lot.get_lot_configuration_object_array().is_empty());
}

/// Behaviour: a lot with a configuration reports the configuration's objects. Why: the original returns the size of the configuration's array.
#[test]
fn lot_reports_configuration_objects() {
    let c = NetworkLotConfiguration::new();
    *c.objects.borrow_mut() = objects(3);
    let lot = NetworkLot::new(None, Some(as_dyn(&c)));
    assert_eq!(lot.get_lot_configuration_object_count(), 3);
    let arr = lot.get_lot_configuration_object_array();
    assert_eq!(arr.iter().map(|o| o.object_id).collect::<Vec<_>>(), vec![0, 1, 2]);
}

/// Behaviour: a lot hands back the occupant it was built with. Why: the lot holds one network occupant pointer.
#[test]
fn lot_returns_its_occupant() {
    let o = FakeNetworkOccupantInterface::new("occ");
    let od: Rc<dyn NetworkOccupantInterface> = o.clone();
    let lot = NetworkLot::new(Some(od.clone()), None);
    assert!(same(&lot.get_network_occupant().unwrap(), &od));
    assert!(NetworkLot::new(None, None).get_network_occupant().is_none());
}

/// Behaviour: a lot made by the manager starts with the next-piece flag clear and configuration id 0. Why: the original zeroes both fields.
#[test]
fn new_lot_flags_are_clear() {
    let lot = NetworkLot::new_inline();
    assert!(!lot.from_next_piece_get());
    assert_eq!(lot.configuration_id_get(), 0);
}

// ---- manager lists ---------------------------------------------------------------------

/// Behaviour: a new manager has no lots, no configurations and no next-piece configuration. Why: the original constructor starts with empty maps and a null pointer.
#[test]
fn new_manager_is_empty() {
    let m = NetworkLotManager::new();
    assert!(m.lots.borrow().is_empty());
    assert!(m.configurations.borrow().is_empty());
    assert!(m.next_piece_configuration.borrow().is_none());
    assert!(!m.initialized_get());
}

/// Behaviour: configurations are grouped by their network piece id, in the order they were added. Why: the original keeps one list per piece id and appends.
#[test]
fn add_configuration_groups_by_piece() {
    let m = NetworkLotManager::new();
    let (a, b, c) = (cfg_with(1, 10), cfg_with(2, 10), cfg_with(3, 20));
    m.add_lot_configuration(&a);
    m.add_lot_configuration(&b);
    m.add_lot_configuration(&c);
    let confs = m.configurations.borrow();
    let l10 = confs.get(&10u32).unwrap();
    assert_eq!(l10.iter().map(|x| x.id_get()).collect::<Vec<_>>(), vec![1, 2]);
    assert_eq!(confs.get(&20u32).unwrap().len(), 1);
    assert!(confs.get(&30u32).is_none());
}

/// Behaviour: the lookup by id finds a configuration in any piece list and answers no for an unknown id. Why: the original walks every list and compares ids.
#[test]
fn lookup_configuration_by_id() {
    let m = NetworkLotManager::new();
    m.add_lot_configuration(&cfg_with(7, 10));
    m.add_lot_configuration(&cfg_with(9, 20));
    let probe = NetworkLotConfiguration::new();
    assert!(m.get_network_lot_configuration_by_id(7, &*probe));
    assert!(m.get_network_lot_configuration_by_id(9, &*probe));
    assert!(!m.get_network_lot_configuration_by_id(8, &*probe));
}

/// Behaviour: the lookup by id on an empty manager answers no. Why: there is no list to walk.
#[test]
fn lookup_configuration_by_id_empty() {
    let m = NetworkLotManager::new();
    let probe = NetworkLotConfiguration::new();
    assert!(!m.get_network_lot_configuration_by_id(0, &*probe));
}

/// Behaviour: the configuration set holds every configuration once, and an old content is dropped. Why: the original clears the output set and inserts each configuration of each list.
#[test]
fn configuration_set_has_every_configuration() {
    let m = NetworkLotManager::new();
    let (a, b) = (cfg_with(1, 10), cfg_with(2, 20));
    m.add_lot_configuration(&a);
    m.add_lot_configuration(&b);
    let stale = cfg_with(99, 1);
    let mut out = BTreeSet::new();
    out.insert(ByAddress(as_dyn(&stale)));
    m.get_network_lot_configuration_set(&mut out);
    assert_eq!(out.len(), 2);
    assert!(out.contains(&ByAddress(as_dyn(&a))));
    assert!(out.contains(&ByAddress(as_dyn(&b))));
}

/// Behaviour: the next-piece configuration is stored, replaced and cleared. Why: the original swaps the pointer, taking the new reference and releasing the old one.
#[test]
fn next_piece_configuration_swaps() {
    let m = NetworkLotManager::new();
    let (a, b) = (cfg_with(1, 10), cfg_with(2, 10));
    let (ad, bd) = (as_dyn(&a), as_dyn(&b));
    m.set_lot_configuration_for_next_piece(Some(&ad));
    assert!(same(m.next_piece_configuration.borrow().as_ref().unwrap(), &ad));
    m.set_lot_configuration_for_next_piece(Some(&ad));
    assert!(same(m.next_piece_configuration.borrow().as_ref().unwrap(), &ad), "same pointer: nothing changes");
    m.set_lot_configuration_for_next_piece(Some(&bd));
    assert!(same(m.next_piece_configuration.borrow().as_ref().unwrap(), &bd));
    m.set_lot_configuration_for_next_piece(None);
    assert!(m.next_piece_configuration.borrow().is_none());
}

// ---- lot lookup and iteration ----------------------------------------------------------

/// Behaviour: lots are found by cell with the key `x << 8 | z`. Why: the original packs the two cell coordinates into one 16-bit key.
#[test]
fn lots_are_keyed_by_cell() {
    let m = NetworkLotManager::new();
    let lot = NetworkLot::new_inline();
    m.lots.borrow_mut().get_or_insert_with(0x0305, || lot.clone());
    assert!(m.get_network_lot(3, 5).is_some());
    assert!(m.get_network_lot(5, 3).is_none());
    assert!(m.get_network_lot(0, 0).is_none());
}

/// Behaviour: the lookup key keeps only 16 bits, so an x of 256 or more wraps onto the same key as x - 256. Why: the original stores the key in an unsigned short.
#[test]
fn lot_key_truncates_to_sixteen_bits() {
    let m = NetworkLotManager::new();
    let lot = NetworkLot::new_inline();
    m.lots.borrow_mut().get_or_insert_with(0x0000, || lot.clone());
    assert!(m.get_network_lot(0x100, 0).is_some(), "x = 256 shifts out of the 16-bit key");
}

fn record(x: u32, z: u32, _lot: &Rc<dyn NetworkLotInterface>, data: *mut c_void) -> bool {
    // SAFETY: the tests pass a pointer to a live `Vec<(u32, u32)>`.
    let seen = unsafe { &mut *data.cast::<Vec<(u32, u32)>>() };
    seen.push((x, z));
    true
}

fn stop_at_first(x: u32, z: u32, lot: &Rc<dyn NetworkLotInterface>, data: *mut c_void) -> bool {
    record(x, z, lot, data);
    false
}

/// Behaviour: iterating an empty manager answers true without calling back. Why: the original returns true when no entry ran.
#[test]
fn iterate_empty_is_true() {
    let m = NetworkLotManager::new();
    let mut seen: Vec<(u32, u32)> = Vec::new();
    assert!(m.iterate_all_network_lots(record, (&raw mut seen).cast()));
    assert!(seen.is_empty());
}

/// Behaviour: the callback gets the cell decoded from each key. Why: the original passes `key >> 8` and `key & 0xff`.
#[test]
fn iterate_decodes_cells() {
    let m = NetworkLotManager::new();
    for key in [0x0102u32, 0x0a0b, 0x2000] {
        let lot = NetworkLot::new_inline();
        m.lots.borrow_mut().get_or_insert_with(key, || lot.clone());
    }
    let mut seen: Vec<(u32, u32)> = Vec::new();
    assert!(m.iterate_all_network_lots(record, (&raw mut seen).cast()));
    seen.sort_unstable();
    assert_eq!(seen, vec![(1, 2), (10, 11), (32, 0)]);
}

/// Behaviour: iteration stops at the first callback that answers false and returns false. Why: the original returns as soon as one callback fails.
#[test]
fn iterate_stops_on_false() {
    let m = NetworkLotManager::new();
    for key in [0x0102u32, 0x0304] {
        let lot = NetworkLot::new_inline();
        m.lots.borrow_mut().get_or_insert_with(key, || lot.clone());
    }
    let mut seen: Vec<(u32, u32)> = Vec::new();
    assert!(!m.iterate_all_network_lots(stop_at_first, (&raw mut seen).cast()));
    assert_eq!(seen.len(), 1);
}

// ---- inserting an occupant -------------------------------------------------------------

/// Behaviour: an occupant whose piece has no configuration and with no next-piece configuration gets no lot. Why: the original returns before it reads the position.
#[test]
fn insert_without_configuration_makes_no_lot() {
    let m = NetworkLotManager::new();
    let o = FakeNetworkOccupantInterface::new("occ");
    o.core.ret("23", 42i32);
    let od: Rc<dyn NetworkOccupantInterface> = o.clone();
    m.do_network_occupant_inserted(&od, 0, 0);
    assert!(m.lots.borrow().is_empty());
}

// ---- compatibility rules that reject before the terrain is asked ----------------------

/// Behaviour: a cell outside the configuration's cell mask is rejected. Why: the original tests bit `x % period` of row `z % period` of the mask first.
#[test]
fn compatible_rejects_cell_outside_mask() {
    let c = compatible_cfg();
    c.cell_mask_rows_set([0b0101; 4]);
    assert!(!NetworkLotManager::is_lot_compatible(&c, 1, 0, 0, 0, 0, false));
    assert!(!NetworkLotManager::is_lot_compatible(&c, 3, 2, 0, 0, 0, false));
}

/// Behaviour: the mask repeats every `period` cells in both directions. Why: the original takes the cell modulo the period.
#[test]
fn compatible_mask_repeats_with_period() {
    let c = compatible_cfg();
    c.cell_mask_rows_set([0, 0x0f, 0, 0]);
    assert!(!NetworkLotManager::is_lot_compatible(&c, 0, 0, 0, 0, 0, false));
    assert!(!NetworkLotManager::is_lot_compatible(&c, 0, 4, 0, 0, 0, false), "row 4 is row 0 again");
    assert!(!NetworkLotManager::is_lot_compatible(&c, 5, 8, 0, 0, 0, false));
}

/// Behaviour: a lot class that the configuration does not list is rejected. Why: the original reads the first compatibility bit list at the lot class index.
#[test]
fn compatible_rejects_unlisted_first_class() {
    let c = compatible_cfg();
    c.compatible_bits_60.borrow_mut()[5] = false;
    assert!(!NetworkLotManager::is_lot_compatible(&c, 0, 0, 5, 0, 0, false));
}

/// Behaviour: a second class that the configuration does not list is rejected. Why: the original reads the second compatibility bit list at the second index.
#[test]
fn compatible_rejects_unlisted_second_class() {
    let c = compatible_cfg();
    c.compatible_bits_78.borrow_mut()[2] = false;
    assert!(!NetworkLotManager::is_lot_compatible(&c, 0, 0, 0, 2, 0, false));
}

/// Behaviour: a rotation that the rotation mask forbids is rejected. Why: the original tests bit `rotation` of the rotation mask.
#[test]
fn compatible_rejects_forbidden_rotation() {
    let c = compatible_cfg();
    c.rotation_mask_set(0b0101);
    assert!(!NetworkLotManager::is_lot_compatible(&c, 0, 0, 0, 0, 1, false));
    assert!(!NetworkLotManager::is_lot_compatible(&c, 0, 0, 0, 0, 3, false));
}

/// Behaviour: flip rule 1 needs a flipped piece. Why: the original rejects an unflipped occupant when the rule is 1.
#[test]
fn compatible_flip_rule_one_rejects_unflipped() {
    let c = compatible_cfg();
    c.flip_rule_set(1);
    assert!(!NetworkLotManager::is_lot_compatible(&c, 0, 0, 0, 0, 0, false));
}

/// Behaviour: flip rule 2 forbids a flipped piece. Why: the original rejects a flipped occupant when the rule is 2.
#[test]
fn compatible_flip_rule_two_rejects_flipped() {
    let c = compatible_cfg();
    c.flip_rule_set(2);
    assert!(!NetworkLotManager::is_lot_compatible(&c, 0, 0, 0, 0, 0, true));
}

/// Behaviour: a default configuration lists no class, so it rejects everything. Why: both compatibility lists start all false.
#[test]
fn default_configuration_rejects_everything() {
    let c = NetworkLotConfiguration::new();
    assert!(!NetworkLotManager::is_lot_compatible(&c, 0, 0, 0, 0, 0, false));
    assert!(!NetworkLotManager::is_lot_compatible(&c, 3, 3, 15, 3, 3, true));
}

// ---- where lot objects are placed ------------------------------------------------------

/// A lot on cell (2, 3), whose occupant has the given rotation and flip, with terrain 10 metres high.
fn lot_on_cell(rotation: i32, flip: bool) -> Rc<NetworkLot> {
    let o = FakeNetworkOccupantInterface::new("occ");
    o.core.on("59", |c| {
        c.out(0, 2);
        c.out(1, 3);
    });
    o.core.ret("24", rotation).ret("25", flip).ret("56", 10.0f32);
    let od: Rc<dyn NetworkOccupantInterface> = o;
    NetworkLot::new(Some(od), None)
}

fn object_at(x: f32, y: f32, z: f32, f2: u8) -> LotConfigObject {
    LotConfigObject { x, y, z, byte_2: f2, ..Default::default() }
}

fn place(lot: &Rc<NetworkLot>, obj: &LotConfigObject) -> ([f32; 3], i32) {
    let mut pos = [0.0; 3];
    let mut rot = 0;
    NetworkLotManager::get_position_for_lot_configuration_object(&**lot, obj, &mut pos, &mut rot);
    (pos, rot)
}

/// Behaviour: with rotation 0 the object is measured from the far corner of the cell. Why: the original puts it at `(cell x * 16 + 16 - x, cell z * 16 + 16 - z)`, and adds the terrain height to `y`.
#[test]
fn placement_rotation_0() {
    let (pos, rot) = place(&lot_on_cell(0, false), &object_at(3.0, 5.0, 7.0, 0));
    assert_eq!(pos, [45.0, 15.0, 57.0]);
    assert_eq!(rot, 0);
}

/// Behaviour: with rotation 1 the object x comes from its z, and its z from the far edge minus its x. Why: the original swaps the axes for a quarter turn.
#[test]
fn placement_rotation_1() {
    let (pos, rot) = place(&lot_on_cell(1, false), &object_at(3.0, 5.0, 7.0, 0));
    assert_eq!(pos, [39.0, 15.0, 61.0]);
    assert_eq!(rot, 1);
}

/// Behaviour: with rotation 2 the object sits at its own offset from the near corner. Why: the original adds the offsets to the cell origin.
#[test]
fn placement_rotation_2() {
    let (pos, rot) = place(&lot_on_cell(2, false), &object_at(3.0, 5.0, 7.0, 0));
    assert_eq!(pos, [35.0, 15.0, 55.0]);
    assert_eq!(rot, 2);
}

/// Behaviour: with rotation 3 the object x is the far edge minus its z, and its z the near edge plus its x. Why: the original mirrors the quarter turn of rotation 1.
#[test]
fn placement_rotation_3() {
    let (pos, rot) = place(&lot_on_cell(3, false), &object_at(3.0, 5.0, 7.0, 0));
    assert_eq!(pos, [41.0, 15.0, 51.0]);
    assert_eq!(rot, 3);
}

/// Behaviour: the object rotation is added to the occupant rotation, modulo 4, when the occupant is not flipped. Why: the original returns `(object rotation + rotation) & 3`.
#[test]
fn placement_adds_object_rotation() {
    let (_, rot) = place(&lot_on_cell(3, false), &object_at(0.0, 0.0, 0.0, 2));
    assert_eq!(rot, 1);
    let (_, rot) = place(&lot_on_cell(0, false), &object_at(0.0, 0.0, 0.0, 3));
    assert_eq!(rot, 3);
}

/// Behaviour: a rotation above 3 puts the object on the world origin column. Why: the original sets x and z to zero for such rotations; only the height comes from the terrain.
#[test]
fn placement_rotation_above_3_is_origin() {
    let (pos, rot) = place(&lot_on_cell(4, false), &object_at(3.0, 5.0, 7.0, 0));
    assert_eq!(pos, [0.0, 15.0, 0.0]);
    assert_eq!(rot, 0);
}

/// Behaviour: a flipped occupant mirrors the object inside its cell along x. Why: the original adds `16 - 2 * (x - cell x * 16)` to x.
#[test]
fn placement_flip_mirrors_x() {
    let (pos, _) = place(&lot_on_cell(0, true), &object_at(3.0, 5.0, 7.0, 0));
    assert_eq!(pos, [35.0, 15.0, 57.0]);
}

/// A lot on cell (2, 3) whose terrain height depends on the position asked: half the x plus a quarter of the z.
fn lot_on_sloped_terrain(rotation: i32, flip: bool) -> Rc<NetworkLot> {
    let o = FakeNetworkOccupantInterface::new("occ");
    o.core.on("59", |c| {
        c.out(0, 2);
        c.out(1, 3);
    });
    o.core.on("56", |c| {
        let (x, z) =
            (f32::from_bits(u32::try_from(c.int(0)).unwrap()), f32::from_bits(u32::try_from(c.int(1)).unwrap()));
        c.ret = crate::fakes::Val::F32(x * 0.5 + z * 0.25);
    });
    o.core.ret("24", rotation).ret("25", flip);
    let od: Rc<dyn NetworkOccupantInterface> = o;
    NetworkLot::new(Some(od), None)
}

/// Behaviour: the object height is its own `y` plus the terrain height at the position before any flip mirror. Why: the original asks the occupant for the altitude at the rotated position, and only afterwards mirrors x for a flipped occupant.
#[test]
fn placement_height_adds_terrain_before_the_flip() {
    // Unflipped: rotation 0 puts (3, 7) at (48 - 3, 64 - 7) = (45, 57); height 22.5 + 14.25.
    let (pos, _) = place(&lot_on_sloped_terrain(0, false), &object_at(3.0, 5.0, 7.0, 0));
    assert_eq!(pos, [45.0, 41.75, 57.0]);
    // Flipped: the height is still sampled at x = 45 (not at the mirrored x = 35, which would give 36.75).
    let (pos, _) = place(&lot_on_sloped_terrain(0, true), &object_at(3.0, 5.0, 7.0, 0));
    assert_eq!(pos, [35.0, 41.75, 57.0]);
}

/// Behaviour: a flipped occupant takes the object rotation from the flipped-rotation table, indexed by the object rotation and the occupant rotation. Why: the original reads kFlippedRotation[object rotation][occupant rotation] (rows 0 3 2 1 / 3 2 1 0 / 2 1 0 3 / 1 0 3 2) instead of adding them.
#[test]
fn placement_flipped_rotation_uses_the_table() {
    let (_, rot) = place(&lot_on_cell(0, true), &object_at(0.0, 0.0, 0.0, 1));
    assert_eq!(rot, 3);
    let (_, rot) = place(&lot_on_cell(2, true), &object_at(0.0, 0.0, 0.0, 3));
    assert_eq!(rot, 3);
    let (_, rot) = place(&lot_on_cell(3, true), &object_at(0.0, 0.0, 0.0, 2));
    assert_eq!(rot, 3);
    let (_, rot) = place(&lot_on_cell(1, true), &object_at(0.0, 0.0, 0.0, 0));
    assert_eq!(rot, 3);
    let (_, rot) = place(&lot_on_cell(2, true), &object_at(0.0, 0.0, 0.0, 0));
    assert_eq!(rot, 2);
}

// ---- save header -----------------------------------------------------------------------

/// Behaviour: an empty manager saves the version, an empty lot list and an empty effect list. Why: the original writes the 16-bit version 2, a 32-bit lot count, then a 32-bit effect count.
#[test]
fn write_empty_manager() {
    let m = NetworkLotManager::new();
    let os = FakeOStream::new("os");
    let w16: Rc<RefCell<Vec<u64>>> = Rc::default();
    let w32: Rc<RefCell<Vec<u64>>> = Rc::default();
    let (a, b) = (w16.clone(), w32.clone());
    os.core.on("7", move |c| a.borrow_mut().push(c.int(0)));
    os.core.on("9", move |c| b.borrow_mut().push(c.int(0)));
    assert!(m.write_impl(&*os));
    assert_eq!(*w16.borrow(), vec![2]);
    assert_eq!(*w32.borrow(), vec![0, 0]);
}

/// Behaviour: a save with another version is refused. Why: the original reads the 16-bit version and fails unless it is 2; version 3 is the record of a city wider than 256 cells.
#[test]
fn read_rejects_other_versions() {
    for v in [0u64, 1, 4, 0xffff] {
        let m = NetworkLotManager::new();
        let is = FakeIStream::new("is");
        is.core.on("7", move |c| c.out(0, v));
        assert!(!m.read_impl(&*is), "version {v}");
        assert!(m.lots.borrow().is_empty());
    }
}

/// Behaviour: a version 2 save with no lots and no effects loads as an empty manager. Why: the original reads two counts of zero and succeeds when the stream has no error.
#[test]
fn read_empty_version_2() {
    let m = NetworkLotManager::new();
    let is = FakeIStream::new("is");
    is.core.on("7", |c| c.out(0, 2));
    is.core.on("9", |c| c.out(0, 0));
    assert!(m.read_impl(&*is));
    assert!(m.lots.borrow().is_empty());
    assert!(m.visual_effects.borrow().is_empty());
}

/// Behaviour: a stream error makes the read fail even for an empty save. Why: the original returns the opposite of the stream error flag.
#[test]
fn read_fails_on_stream_error() {
    let m = NetworkLotManager::new();
    let is = FakeIStream::new("is");
    is.core.on("7", |c| c.out(0, 2));
    is.core.on("9", |c| c.out(0, 0));
    is.core.ret("18", true);
    assert!(!m.read_impl(&*is));
}

/// Behaviour: in a city wider than 256 cells the key of cell (256, 0) is not the key of cell (0, 0), and the lots at the two
/// cells stay apart. Why: with the vanilla 8-bit shift, column 256 packs to the same key as column 0.
#[test]
fn lot_keys_in_a_512_city_do_not_alias_cell_zero() {
    let m = NetworkLotManager::new();
    m.set_city_size(512);
    assert_ne!(m.cell_key(256, 0), m.cell_key(0, 0));
    assert_ne!(m.cell_key(300, 300), m.cell_key(44, 44));
    for (x, z) in [(0, 0), (256, 0), (300, 300), (511, 511)] {
        assert_eq!(m.key_cell(m.cell_key(x, z)), (x, z));
    }
    m.lots.borrow_mut().insert(m.cell_key(256, 0), NetworkLot::new_inline());
    assert!(m.get_network_lot(0, 0).is_none());
    assert!(m.get_network_lot(256, 0).is_some());
}

/// Behaviour: up to 256 cells the keys are the vanilla `x << 8 | z`, so every set of keys iterates in the same order.
#[test]
fn lot_keys_up_to_256_cells_are_vanilla() {
    for size in [64, 256] {
        let m = NetworkLotManager::new();
        m.set_city_size(size);
        for (x, z) in [(0, 0), (1, 0), (0, 1), (17, 200), (255, 255)] {
            assert_eq!(m.cell_key(x, z), (x << 8 | z).cast_unsigned());
            assert_eq!(m.key_cell(m.cell_key(x, z)), (x, z));
        }
    }
}
