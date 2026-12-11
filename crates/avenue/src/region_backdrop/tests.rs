use framework::extension::render_scope::{ReadbackScope, ThumbnailScope};
use framework::extension::rules::{RuleSet, publish as publish_rules, reset as reset_rules};

struct BackdropGuard;
impl Drop for BackdropGuard {
    fn drop(&mut self) {
        reset_rules();
    }
}

fn force_backdrop(on: bool) -> BackdropGuard {
    publish_rules(RuleSet { city_backdrop: on, ..Default::default() });
    BackdropGuard
}

use super::*;

fn city(x: i32, y: i32, w: i32, h: i32) -> CityRect {
    CityRect { path: format!("City - {x}_{y}.sc4").into(), x, y, w, h }
}

/// Behaviour: in a row of three small cities the open middle one keeps its walls only on the region's outer edge
/// (north and south) and loses them on the two seams; both neighbours become tiles, nearest first, placed one
/// region cell to either side with their own outer-edge walls and their save paths.
/// Why: the region must read as one landscape across every seam, while its outer edge keeps the original's
/// cross-section wall; the tiles are read from the saves the region view itself uses.
#[test]
fn plan_walls_only_the_outer_edge_and_lists_every_other_city() {
    let topology = RegionTopology::new(&[city(0, 0, 1, 1), city(1, 0, 1, 1), city(2, 0, 1, 1)], (1, 0, 1, 1));
    let (walls, tiles) = plan(&topology);
    assert_eq!(walls.segments, [1, 0, 1, 0], "south and north walled, east and west open");
    assert_eq!(tiles.len(), 2);
    let west = tiles.iter().find(|(t, _)| t.offset_m == [-1024.0, 0.0]).expect("the west city is a tile");
    let east = tiles.iter().find(|(t, _)| t.offset_m == [1024.0, 0.0]).expect("the east city is a tile");
    assert_eq!(west.1, PathBuf::from("City - 0_0.sc4"));
    assert_eq!(east.1, PathBuf::from("City - 2_0.sc4"));
    assert_eq!(west.0.size_m, [1024.0; 2]);
    assert_eq!(west.0.uv_shift, west.0.offset_m);
    // The west city's east side borders the open city; its other three sides are the region's edge.
    assert_eq!(west.0.edge_walls.segments, [1, 0, 1, 1]);
    assert_eq!(east.0.edge_walls.segments, [1, 1, 1, 0]);
}

/// Behaviour: a tile without a save is never read, and a larger neighbour keeps its full size in metres.
/// Why: only a city with a save has records to draw; a large city covers four region cells on a side.
#[test]
fn plan_skips_cities_without_a_save_and_sizes_large_cities() {
    let unsaved = CityRect { path: PathBuf::new(), x: 1, y: 0, w: 1, h: 1 };
    let topology = RegionTopology::new(&[city(0, 0, 1, 1), unsaved, city(0, 1, 4, 4)], (0, 0, 1, 1));
    let (_, tiles) = plan(&topology);
    assert_eq!(tiles.len(), 1);
    assert_eq!(tiles[0].0.size_m, [4096.0; 2]);
    assert_eq!(tiles[0].0.offset_m, [0.0, 1024.0]);
}

/// Behaviour (T3.7): while the region scene is off (mod off, deterministic run, thumbnail, readback) the glue wants
/// no scene, so it never reads the region, never starts the reader and opens nothing; closing a city then is a
/// no-op.
/// Why: the original has no region backdrop; an inactive horizon must read no save and change nothing.
#[test]
fn nothing_read_when_inactive() {
    let cases: [(&str, fn() -> Box<dyn std::any::Any>); 4] = [
        ("mod off", || Box::new(force_backdrop(false))),
        ("deterministic", || Box::new((force_backdrop(true), framework::clock::deterministic_on_this_thread(true)))),
        ("thumbnail", || Box::new((force_backdrop(true), ThumbnailScope::enter()))),
        ("readback", || Box::new((force_backdrop(true), ReadbackScope::enter()))),
    ];
    for (name, enter) in cases {
        let _live = framework::clock::deterministic_on_this_thread(false);
        let _case = enter();
        assert_eq!(wanted_now(), None, "{name}: no region scene is wanted");
        city_opened();
        city_closed();
        assert!(!region_scene::is_open(), "{name}");
        assert_eq!(region_scene::stats(), region_scene::RegionSceneStats::default(), "{name}");
    }
}
