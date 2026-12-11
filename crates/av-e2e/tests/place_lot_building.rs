//! Every lot the place-lot tool plops must come out with a building. Boots its own game and skips
//! without game data.

use av_e2e::read::Area;
use av_e2e::{Btn, Menu, e2e_test, ids, original};

/// One lot of each kind, by configuration id (scenarios/lua/catalog.lua). The subway station is
/// the kind that also gets a connection occupant, so it is included besides the kinds the guard
/// in `finish_placed_lot_building` mentions (bus stop, park, plaza).
const KINDS: &[(&str, (Menu, u32))] = &[
    ("small park (playground)", ids::lot::PLAYGROUND),
    ("plaza", (Menu::Parks, 0x4a63_5ad2)),
    ("bus stop", (Menu::Transit, 0x0500_0001)),
    ("subway station", (Menu::Transit, 0x0500_0002)),
    ("fire station", (Menu::Fire, 0xa9dd_1e4c)),
    ("school", (Menu::Education, 0x89dd_094e)),
    ("water pump", (Menu::Water, 0x0300_0002)),
];

e2e_test!(
    /// Behaviour: a lot placed through the place-lot tool has a building afterwards.
    /// Why: the original's PlaceLot reads the new lot's building without a null check, and it
    /// never crashes on parks, plazas or bus stops, so every placed lot there has a building. A kind
    /// that comes out with none is a port divergence that the null guard hides.
    fn every_placed_lot_has_a_building(g) {
        let place = original!(
            "cSC4ViewInputControlPlaceLot::PlaceLot",
            "GetBuilding() is dereferenced unchecked after ConstructDefaultLot, so every placed lot has a building"
        );
        g.load_template(av_e2e::Template::FlatEmpty)?;
        g.setup().funds(5_000_000)?;
        g.show_cells(4, 4, 70, 20)?;
        let mut missing = Vec::new();
        for (i, (name, it)) in KINDS.iter().enumerate() {
            let x = 8 + 8 * i32::try_from(i).expect("few kinds");
            let z = 12;
            g.pick_item(*it)?;
            g.map_click(x, z, Btn::Left)?;
            g.cancel()?;
            g.frames(2);
            let lots = g.city().lots_in(Area::new(x - 4, z - 4, x + 4, z + 4))?;
            match lots.iter().find(|l| l.config == it.1) {
                None => missing.push(format!("{name} (exemplar 0x{:08x}): no lot placed near ({x}, {z})", it.1)),
                Some(l) if l.building.is_none() => {
                    missing.push(format!("{name} (exemplar 0x{:08x}): lot at ({}, {}) has no building", it.1, l.x, l.z));
                }
                Some(_) => {}
            }
        }
        g.ensure(
            missing.is_empty(),
            format!("{place}: lots placed without a building: {}", missing.join("; ")),
        )?;
        g.check_invariants()
    }
);
