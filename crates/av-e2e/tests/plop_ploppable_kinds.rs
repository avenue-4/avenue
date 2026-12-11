//! Plopping one lot of each ploppable kind (bus stop, subway station, park, plaza, police,
//! clinic, power, water) through the catalog and the place-lot tool. Each click must leave the
//! lot in the city and keep the game running. Boots its own game and skips without game data.

use av_e2e::read::Area;
use av_e2e::{Btn, Menu, e2e_test, ids, original};

/// Lot configuration ids of the ploppables (scenarios/lua/catalog.lua).
const KINDS: &[(&str, (Menu, u32))] = &[
    ("bus stop", (Menu::Transit, 0x0500_0001)),
    ("subway station", (Menu::Transit, 0x0500_0002)),
    ("playground", ids::lot::PLAYGROUND),
    ("plaza", (Menu::Parks, 0x4a63_5ad2)),
    ("police kiosk", ids::lot::POLICE_KIOSK),
    ("clinic", (Menu::Health, 0x2a27_35a0)),
    ("wind power", ids::lot::WIND_POWER),
    ("water tower", ids::lot::WATER_TOWER),
];

e2e_test!(
    /// Each ploppable kind clicked on free flat land becomes a lot of that configuration.
    /// Placing a lot reads the new lot's building right after the default lot is constructed, without a null check.
    fn every_ploppable_kind_plops(g) {
        let place = original!(
            "cSC4ViewInputControlPlaceLot::PlaceLot",
            "a successful ConstructDefaultLot leaves a building on the lot; PlaceLot uses it for the aura and the pipe/subway connections"
        );
        g.load_template(av_e2e::Template::FlatEmpty)?;
        g.setup().funds(5_000_000)?;
        g.show_cells(4, 4, 60, 20)?;
        for (i, (name, it)) in KINDS.iter().enumerate() {
            let x = 8 + 7 * i32::try_from(i).expect("few kinds");
            let z = 12;
            g.pick_item(*it)?;
            g.ensure(
                g.current_tool().as_deref() == Some(ids::tool::PLACE_LOT),
                format!("{place}: the tool is {:?} after picking the {name}", g.current_tool()),
            )?;
            g.map_click(x, z, Btn::Left)?;
            g.cancel()?;
            g.frames(2);
            let lots = g.city().lots_in(Area::new(x - 3, z - 3, x + 3, z + 3))?;
            g.ensure(
                lots.iter().any(|l| l.config == it.1),
                format!(
                    "{place}: no {name} lot 0x{:08x} near ({x}, {z}); lots there: {:?}",
                    it.1,
                    lots.iter().map(|l| (l.config, l.x, l.z)).collect::<Vec<_>>()
                ),
            )?;
        }
        g.check_invariants()
    }
);

e2e_test!(
    /// Bus stops beside a road at each of the four rotations, on both sides of the road.
    fn bus_stops_beside_a_road_at_every_rotation(g) {
        let place = original!(
            "cSC4ViewInputControlPlaceLot::PlaceLot",
            "a rotated lot is placed with its facing; the building the lot gets is read back by GetBuilding"
        );
        let bus = (Menu::Transit, 0x0500_0001);
        g.load_template(av_e2e::Template::FlatEmpty)?;
        g.setup().funds(5_000_000)?;
        g.show_cells(4, 4, 40, 30)?;
        g.pick_net(av_e2e::Net::Road)?;
        g.drag_cells(&[(6, 16), (36, 16)])?;
        g.cancel()?;
        for rot in 0..4 {
            for (k, z) in [15, 17].into_iter().enumerate() {
                let x = 8 + 7 * rot + 3 * i32::try_from(k).expect("two sides");
                g.pick_item(bus)?;
                for _ in 0..rot {
                    g.key("end")?;
                }
                g.map_click(x, z, Btn::Left)?;
                g.cancel()?;
                g.frames(2);
                let lots = g.city().lots_in(Area::new(x - 1, z - 1, x + 1, z + 1))?;
                g.ensure(
                    lots.iter().any(|l| l.config == bus.1),
                    format!(
                        "{place}: no bus stop near ({x}, {z}) at rotation {rot}; lots there: {:?}",
                        lots.iter().map(|l| (l.config, l.x, l.z)).collect::<Vec<_>>()
                    ),
                )?;
            }
        }
        g.check_invariants()
    }
);
