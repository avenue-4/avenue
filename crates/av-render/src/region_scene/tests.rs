use std::cell::Cell;
use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::Duration;

use crate::test_support::{horizon_on, publish_rules};
use av_region::region_tiles::TileSourceData;
use av_terrain::terrain_view3_d::{EdgeWallMask, with_view_statics};
use framework::extension::render_scope::{ReadbackScope, ThumbnailScope};
use graphic::wgpu_driver::render::retained::is_region_tile_slot;

use super::*;

const KEY: FrameKey = FrameKey { zoom: 5, rotation: 0, night: false };

/// A tile `cells` region cells east of the open city, `distance` cells away.
fn tile(id: u32, cells: f32, distance: f32) -> TileDescriptor {
    let offset = [cells * 1024.0, 0.0];
    TileDescriptor {
        id,
        offset_m: offset,
        size_m: [1024.0; 2],
        edge_walls: EdgeWallMask::NONE,
        uv_shift: offset,
        distance,
    }
}

fn source() -> Arc<TileSourceData> {
    Arc::new(TileSourceData {
        vx: 65,
        vz: 65,
        min_height: 200.0,
        max_height: 400.0,
        sea_level: 250.0,
        ..TileSourceData::default()
    })
}

fn arrival(id: u32) -> TileArrival {
    TileArrival { id, source: Ok(source()) }
}

/// The fake terrain view: the tile id and the zoom it was built for.
type FakeView = (u32, i32);

/// Tiles with an id from this one up are dry ground: their views draw no water.
const DRY_TILES: u32 = 1000;

impl TileView for FakeView {
    fn has_water(&self) -> bool {
        self.0 < DRY_TILES
    }
}

fn builder(
    t: &TileDescriptor,
    _: &TileSourceData,
    zoom: i32,
    _: &TileSources,
    _: Option<FakeView>,
) -> Option<FakeView> {
    Some((t.id, zoom))
}

fn never_spent() -> Duration {
    Duration::ZERO
}

fn always_spent() -> Duration {
    Duration::MAX
}

fn all_visible(_: &TileDescriptor, _: [f32; 2]) -> bool {
    true
}

/// A host that keeps every capture it accepts and records what it was asked.
#[derive(Default)]
struct FakeHost {
    resident: HashSet<u64>,
    decline: bool,
    captures: Vec<(u64, FakeView)>,
    replays: Vec<Vec<u64>>,
    invalidated: Vec<u64>,
}

impl TileHost<FakeView> for FakeHost {
    fn resident(&self, slot: u64) -> bool {
        self.resident.contains(&slot)
    }
    fn capture(&mut self, slot: u64, _: &TileDescriptor, _: [f32; 2], view: &mut FakeView) -> bool {
        self.captures.push((slot, *view));
        if !self.decline {
            self.resident.insert(slot);
        }
        !self.decline
    }
    fn replay(&mut self, tiles: &[(u64, [f32; 2])]) -> usize {
        self.replays.push(tiles.iter().map(|t| t.0).collect());
        tiles.len()
    }
    fn invalidate(&mut self, slot: u64) {
        self.resident.remove(&slot);
        self.invalidated.push(slot);
    }
}

/// A scene over `tiles` with every tile's records arrived.
fn scene(tiles: &[TileDescriptor]) -> SceneCore<FakeView> {
    let mut s = SceneCore::new(tiles.to_vec());
    for t in tiles {
        s.receive(arrival(t.id));
    }
    s
}

fn build_all(s: &mut SceneCore<FakeView>, zoom: i32) -> usize {
    s.build(zoom, Duration::from_secs(1), &mut never_spent, &mut builder)
}

fn frame(s: &mut SceneCore<FakeView>, key: FrameKey, host: &mut FakeHost) -> usize {
    s.frame(key, &all_visible, host, Duration::from_secs(1), &mut never_spent)
}

/// Behaviour: the budget runner always runs one item, then stops once the clock reaches the budget.
/// Why: a frame must make progress even when one tile takes longer than the whole budget, and must not stall the
/// game for every tile at once.
#[test]
fn run_budgeted_takes_at_least_one_and_stops_at_the_budget() {
    let mut queue: VecDeque<u32> = (0..5).collect();
    let mut seen = Vec::new();
    let n = run_budgeted(&mut queue, Duration::from_millis(1), &mut always_spent, |i| seen.push(i));
    assert_eq!((n, seen.as_slice()), (1, [0].as_slice()));
    let n = run_budgeted(&mut queue, Duration::from_millis(1), &mut never_spent, |i| seen.push(i));
    assert_eq!((n, seen), (4, vec![0, 1, 2, 3, 4]));
    assert!(queue.is_empty());
}

/// Behaviour: a box is culled only when all its corners lie beyond one clip plane.
/// Why: a tile partly on screen must be drawn whole; one entirely off screen costs nothing.
#[test]
fn box_visibility_culls_only_boxes_beyond_one_plane() {
    let identity = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    assert!(box_maybe_visible(&identity, [-0.5; 3], [0.5; 3]));
    assert!(box_maybe_visible(&identity, [0.5, -0.5, -0.5], [3.0, 0.5, 0.5]), "straddles the right plane");
    assert!(!box_maybe_visible(&identity, [2.0, -0.5, -0.5], [3.0, 0.5, 0.5]), "wholly right of the view");
    assert!(!box_maybe_visible(&identity, [-0.5, -0.5, 2.0], [0.5, 0.5, 3.0]), "wholly beyond the far plane");
}

/// Behaviour: every tile, zoom, rotation and day or night has its own region-tile slot.
/// Why: a scene is kept per view so turning back to a view replays it; the slots must never be city slots.
#[test]
fn slot_keys_are_region_tile_slots_per_view() {
    let keys: Vec<u64> = [
        KEY.slot(1),
        KEY.slot(2),
        FrameKey { zoom: 4, ..KEY }.slot(1),
        FrameKey { rotation: 1, ..KEY }.slot(1),
        FrameKey { night: true, ..KEY }.slot(1),
    ]
    .into();
    assert!(keys.iter().all(|k| is_region_tile_slot(*k)));
    assert_eq!(keys.iter().collect::<HashSet<_>>().len(), keys.len());
    assert_eq!(FrameKey { rotation: 5, ..KEY }.slot(1), FrameKey { rotation: 1, ..KEY }.slot(1));
}

/// Behaviour: tiles are built nearest first within the frame budget, each visible tile is captured once for a
/// view, and every frame replays all captured tiles in one batch, nearest first.
/// Why: the closest neighbours matter most while loading, and a still view must cost one replay, not new captures.
#[test]
fn tiles_build_nearest_first_and_capture_once_per_view() {
    let mut s = scene(&[tile(1, 3.0, 3.0), tile(2, 1.0, 1.0), tile(3, 2.0, 2.0)]);
    let built = s.build(KEY.zoom, Duration::from_millis(1), &mut always_spent, &mut builder);
    assert_eq!(built, 1);
    assert!(s.is_built(2) && !s.is_built(1) && !s.is_built(3), "the nearest tile first");
    assert_eq!(build_all(&mut s, KEY.zoom), 2);
    let mut host = FakeHost::default();
    assert_eq!(frame(&mut s, KEY, &mut host), 3);
    assert_eq!(host.captures.iter().map(|c| c.0).collect::<Vec<_>>(), vec![KEY.slot(2), KEY.slot(3), KEY.slot(1)]);
    assert_eq!(host.replays, vec![vec![KEY.slot(2), KEY.slot(3), KEY.slot(1)]]);
    assert_eq!(frame(&mut s, KEY, &mut host), 3);
    assert_eq!(host.captures.len(), 3, "a captured view is only replayed");
    assert_eq!(host.replays.len(), 2);
    let stats = s.stats();
    assert_eq!((stats.received, stats.built, stats.captured, stats.replayed), (3, 3, 3, 6));
}

/// Behaviour: once the capture budget is spent no other tile is captured that frame, but every resident tile is
/// still replayed.
/// Why: capturing a whole city's terrain is the expensive step; spreading it over frames keeps the game smooth.
#[test]
fn capture_budget_spreads_captures_over_frames() {
    let mut s = scene(&[tile(1, 1.0, 1.0), tile(2, 2.0, 2.0)]);
    build_all(&mut s, KEY.zoom);
    let mut host = FakeHost::default();
    let spent = |s: &mut SceneCore<FakeView>, host: &mut FakeHost| {
        s.frame(KEY, &all_visible, host, Duration::from_millis(1), &mut always_spent)
    };
    assert_eq!(spent(&mut s, &mut host), 1);
    assert_eq!(spent(&mut s, &mut host), 2);
    assert_eq!(host.captures.len(), 2);
}

/// Behaviour: at a new zoom a tile without a scene for it is rebuilt for that zoom before it is captured; back at a
/// zoom whose scenes are resident, the tiles replay without any build.
/// Why: the surface textures are chosen for the zoom (as the open city's), and a zoom already seen must be instant.
#[test]
fn zoom_change_rebuilds_only_tiles_missing_their_scene() {
    let mut s = scene(&[tile(1, 1.0, 1.0)]);
    build_all(&mut s, 5);
    let mut host = FakeHost::default();
    frame(&mut s, KEY, &mut host);
    let four = FrameKey { zoom: 4, ..KEY };
    assert_eq!(frame(&mut s, four, &mut host), 1, "zoom 5's scene stands in while zoom 4 builds");
    assert_eq!(host.captures.len(), 1);
    assert_eq!(build_all(&mut s, 4), 1);
    assert_eq!(frame(&mut s, four, &mut host), 1);
    assert_eq!(host.captures.last(), Some(&(four.slot(1), (1, 4))));
    assert_eq!(frame(&mut s, KEY, &mut host), 1);
    assert_eq!(build_all(&mut s, 5), 0, "zoom 5's scene is resident: nothing to build");
    assert_eq!(host.captures.len(), 2);
}

/// Behaviour: a tile off screen is neither built nor drawn, nor captured.
/// Why: only what the camera can see costs time and VRAM; the rest waits until it comes into view.
#[test]
fn invisible_tiles_are_neither_built_nor_drawn() {
    let mut s = scene(&[tile(1, 1.0, 1.0), tile(2, 2.0, 2.0)]);
    let mut host = FakeHost::default();
    let only_first = |t: &TileDescriptor, _: [f32; 2]| t.id == 1;
    s.frame(KEY, &only_first, &mut host, Duration::from_secs(1), &mut never_spent);
    assert_eq!(build_all(&mut s, KEY.zoom), 1);
    assert!(s.is_built(1) && !s.is_built(2));
    assert_eq!(s.frame(KEY, &only_first, &mut host, Duration::from_secs(1), &mut never_spent), 1);
    assert_eq!(host.replays, vec![vec![KEY.slot(1)]]);
}

/// Behaviour: a declined capture is not tried again for that view, and a save that could not be read is left out.
/// Why: a tile too large for the VRAM cap or a damaged save must not cost a capture attempt every frame.
#[test]
fn declined_captures_and_failed_reads_are_left_out() {
    let mut s = SceneCore::new(vec![tile(1, 1.0, 1.0), tile(2, 2.0, 2.0)]);
    s.receive(arrival(1));
    s.receive(TileArrival { id: 2, source: Err("damaged".into()) });
    build_all(&mut s, KEY.zoom);
    let mut host = FakeHost { decline: true, ..FakeHost::default() };
    assert_eq!(frame(&mut s, KEY, &mut host), 0);
    assert_eq!(frame(&mut s, KEY, &mut host), 0);
    assert_eq!(host.captures.len(), 1, "declined once, not tried again");
    assert!(host.replays.is_empty());
    let stats = s.stats();
    assert_eq!((stats.received, stats.built, stats.captured, stats.failed), (2, 1, 0, 1));
}

/// Behaviour: when a city arrives, every built tile it touches is built again with the arrived city among its
/// stitch partners and its old scenes are dropped and captured anew; a tile it does not touch keeps its view and its
/// scenes, and a touching tile with no view left has its scenes dropped, so it is built stitched when next drawn.
/// Why: a tile built before its neighbour arrived was lit and registered against nothing on that side; leaving its
/// scene would keep the creased, cracked seam the stitching exists to remove.
#[test]
fn arriving_neighbours_restitch_the_tiles_they_touch() {
    let mut s = SceneCore::new(vec![tile(1, 1.0, 1.0), tile(2, 2.0, 2.0), tile(3, 5.0, 5.0)]);
    s.receive(arrival(1));
    s.receive(arrival(3));
    let mut partners = Vec::new();
    let mut recording = |t: &TileDescriptor, _: &TileSourceData, zoom: i32, sources: &TileSources, _| {
        partners.push((t.id, sources.iter().map(|(d, _)| d.id).collect::<Vec<_>>()));
        Some((t.id, zoom))
    };
    assert_eq!(s.build(KEY.zoom, Duration::from_secs(1), &mut never_spent, &mut recording), 2);
    let mut host = FakeHost::default();
    assert_eq!(frame(&mut s, KEY, &mut host), 2);
    s.receive(arrival(2));
    partners.clear();
    let mut recording = |t: &TileDescriptor, _: &TileSourceData, zoom: i32, sources: &TileSources, _| {
        partners.push((t.id, sources.iter().map(|(d, _)| d.id).collect::<Vec<_>>()));
        Some((t.id, zoom))
    };
    let n = s.build(KEY.zoom, Duration::from_secs(1), &mut never_spent, &mut recording);
    assert_eq!(n, 2, "tile 1 restitched, tile 2 built as the frame wanted it");
    assert_eq!(partners, vec![(1, vec![1, 2, 3]), (2, vec![1, 2, 3])]);
    assert!(host.invalidated.is_empty(), "the old scene stays until the next frame");
    assert_eq!(frame(&mut s, KEY, &mut host), 3);
    assert!(host.invalidated.is_empty(), "the old scene is replaced in place, never dropped first");
    let captured: Vec<u64> = host.captures.iter().map(|c| c.0).collect();
    assert_eq!(captured, vec![KEY.slot(1), KEY.slot(3), KEY.slot(1), KEY.slot(2)]);
    assert_eq!(build_all(&mut s, KEY.zoom), 0, "stitched once");

    // A touching tile whose view was let go keeps showing its outdated scene until it is built and captured again.
    s.tiles[2].view = None;
    s.receive(TileArrival { id: 3, source: Ok(source()) });
    s.tiles[0].view = None;
    s.receive(arrival(2));
    frame(&mut s, KEY, &mut host);
    assert!(s.tiles[0].recapture && host.invalidated.is_empty());
    assert!(host.replays.last().is_some_and(|r| r.contains(&KEY.slot(1))), "never blank");
}

/// Behaviour: the scene asks for a full redraw exactly while a tile the last frame saw can be captured: its terrain
/// view is built for the zoom (or rebuilt, stitched to a city that arrived) and its scene for the view is missing or
/// outdated. It stops once every visible tile is captured, while a tile waits for its records or its build, for an
/// invisible tile, and for a capture the driver declined.
/// Why: tiles are captured and replayed only inside the city's full redraw, and a still camera restores its saved
/// frame instead: neighbours built after that frame never showed until the player zoomed. Idle frames must still cost
/// nothing.
#[test]
fn redraw_wanted_only_while_visible_tiles_wait_for_a_capture() {
    let mut s = SceneCore::new(vec![tile(1, 1.0, 1.0), tile(2, 2.0, 2.0), tile(3, 3.0, 3.0)]);
    assert!(!s.needs_redraw(KEY.zoom), "no frame has seen a tile yet");
    s.receive(arrival(1));
    s.receive(arrival(2));
    s.receive(arrival(3));
    let mut host = FakeHost::default();
    let not_three = |t: &TileDescriptor, _: [f32; 2]| t.id != 3;
    let frame_seen = |s: &mut SceneCore<FakeView>, host: &mut FakeHost, budget_spent: bool| {
        let clock: fn() -> Duration = if budget_spent { always_spent } else { never_spent };
        s.frame(KEY, &not_three, host, Duration::from_millis(1), &mut { clock })
    };
    frame_seen(&mut s, &mut host, false);
    assert!(!s.needs_redraw(KEY.zoom), "seen but not built: a redraw cannot capture anything yet");
    assert_eq!(s.build(KEY.zoom, Duration::from_millis(1), &mut always_spent, &mut builder), 1);
    assert!(s.needs_redraw(KEY.zoom), "tile 1 is built and waits for its capture");
    assert!(!s.needs_redraw(4), "a view built for another zoom cannot be captured for this one");
    frame_seen(&mut s, &mut host, true);
    assert!(!s.needs_redraw(KEY.zoom), "tile 1 captured; tile 2 still waits for its build");
    build_all(&mut s, KEY.zoom);
    assert!(s.needs_redraw(KEY.zoom), "tile 2 built");
    frame_seen(&mut s, &mut host, false);
    assert_eq!(host.captures.iter().map(|c| c.0).collect::<Vec<_>>(), vec![KEY.slot(1), KEY.slot(2)]);
    assert!(!s.needs_redraw(KEY.zoom), "every visible tile is captured: idle frames redraw nothing");
    assert!(!s.is_built(3), "tile 3 is off screen: neither built nor captured");
    frame_seen(&mut s, &mut host, false);
    assert!(!s.needs_redraw(KEY.zoom), "still idle");

    // A city arriving next to a captured tile: once the tile is stitched again, a redraw captures it anew.
    s.receive(arrival(2));
    assert!(!s.needs_redraw(KEY.zoom), "tile 1 waits to be stitched to the arrived city");
    build_all(&mut s, KEY.zoom);
    assert!(s.needs_redraw(KEY.zoom), "tile 1 is stitched and waits for its new capture");
    frame_seen(&mut s, &mut host, false);
    assert!(!s.needs_redraw(KEY.zoom), "captured anew");

    // A declined capture is not tried again, so it asks for no redraw.
    let mut s = scene(&[tile(1, 1.0, 1.0)]);
    let mut declining = FakeHost { decline: true, ..FakeHost::default() };
    frame(&mut s, KEY, &mut declining);
    build_all(&mut s, KEY.zoom);
    assert!(s.needs_redraw(KEY.zoom));
    frame(&mut s, KEY, &mut declining);
    assert!(!s.needs_redraw(KEY.zoom), "declined: no redraw every frame");
}

/// A one-region-cell tile with its north-west corner `x`, `z` metres from the open city's.
fn tile_at(id: u32, x: f32, z: f32) -> TileDescriptor {
    TileDescriptor { offset_m: [x, z], ..tile(id, 0.0, 1.0) }
}

/// Behaviour: the open city's walls stand on every segment until the city across it has a captured scene: a segment
/// opens only where the region leaves it open and a bordering tile was captured; a tile whose save failed, whose
/// capture was declined, or that was never seen keeps its segment walled, and a tile meeting the city only at a
/// corner opens nothing. Segments follow each side's walk order (south x ascending, east z descending).
/// Why: an open segment shows the inside of the open city's volume until the neighbour is drawn in front of it,
/// where the far sides' deep-water box reads as black vertical stripes between the step walls.
#[test]
fn walls_stand_until_the_city_across_is_drawn() {
    const CITY: [u32; 2] = [128, 128];
    let region = EdgeWallMask::ALL.with_side(0, false).with_segment(1, 0, false);
    let mut s = SceneCore::new(vec![
        tile_at(1, 0.0, 2048.0),
        tile_at(2, 1024.0, 2048.0),
        tile_at(3, 2048.0, 1024.0),
        tile_at(4, 2048.0, 2048.0),
        tile_at(5, 2048.0, 0.0),
    ]);
    for id in [1, 3, 4, 5] {
        s.receive(arrival(id));
    }
    s.receive(TileArrival { id: 2, source: Err("damaged".into()) });
    assert_eq!(s.standing_walls(region, CITY), EdgeWallMask::ALL, "nothing drawn yet: every wall stands");
    build_all(&mut s, KEY.zoom);
    let mut host = FakeHost::default();
    let only = |ids: &'static [u32]| move |t: &TileDescriptor, _: [f32; 2]| ids.contains(&t.id);
    s.frame(KEY, &only(&[1, 4]), &mut host, Duration::from_secs(1), &mut never_spent);
    let south_west = EdgeWallMask::ALL.with_segment(0, 0, false);
    assert_eq!(s.standing_walls(region, CITY), south_west, "tile 1 drawn; tile 4 meets the city at a corner only");
    s.frame(KEY, &only(&[3, 5]), &mut host, Duration::from_secs(1), &mut never_spent);
    let east_south = south_west.with_segment(1, 0, false);
    assert_eq!(
        s.standing_walls(region, CITY),
        east_south,
        "tile 3 opens the east side's first walked segment; tile 5 borders a segment the region walls"
    );
    assert_eq!(
        s.standing_walls(EdgeWallMask::ALL, CITY),
        EdgeWallMask::ALL,
        "a drawn tile never opens a segment the region walls"
    );

    // A declined capture keeps the wall.
    let mut s = SceneCore::new(vec![tile_at(1, 0.0, 2048.0)]);
    s.receive(arrival(1));
    build_all(&mut s, KEY.zoom);
    frame(&mut s, KEY, &mut FakeHost { decline: true, ..FakeHost::default() });
    assert_eq!(s.standing_walls(region, CITY), EdgeWallMask::ALL);
}

/// Behaviour: the drawn extent is the open city's rectangle grown by every tile that has a terrain view or a
/// captured scene; a tile whose records have not arrived or could not be read does not count.
/// Why: the camera's clip planes are set from this extent, so they must reach every neighbour drawn and nothing
/// more.
#[test]
fn drawn_extent_covers_the_built_tiles() {
    let city = [0.0, 0.0, 1024.0, 1024.0];
    let mut s = SceneCore::new(vec![tile(1, 1.0, 1.0), tile(2, -3.0, 3.0), tile(3, 6.0, 6.0)]);
    assert_eq!(s.drawn_extent(city), city);
    s.receive(arrival(1));
    s.receive(arrival(2));
    s.receive(TileArrival { id: 3, source: Err("damaged".into()) });
    assert_eq!(s.drawn_extent(city), city, "arrived but not built yet");
    build_all(&mut s, KEY.zoom);
    assert_eq!(s.drawn_extent(city), [-3072.0, 0.0, 2048.0, 1024.0]);
    let mut host = FakeHost::default();
    frame(&mut s, KEY, &mut host);
    s.tiles[1].view = None;
    assert_eq!(s.drawn_extent(city), [-3072.0, 0.0, 2048.0, 1024.0], "a captured scene still counts");
}

/// Behaviour: with live water on, the water pass runs every frame for exactly the visible tiles that hold a terrain
/// view, nearest first; an invisible tile, a tile with no view and a failed tile draw none, and with live water off
/// nothing is drawn. A visible tile whose scene is resident but whose view was let go is wanted again, so its water
/// comes back at the next build.
/// Why: drawing water for tiles off screen would cost every frame for nothing, and a resident scene alone (captured
/// without water) would show dry riverbeds.
#[test]
fn live_water_draws_only_visible_tiles() {
    let mut s = SceneCore::new(vec![tile(1, 1.0, 1.0), tile(2, 2.0, 2.0), tile(3, 3.0, 3.0), tile(4, 4.0, 4.0)]);
    for id in [1, 2, 3] {
        s.receive(arrival(id));
    }
    s.receive(TileArrival { id: 4, source: Err("damaged".into()) });
    build_all(&mut s, KEY.zoom);
    let mut host = FakeHost::default();
    frame(&mut s, KEY, &mut host);
    let not_two = |t: &TileDescriptor, _: [f32; 2]| t.id != 2;
    let mut nothing = |_: &TileDescriptor, _: [f32; 2], _: &mut FakeView| {};
    assert_eq!(s.for_each_live_water(&not_two, &mut nothing), 0, "live water is off");
    s.set_live_water(true);
    let mut drawn = Vec::new();
    let mut record = |t: &TileDescriptor, _: [f32; 2], v: &mut FakeView| drawn.push((t.id, *v));
    assert_eq!(s.for_each_live_water(&not_two, &mut record), 2);
    assert_eq!(drawn, vec![(1, (1, KEY.zoom)), (3, (3, KEY.zoom))], "visible tiles with a view, nearest first");

    s.tiles[0].view = None;
    assert_eq!(s.for_each_live_water(&all_visible, &mut nothing), 2, "tile 1 has no view left");
    assert_eq!(frame(&mut s, KEY, &mut host), 3, "the scenes are resident and replayed");
    assert!(s.tiles[0].wanted, "a visible tile drawing live water needs its view back");
    assert_eq!(build_all(&mut s, KEY.zoom), 1);
    assert!(s.is_built(1));
}

/// Behaviour: while the region scene runs, the neighbours' water is drawn live; while the scene is off it never is.
/// Why: water baked into a tile's scene shows as a flat, untextured sheet next to the open city's live water, so
/// the seam showed.
#[test]
fn neighbour_water_is_live_while_the_scene_runs() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    {
        let _on = horizon_on();
        assert!(live_water(), "the neighbours' water is live");
    }
    let _off = publish_rules(framework::extension::RuleSet::default());
    assert!(!live_water(), "nothing is drawn with the default rules");
}

/// Behaviour: with live water on, every drawn tile keeps the terrain view its water is drawn from. A visible tile
/// that already holds a view is still needed, so it is never let go to build a farther one; the hot cap holds a
/// view for every drawn tile; and right after a zoom change a tile still draws its water from the view built for
/// the last zoom, until its view for the new zoom is built.
/// Why: a tile's scene holds no water while it is drawn live, so a drawn tile without a view would show dry
/// riverbeds, and a zoom change would make the water blink out.
#[test]
fn live_water_keeps_every_drawn_tile_watered() {
    assert!(MAX_HOT_TILES >= MAX_DRAWN_TILES, "every drawn tile can hold a view");
    let count = u32::try_from(MAX_DRAWN_TILES).unwrap();
    let tiles: Vec<TileDescriptor> = (1..=count).map(|i| tile(i, 1.0, f32::from(u16::try_from(i).unwrap()))).collect();
    let mut s = scene(&tiles);
    s.set_live_water(true);
    let mut host = FakeHost::default();
    for _ in 0..3 {
        build_all(&mut s, KEY.zoom);
        frame(&mut s, KEY, &mut host);
    }
    assert!(s.tiles.iter().all(|t| t.view.is_some() && t.wanted), "every drawn tile holds and needs its view");
    let mut nothing = |_: &TileDescriptor, _: [f32; 2], _: &mut FakeView| {};
    assert_eq!(s.for_each_live_water(&all_visible, &mut nothing), MAX_DRAWN_TILES);

    let zoomed = FrameKey { zoom: 4, ..KEY };
    frame(&mut s, zoomed, &mut host);
    let mut drawn = Vec::new();
    let mut record = |t: &TileDescriptor, _: [f32; 2], v: &mut FakeView| drawn.push((t.id, *v));
    assert_eq!(s.for_each_live_water(&all_visible, &mut record), MAX_DRAWN_TILES);
    assert_eq!(drawn[0], (1, (1, KEY.zoom)), "the last zoom's view draws the water until the new one is built");
}

/// Behaviour: a tile whose view draws no water (dry ground above the sea level) is never handed to the live water
/// draw, even on screen with its view built, and once its scene is resident its view is no longer needed, so it may
/// be let go for another tile's. A wet tile next to it draws its water as before.
/// Why: the live water pass of every tile on screen ran on every frame, dry ones included; each costs a tile frame,
/// a geometry swap and a water pass that draws nothing.
#[test]
fn dry_tiles_draw_no_live_water() {
    let dry = DRY_TILES;
    let mut s = scene(&[tile(1, 1.0, 1.0), tile(dry, 2.0, 2.0)]);
    s.set_live_water(true);
    let mut host = FakeHost::default();
    frame(&mut s, KEY, &mut host);
    assert_eq!(build_all(&mut s, KEY.zoom), 2, "both tiles are built for their capture");
    assert_eq!(frame(&mut s, KEY, &mut host), 2, "both tiles' land is captured and replayed");
    let mut drawn = Vec::new();
    let mut record = |t: &TileDescriptor, _: [f32; 2], _: &mut FakeView| drawn.push(t.id);
    assert_eq!(s.for_each_live_water(&all_visible, &mut record), 1);
    assert_eq!(drawn, vec![1], "only the wet tile's water is drawn");
    assert!(s.tiles[0].wanted, "the wet tile keeps the view its water is drawn from");
    assert!(!s.tiles[1].wanted, "the dry tile's view is not needed once its scene is resident");
    assert_eq!(frame(&mut s, KEY, &mut host), 2, "the dry tile's land still replays");
}

/// Behaviour: with the camera's real frustum test, a tile outside the frustum is neither drawn live nor replayed,
/// while a tile inside it is both.
/// Why: the tiles of a whole region lie around the open city and most are off screen at any time; drawing their
/// water or replaying their scenes would cost every frame for nothing.
#[test]
fn off_frustum_tiles_draw_no_live_water() {
    // An orthographic camera over x 0..2048: the first region cell east of the open city is on screen, the third is
    // not.
    let view_proj: [f32; 16] =
        [1.0 / 1024.0, 0.0, 0.0, -1.0, 0.0, 1.0 / 4096.0, 0.0, 0.0, 0.0, 0.0, 1.0 / 4096.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    let in_frustum = |t: &TileDescriptor, h: [f32; 2]| tile_maybe_visible(&view_proj, t, h);
    let mut s = scene(&[tile(1, 1.0, 1.0), tile(2, 3.0, 3.0)]);
    s.set_live_water(true);
    let mut host = FakeHost::default();
    let mut drawn_frame =
        |s: &mut SceneCore<FakeView>| s.frame(KEY, &in_frustum, &mut host, Duration::from_secs(1), &mut never_spent);
    drawn_frame(&mut s);
    build_all(&mut s, KEY.zoom);
    assert_eq!(drawn_frame(&mut s), 1, "only the tile in the frustum is captured and replayed");
    assert!(!s.is_built(2), "the tile outside the frustum is not even built");
    s.tiles[1].view = Some(((2, KEY.zoom), KEY.zoom));
    let mut drawn = Vec::new();
    let mut record = |t: &TileDescriptor, _: [f32; 2], _: &mut FakeView| drawn.push(t.id);
    assert_eq!(s.for_each_live_water(&in_frustum, &mut record), 1);
    assert_eq!(drawn, vec![1], "a built tile outside the frustum draws no water");
}

/// Behaviour: once every tile on screen is captured, frame after frame asks for no full redraw and builds nothing,
/// with live water on. After a zoom change and back, the tiles replay their resident scenes and draw their water
/// from the views built for the other zoom: nothing is built again and no redraw is asked for.
/// Why: a redraw request makes the city redraw its whole view instead of restoring the saved frame, and a build
/// costs far more than a frame; the owner's live test lagged while idle frames and zoom round trips paid for both.
#[test]
fn steady_frames_ask_no_redraw_and_build_nothing() {
    let mut s = scene(&[tile(1, 1.0, 1.0), tile(2, 2.0, 2.0)]);
    s.set_live_water(true);
    let mut host = FakeHost::default();
    frame(&mut s, KEY, &mut host);
    build_all(&mut s, KEY.zoom);
    assert!(s.needs_redraw(KEY.zoom), "both tiles wait for their capture");
    frame(&mut s, KEY, &mut host);
    for _ in 0..5 {
        assert!(!s.needs_redraw(KEY.zoom), "every tile is captured: no redraw");
        assert_eq!(build_all(&mut s, KEY.zoom), 0, "nothing to build on a steady frame");
        assert_eq!(frame(&mut s, KEY, &mut host), 2);
    }
    assert_eq!(host.captures.len(), 2, "each tile captured once");

    let four = FrameKey { zoom: 4, ..KEY };
    frame(&mut s, four, &mut host);
    assert_eq!(build_all(&mut s, four.zoom), 2, "a new zoom builds the tiles its captures need");
    frame(&mut s, four, &mut host);
    assert!(!s.needs_redraw(four.zoom));
    frame(&mut s, KEY, &mut host);
    assert_eq!(build_all(&mut s, KEY.zoom), 0, "back at a resident zoom nothing is rebuilt for the water");
    assert!(!s.needs_redraw(KEY.zoom), "and no redraw is asked for");
    let mut drawn = Vec::new();
    let mut record = |t: &TileDescriptor, _: [f32; 2], v: &mut FakeView| drawn.push((t.id, *v));
    assert_eq!(s.for_each_live_water(&all_visible, &mut record), 2);
    assert_eq!(drawn, vec![(1, (1, 4)), (2, (2, 4))], "the water is drawn from the views built for zoom 4");
    assert_eq!(host.captures.len(), 4);
}

/// Behaviour: the warm-up's build covers only the tiles touching the open city, and the warm-up ends after its frame
/// count of ticks even while a touching tile never gets a scene (off screen, or declined).
/// Why: the 200 ms warm-up budget built every tile the first frames saw in one go, and while a touching tile had no
/// scene it could stay on for good, so a later pan built many tiles in a single frame.
#[test]
fn warm_up_builds_only_touching_tiles_and_ends() {
    let mut s = scene(&[tile(1, 1.0, 1.0), tile(2, 3.0, 3.0)]);
    assert!(s.warming_up());
    let n = s.build_touching(KEY.zoom, Duration::from_secs(1), &mut never_spent, &mut builder);
    assert_eq!(n, 1);
    assert!(s.is_built(1) && !s.is_built(2), "only the touching tile is built");
    assert!(s.warming_up(), "the touching tile has no scene yet");
    for _ in 0..WARMUP_FRAMES {
        s.count_warmup_frame();
    }
    assert!(!s.warming_up(), "the warm-up ends with its frames, scene or not");
}

/// Behaviour: a still camera builds within the still budget; a moving one builds nothing, except on one frame in
/// [`MOVING_FRAMES_PER_BUILD`], so a long move still fills in.
/// Why: a tile build is one step far longer than a frame: building on every frame of a pan made the whole pan
/// stutter.
#[test]
fn a_moving_camera_builds_one_frame_in_many() {
    assert_eq!(build_budget(true, 0), Some(BUILD_BUDGET_STILL));
    assert_eq!(build_budget(true, 100), Some(BUILD_BUDGET_STILL));
    let building: Vec<u32> = (0..3 * MOVING_FRAMES_PER_BUILD).filter(|&m| build_budget(false, m).is_some()).collect();
    assert_eq!(building.first(), Some(&(MOVING_FRAMES_PER_BUILD - 1)), "the first moving frame allowed to build");
    assert_eq!(build_budget(false, MOVING_FRAMES_PER_BUILD - 1), Some(BUILD_BUDGET_MOVING));
    assert_eq!(build_budget(false, 0), None, "right after a build, a moving camera builds nothing");
}

/// Behaviour: a tile built again (for another zoom, or stitched to a city that arrived) hands its builder the view it
/// replaces; a tile's first build hands none.
/// Why: the occupants read from a tile's save depend on neither the zoom nor the neighbours; reading them again on
/// every rebuild made each zoom change decode every built-up neighbour's save once more.
#[test]
fn a_rebuilt_tile_gets_the_view_it_replaces() {
    let mut s = scene(&[tile(1, 1.0, 1.0)]);
    let mut replaced = Vec::new();
    let mut recording = |t: &TileDescriptor, _: &TileSourceData, zoom: i32, _: &TileSources, old: Option<FakeView>| {
        replaced.push(old);
        Some((t.id, zoom))
    };
    s.build(KEY.zoom, Duration::from_secs(1), &mut never_spent, &mut recording);
    let mut host = FakeHost::default();
    frame(&mut s, KEY, &mut host);
    frame(&mut s, FrameKey { zoom: 4, ..KEY }, &mut host);
    s.build(4, Duration::from_secs(1), &mut never_spent, &mut recording);
    assert_eq!(replaced, vec![None, Some((1, KEY.zoom))]);
}

/// Behaviour: no more than the hot cap of terrain views is kept; a view no frame needs is let go to build one that
/// is needed.
/// Why: a big region would otherwise hold every city's geometry in memory at once.
#[test]
fn built_views_are_capped() {
    let count = u32::try_from(MAX_HOT_TILES).unwrap() + 2;
    let tiles: Vec<TileDescriptor> = (1..=count).map(|i| tile(i, 1.0, f32::from(u16::try_from(i).unwrap()))).collect();
    let mut s = scene(&tiles);
    assert_eq!(build_all(&mut s, KEY.zoom), MAX_HOT_TILES);
    assert!(!s.is_built(count - 1) && !s.is_built(count));
    let mut host = FakeHost::default();
    // The two nearest tiles turn away, so the two unbuilt ones are among the drawn tiles.
    let past_the_first_two = |t: &TileDescriptor, _: [f32; 2]| t.id > 2;
    s.frame(KEY, &past_the_first_two, &mut host, Duration::from_secs(1), &mut never_spent);
    assert_eq!(build_all(&mut s, KEY.zoom), 2);
    assert!(s.is_built(count - 1) && s.is_built(count));
    assert_eq!(s.tiles.iter().filter(|t| t.view.is_some()).count(), MAX_HOT_TILES);
}

/// Behaviour: closing the scene drops every slot a tile was captured into.
/// Why: the next city's tiles reuse the same tile ids; a stale scene of another region must never be replayed.
#[test]
fn close_drops_every_captured_slot() {
    let mut s = scene(&[tile(1, 1.0, 1.0)]);
    build_all(&mut s, KEY.zoom);
    let mut host = FakeHost::default();
    frame(&mut s, KEY, &mut host);
    let four = FrameKey { zoom: 4, ..KEY };
    frame(&mut s, four, &mut host);
    build_all(&mut s, 4);
    frame(&mut s, four, &mut host);
    let mut dropped = Vec::new();
    s.close(&mut |slot| dropped.push(slot));
    dropped.sort_unstable();
    let mut want = vec![KEY.slot(1), four.slot(1)];
    want.sort_unstable();
    assert_eq!(dropped, want);
}

/// A host for the game's terrain view type that only counts what it is asked.
#[derive(Default)]
struct CountingHost {
    calls: Cell<usize>,
}

impl TileHost<TileScene> for CountingHost {
    fn resident(&self, _: u64) -> bool {
        self.calls.set(self.calls.get() + 1);
        false
    }
    fn capture(&mut self, _: u64, _: &TileDescriptor, _: [f32; 2], _: &mut TileScene) -> bool {
        self.calls.set(self.calls.get() + 1);
        false
    }
    fn replay(&mut self, _: &[(u64, [f32; 2])]) -> usize {
        self.calls.set(self.calls.get() + 1);
        0
    }
    fn invalidate(&mut self, _: u64) {
        self.calls.set(self.calls.get() + 1);
    }
}

const VIEW_PROJ: [f32; 16] = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

/// Behaviour (T3.7): while the horizon is inactive (default rules, deterministic run, thumbnail, readback) the region scene
/// opens nothing, drops the reader's channel at once, receives, builds, captures and replays nothing, and leaves the
/// open city's edge walls as the original's.
/// Why: the original has no region backdrop; a deterministic run, a thumbnail and a read-back frame must be bit for
/// bit the original's, and a mod that is off must cost nothing.
#[test]
fn nothing_built_when_inactive() {
    let cases: [(&str, fn() -> Box<dyn std::any::Any>); 4] = [
        ("default rules", || Box::new(publish_rules(framework::extension::RuleSet::default()))),
        ("deterministic", || Box::new((horizon_on(), framework::clock::deterministic_on_this_thread(true)))),
        ("thumbnail", || Box::new((horizon_on(), ThumbnailScope::enter()))),
        ("readback", || Box::new((horizon_on(), ReadbackScope::enter()))),
    ];
    for (name, enter) in cases {
        let _live = framework::clock::deterministic_on_this_thread(false);
        let _case = enter();
        assert!(!enabled(), "{name}: the region scene is off");
        let (tx, rx) = channel();
        assert!(!open_city(EdgeWallMask::NONE, vec![tile(1, 1.0, 1.0)], rx), "{name}");
        assert!(tx.send(arrival(1)).is_err(), "{name}: the reader's channel is dropped, so it reads nothing more");
        assert!(!is_open(), "{name}");
        assert_eq!(tick(true, KEY.zoom), TickOutcome::default(), "{name}");
        let host = &mut CountingHost::default();
        assert_eq!(draw_frame(KEY, &VIEW_PROJ, host), 0, "{name}");
        assert_eq!(host.calls.get(), 0, "{name}: nothing is captured or replayed");
        assert_eq!(stats(), RegionSceneStats::default(), "{name}");
        assert_eq!(with_view_statics(|s| s.geom.edge_walls), EdgeWallMask::ALL, "{name}: the walls are the original's");
        assert!(tile_source(1).is_none(), "{name}");
    }
}

/// Behaviour: while active, the scene takes the reader's arrivals on the frame tick and keeps every wall of the open
/// city standing while no city across it is drawn; the moment the horizon turns inactive it closes and every wall
/// is back.
/// Why: an open wall segment with nothing drawn across it shows the inside of the city's terrain volume, and
/// switching the mod off must restore the original's look at once.
#[test]
fn live_scene_takes_arrivals_and_closes_when_inactive() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    let _on = horizon_on();
    assert!(enabled());
    let (tx, rx) = channel();
    let walls = EdgeWallMask::ALL.with_side(1, false);
    assert!(open_city(walls, vec![tile(1, 1.0, 1.0), tile(2, 2.0, 2.0)], rx));
    tx.send(arrival(1)).unwrap();
    tx.send(TileArrival { id: 2, source: Err("damaged".into()) }).unwrap();
    let outcome = tick(true, KEY.zoom);
    assert!(!outcome.walls_changed, "the walls were set when the scene opened");
    assert!(!outcome.needs_redraw, "no frame has seen a tile, and none could be built");
    assert_eq!(active_walls(), Some(walls), "the region's own mask is kept for when tiles stand");
    assert_eq!(
        with_view_statics(|s| s.geom.edge_walls),
        EdgeWallMask::ALL,
        "no city across is drawn, so every wall still stands"
    );
    assert!(tile_source(1).is_some());
    // Tile 1's records hold no altitudes, so no terrain is built from them; tile 2's save could not be read.
    assert_eq!((stats().received, stats().built, stats().failed), (2, 0, 2));
    {
        let _thumbnail = ThumbnailScope::enter();
        let closed = tick(true, KEY.zoom);
        assert!(closed.walls_changed, "inactive: the scene closes and every wall is back");
        assert!(closed.needs_redraw, "the closed scene's tiles must leave the saved frame");
    }
    assert!(!is_open());
    assert_eq!(with_view_statics(|s| s.geom.edge_walls), EdgeWallMask::ALL);
    assert_eq!(stats().received, 2, "the closed scene's numbers stay readable");
}

/// A lighting manager answering the open city's shadow rect: the open city's grid of `cells` cells clips it, so near
/// a tile's far edge it reaches as far as the open city's terrain does.
struct OpenCityLighting {
    cells: i32,
}
impl av_iface::Object for OpenCityLighting {}
impl av_iface::FakeLightingManagerInterface for OpenCityLighting {
    fn calc_shadow_projection(
        &self,
        _: i32,
        _: &[av_iface::Vector3],
        _: Option<&[av_iface::Vector2]>,
        _: &av_iface::Transform,
        _: &mut av_iface::Matrix4,
    ) -> bool {
        true
    }
    fn calc_shadow_terrain_rect(
        &self,
        _: i32,
        _: Option<&[av_iface::Vector3]>,
        _: &av_iface::BoundingBox,
        r: &mut av_iface::IntRect,
    ) -> bool {
        *r = av_iface::IntRect { left: 2, top: 120, right: 9, bottom: self.cells.min(140) };
        true
    }
    fn get_shadow_direction(&self) -> av_iface::Vector3 {
        av_iface::Vector3 { x: 1.0, y: -1.0, z: 1.0 }
    }
}
struct ShadowRenderer(Rc<dyn av_iface::LightingManagerInterface>);
impl av_iface::Object for ShadowRenderer {}
impl av_iface::FakeRender3DInterface for ShadowRenderer {
    fn get_lighting_manager(&self) -> Option<Rc<dyn av_iface::LightingManagerInterface>> {
        Some(Rc::clone(&self.0))
    }
}
/// Render properties at the high shadow setting, where shadow rects come from the lighting manager.
struct HighShadows;
impl av_iface::Object for HighShadows {}
impl av_iface::FakeRenderPropertiesInterface for HighShadows {
    fn int_value(&self, index: u32) -> i32 {
        match index {
            av_terrain::overlay_manager::RP_INT_SHADOWS => 5,
            av_terrain::overlay_manager::RP_INT_SHADOW_QUALITY => 2,
            _ => 0,
        }
    }
}
/// The open city's terrain, whose view answers the open city's overlay manager for every slot.
struct LiveTerrain(Rc<OverlayManager>);
impl av_iface::Object for LiveTerrain {}
impl av_iface::FakeTerrainMapInterface for LiveTerrain {}
impl av_iface::FakeTerrainInterface for LiveTerrain {
    fn get_view(&self) -> Option<Rc<dyn TerrainViewInterface>> {
        Some(Rc::new(LiveView(Rc::clone(&self.0))))
    }
}
struct LiveView(Rc<OverlayManager>);
impl av_iface::Object for LiveView {}
impl av_iface::FakeTerrainViewInterface for LiveView {
    fn get_overlay_manager(
        &self,
        _: av_iface::TerrainViewOverlayManagerType,
    ) -> Option<Rc<dyn OverlayManagerInterface>> {
        Some(Rc::clone(&self.0) as Rc<dyn OverlayManagerInterface>)
    }
}
/// A saved tree of a neighbouring city: a real placeable object, made the first time it is placed.
#[derive(Default)]
struct SavedTree {
    po: RefCell<Option<Rc<dyn av_iface::PlaceableObject3DInterface>>>,
}
impl av_iface::Object for SavedTree {}
impl av_iface::FakeOccupantInterface for SavedTree {
    fn get_placeable_object(&self) -> Option<Rc<dyn av_iface::PlaceableObject3DInterface>> {
        self.po.borrow().clone()
    }
    fn get_or_create_placeable_object(&self) -> Option<Rc<dyn av_iface::PlaceableObject3DInterface>> {
        let mut po = self.po.borrow_mut();
        let po = po.get_or_insert_with(|| {
            av_lib::placeable_object::PlaceableObject3D::new() as Rc<dyn av_iface::PlaceableObject3DInterface>
        });
        Some(Rc::clone(po))
    }
}

/// Every overlay id a manager's spatial grid holds.
fn grid_ids(m: &OverlayManager) -> Vec<u32> {
    m.st.borrow().sds.iter().flatten().copied().collect()
}

/// Behaviour: a neighbouring tile's saved trees, placed with their shadows in the tile's placement scene and then let
/// go with the tile's occupants, add and remove their shadows in the tile's own overlay manager only, inside the
/// tile's grid; the open city's manager is never touched, whatever the two cities' sizes.
/// Why: a 128-cell neighbour next to a 256-cell open city took its shadow rects from the open city's lighting grid,
/// reaching past its own grid; dropping its occupants while the region scene was being built then panicked in
/// the overlay manager's grid removal and took the game down.
#[test]
fn tile_occupants_shadows_stay_in_the_tile_and_drop_cleanly() {
    let _live = framework::clock::deterministic_on_this_thread(false);
    for (tile_cells, city_cells) in [(128, 256), (256, 128), (64, 128)] {
        ctx().set_render_properties(Some(Rc::new(HighShadows) as Rc<dyn av_iface::RenderPropertiesInterface>));
        let lighting = Rc::new(OpenCityLighting { cells: city_cells });
        ctx().set_renderer(Some(Rc::new(ShadowRenderer(lighting)) as Rc<dyn av_iface::Render3DInterface>));
        let live = OverlayManager::new_render_only(city_cells, city_cells);
        let live_rect = av_iface::GridRect { x1: 1, y1: 1, x2: 4, y2: 4 };
        let live_binding = Some(Rc::new(av_iface::TextureBindingRef::standalone(vec![7])));
        let live_id = live.add_overlay_binding(live_binding, &live_rect, &av_iface::Matrix4 { m: [[0.0; 4]; 4] }, 8);
        let live_before = grid_ids(&live);
        ctx().set_terrain(Some(Rc::new(LiveTerrain(Rc::clone(&live))) as Rc<dyn TerrainInterface>));

        let tile_manager = OverlayManager::new_render_only(tile_cells, tile_cells);
        let mut source = TileSourceData::clone(&source());
        source.class_streams = vec![av_region::region_tiles::source::ClassStream {
            class_id: av_region::region_tiles::source::CLASS_FLORA,
            bytes: Arc::from(&[][..]),
        }];
        let reader = |_: u32, _: &[u8], _: u32| {
            (0..3).map(|_| Rc::new(SavedTree::default()) as Rc<dyn av_iface::OccupantInterface>).collect()
        };
        let mut occupants = TileOccupants::read(&source, &reader);
        let terrain = Rc::new(LiveTerrain(Rc::clone(&tile_manager))) as Rc<dyn TerrainInterface>;
        let manager = Rc::clone(&tile_manager) as Rc<dyn OverlayManagerInterface>;
        let placement = Rc::new(PlacementScene { terrain, overlays: [Some(manager), None, None, None], night: false });
        let binding = av_iface::TextureBindingRef::standalone(vec![9]);
        let uvs = [av_iface::Vector2 { x: 0.0, y: 0.0 }, av_iface::Vector2 { x: 1.0, y: 1.0 }];
        // A tall tree near the tile's far (south) edge, whose shadow falls past it.
        let far = framework::cast::ToFloat::to_f32_lossy(tile_cells * 16);
        let bbox = av_iface::BoundingBox {
            min: av_iface::Vector3 { x: 40.0, y: 0.0, z: far - 90.0 },
            max: av_iface::Vector3 { x: 120.0, y: 200.0, z: far - 10.0 },
        };
        occupants.models_for(KEY, |trees, _| {
            placement_scene::with_scene(Rc::clone(&placement), || {
                for tree in trees {
                    let po = tree.get_or_create_placeable_object().expect("a placeable object");
                    let shadows = placement_scene::overlay_manager(0).expect("the tile's manager");
                    let id = shadows.add_shadow(&binding, 2, &[], &uvs, &bbox, &av_iface::Transform::default());
                    assert_ne!(id, u32::MAX, "{tile_cells}/{city_cells}: the shadow is added");
                    po.add_overlay(id);
                }
            });
            Vec::new()
        });
        let ids = grid_ids(&tile_manager);
        assert!(!ids.is_empty(), "{tile_cells}/{city_cells}: the shadows are in the tile's grid");
        for id in [0, 1, 2] {
            let r = tile_manager.st.borrow().overlays.items[id].rect;
            assert!(r.x2 <= tile_cells && r.y2 <= tile_cells, "{tile_cells}/{city_cells}: inside the tile: {r:?}");
        }
        assert_eq!(grid_ids(&live), live_before, "{tile_cells}/{city_cells}: the open city's grid is untouched");

        drop(occupants);
        assert!(grid_ids(&tile_manager).is_empty(), "{tile_cells}/{city_cells}: every shadow is removed");
        assert_eq!(grid_ids(&live), live_before, "{tile_cells}/{city_cells}: the open city's grid is untouched");
        assert_ne!(live_id, u32::MAX);
        ctx().set_terrain(None);
        ctx().set_renderer(None);
        ctx().set_render_properties(None);
    }
}

/// Places every saved tree of `scene` for the view `key` as a capture places a tile's occupants: inside the tile's
/// placement scene, each tree adds `per_tree` overlays to the view's first overlay manager (as the tile's shadow
/// world does) and hands their ids to its placeable object. Answers how many overlays were added.
fn place_trees(scene: &mut TileScene, key: FrameKey, per_tree: usize) -> usize {
    let shadows = scene.view.overlay_manager(0).expect("the tile's first overlay manager");
    let overlays =
        std::array::from_fn(|slot| scene.view.overlay_manager(slot).map(|m| m as Rc<dyn OverlayManagerInterface>));
    let terrain = Rc::clone(scene.view.terrain()) as Rc<dyn TerrainInterface>;
    let placement = Rc::new(PlacementScene { terrain, overlays, night: key.night });
    let rect = av_iface::GridRect { x1: 1, y1: 1, x2: 4, y2: 4 };
    let matrix = av_iface::Matrix4 { m: [[0.0; 4]; 4] };
    let mut added = 0;
    let occupants = scene.occupants.as_mut().expect("the tile's occupants");
    occupants.models_for(key, |trees, _| {
        placement_scene::with_scene(placement, || {
            for tree in trees {
                let po = tree.get_or_create_placeable_object().expect("a placeable object");
                for _ in 0..per_tree {
                    let binding = Some(Rc::new(av_iface::TextureBindingRef::standalone(vec![9])));
                    let id = shadows.add_overlay_binding(binding, &rect, &matrix, 8);
                    assert_ne!(id, u32::MAX, "the overlay is added");
                    po.add_overlay(id);
                    added += 1;
                }
            }
        });
        Vec::new()
    });
    added
}

/// The overlay ids in the spatial grid of `scene`'s first overlay manager, and whether each of them is enabled.
fn scene_overlays(scene: &TileScene) -> Vec<(u32, bool)> {
    let m = scene.view.overlay_manager(0).expect("the tile's first overlay manager");
    let mut ids = grid_ids(&m);
    ids.sort_unstable();
    ids.dedup();
    let s = m.st.borrow();
    ids.into_iter().map(|id| (id, s.overlays.items[id as usize].flags & 1 != 0)).collect()
}

/// What the open city's overlay manager holds: its grid, and every slot's rect and flags.
fn live_snapshot(m: &OverlayManager) -> (Vec<u32>, Vec<(av_iface::GridRect<i32>, u64)>) {
    let s = m.st.borrow();
    (grid_ids(m), s.overlays.items.iter().map(|o| (o.rect, o.flags)).collect())
}

/// The texture tuning a terrain reads when it is built, as the open city's load leaves it: the randomisation grids, a
/// surface cover entry for every id, a cover map of ids 1 to 7, and a texture binding for every id at every zoom.
fn terrain_texture_tuning() {
    use av_terrain::terrain::{TSurfaceCoverInfo, TerrainTunables, set_tunables, with_statics, with_surface_cover_map};
    set_tunables(TerrainTunables::default());
    let point = |x: f32, y: f32| av_iface::ResponseCurve_ResponseCurveData { x, y, ..Default::default() };
    let curve = av_iface::ResponseCurve { data: vec![point(0.0, 1.0), point(48.0, 0.0)], count: 2 };
    with_statics(|s| {
        s.texture_randomization_grid_size = vec![4, 8, 16, 32, 64];
        s.surface_cover_textures.clear();
        for id in 0..32 {
            let info = TSurfaceCoverInfo {
                extent: 0.75,
                reserved: 0,
                curves: std::array::from_fn(|_| curve.clone()),
                spread: [3; 5],
                last_x: [48.0; 5],
            };
            s.surface_cover_textures.insert(id, info);
        }
    });
    with_s_rand(|r| Terrain::determine_texture_family_members_for_grid_cells_sized(r, 257));
    with_surface_cover_map(|m| {
        for (i, id) in m.iter_mut().enumerate() {
            *id = 1 + u32::try_from(i % 7).unwrap();
        }
    });
    with_view_statics(|s| {
        s.cur_terrain_type = 0;
        s.terrain_textures_loaded = [true; 5];
        for zoom in 0..5 {
            s.terrain_texture_binding[zoom] =
                (0..64).map(|_| Some(Rc::new(av_iface::TextureBindingRef::standalone(vec![0])))).collect();
        }
    });
}

/// Behaviour: a neighbouring tile built again (another zoom, or stitched to a city that arrived) keeps its occupants
/// and the overlay managers they were placed into: every overlay the occupants add, enable, disable and remove after
/// the rebuild, and after a change of rotation or of day and night, lands in the overlay manager the tile's view
/// draws, and the open city's overlay manager (smaller) is never touched. Dropping the tile removes every overlay.
/// Why: a placeable object keeps the overlay manager it first added an overlay to (the open city's one terrain view
/// in the original). The occupants were kept across a rebuild but the view got fresh overlay managers, so the shadow
/// ids made in the new manager were enabled and removed in the old one: switching zoom, rotation or night in a
/// region with built-up neighbours panicked in `set_overlay_enabled` ("the len is 428 but the index is 431").
#[test]
fn rebuilt_tile_keeps_its_occupants_paired_with_their_overlay_managers() {
    let _vertices = crate::test_support::terrain_vertices_turn();
    let _live = framework::clock::deterministic_on_this_thread(false);
    let live = OverlayManager::new_render_only(32, 32);
    let live_rect = av_iface::GridRect { x1: 1, y1: 1, x2: 4, y2: 4 };
    let live_binding = Some(Rc::new(av_iface::TextureBindingRef::standalone(vec![7])));
    let live_id = live.add_overlay_binding(live_binding, &live_rect, &av_iface::Matrix4 { m: [[0.0; 4]; 4] }, 8);
    assert_ne!(live_id, u32::MAX);
    let live_before = live_snapshot(&live);
    ctx().set_terrain(Some(Rc::new(LiveTerrain(Rc::clone(&live))) as Rc<dyn TerrainInterface>));

    let reader = |_: u32, _: &[u8], _: u32| {
        (0..3).map(|_| Rc::new(SavedTree::default()) as Rc<dyn av_iface::OccupantInterface>).collect()
    };
    set_occupant_reader(Some(Rc::new(reader) as OccupantReader));
    let mut src = TileSourceData::clone(&source());
    src.class_streams = vec![av_region::region_tiles::source::ClassStream {
        class_id: av_region::region_tiles::source::CLASS_FLORA,
        bytes: Arc::from(&[][..]),
    }];
    src.altitudes = vec![300.0; (src.vx * src.vz) as usize];
    let t = tile(1, 1.0, 1.0);
    terrain_texture_tuning();

    // Zooms the unit test's terrain statics hold surface textures for.
    let first = FrameKey { zoom: 2, ..KEY };
    let mut scene = build_tile_scene(&t, &src, first.zoom, &[], None).expect("the tile's first scene");
    assert_eq!(place_trees(&mut scene, first, 1), 3);
    assert_eq!(scene_overlays(&scene).len(), 3, "the first view's overlays");

    // Each step is a view the tile is captured for: a zoom change rebuilds the view, a night or rotation change
    // places the occupants again on the same view, a city arriving next door rebuilds it at the same zoom. Each
    // view places more overlays than the last, so its ids reach past every earlier manager's slots.
    let steps = [
        (true, FrameKey { zoom: 3, ..KEY }, 2),
        (false, FrameKey { zoom: 3, night: true, ..KEY }, 3),
        (false, FrameKey { zoom: 3, rotation: 1, night: true }, 4),
        (true, FrameKey { zoom: 3, rotation: 1, ..KEY }, 5),
    ];
    for (rebuild, key, per_tree) in steps {
        if rebuild {
            scene = build_tile_scene(&t, &src, key.zoom, &[], Some(scene)).expect("the rebuilt scene");
            assert!(scene_overlays(&scene).is_empty(), "{key:?}: the kept occupants' overlays are let go");
        }
        let added = place_trees(&mut scene, key, per_tree);
        let placed = scene_overlays(&scene);
        assert_eq!(placed.len(), added, "{key:?}: every overlay is in the view's manager");
        assert!(placed.iter().all(|(_, on)| *on), "{key:?}: every placed overlay is enabled: {placed:?}");

        let trees: Vec<_> =
            scene.occupants.as_ref().unwrap().occupants().iter().filter_map(|o| o.get_placeable_object()).collect();
        for po in &trees {
            po.set_visibility(true);
            po.set_overlays_visible(false);
        }
        assert!(
            scene_overlays(&scene).iter().all(|(_, on)| !*on),
            "{key:?}: hiding disables them in the view's manager"
        );
        for po in &trees {
            po.set_overlays_visible(true);
        }
        assert!(scene_overlays(&scene).iter().all(|(_, on)| *on), "{key:?}: showing enables them again");
        assert_eq!(live_snapshot(&live), live_before, "{key:?}: the open city's overlay manager is untouched");
    }

    let manager = scene.view.overlay_manager(0).expect("the tile's first overlay manager");
    drop(scene);
    assert!(grid_ids(&manager).is_empty(), "dropping the tile removes every overlay");
    assert_eq!(live_snapshot(&live), live_before, "the open city's overlay manager is untouched");
    set_occupant_reader(None);
    ctx().set_terrain(None);
}

/// Behaviour: the region scene runs (and draws its water live) once the `city_backdrop`
/// rule is on, and not with the default rules nor with only the edge walls off.
/// Why: a mod draws the neighbouring cities through the rule values.
#[test]
fn the_backdrop_rule_runs_the_region_scene() {
    use framework::extension::RuleSet;
    let _live = framework::clock::deterministic_on_this_thread(false);
    {
        let _rules = crate::test_support::publish_rules(RuleSet::default());
        assert!(!enabled() && !live_water());
    }
    {
        let _rules = crate::test_support::publish_rules(RuleSet { region_edge_walls: false, ..RuleSet::default() });
        assert!(!enabled());
    }
    let _rules = crate::test_support::publish_rules(RuleSet { city_backdrop: true, ..RuleSet::default() });
    assert!(enabled() && live_water());
}
