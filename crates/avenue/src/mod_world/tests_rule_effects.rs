//! Each rule a running mod sets, read back through the reader the game itself calls (not the engine's `RuleSet`
//! struct): the mod sends `Command::Rules` from its `Month` call on a real `Mods` runtime installed at the game's
//! sites, the host takes the runtime's merge and publishes it as the frame does ([`super::sync_session`],
//! [`super::publish_current`]), and the game's reader answers the mod's value; `Reset` and `ResetAll` bring the
//! original game's answer back. One kind is sent by a wasm guest packed as a `.citymod`.

use std::cell::RefCell;
use std::io::Write as _;
use std::path::Path;

use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, run_inline, site};
use avenue_mod_api::rules::{
    MenuGroup, NightLookup, OrdinanceTravelFallback, PluginScan, PriorGroupRow, PropertyReadOverride, StyleCheck,
    TravelTypeFlags,
};
use avenue_mod_api::{
    API, Command, Date, Hook, Hooks, MonthEvent, NativeMod, Registrar, Rule, RuleCommand, RuleKind, TickEvent,
};
use framework::extension::rules as engine;

use crate::mod_world::CityWorld;

const PROBE: &str = "id = \"rule-probe\"\nname = \"Rule probe\"\nversion = \"0.1.0\"\napi = \"1.1\"\n\
                     kind = \"native\"\ncapabilities = [\"rules\"]\n[native]\nbuild = \"test\"\n";

thread_local! {
    /// The rule commands the probe sends at its next `Month` call.
    static PENDING: RefCell<Vec<RuleCommand>> = const { RefCell::new(Vec::new()) };
}

/// On every month: sends the pending rule commands, in order.
struct RuleProbe;

impl Hooks for RuleProbe {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }

    fn month(&self, host: &mut dyn avenue_mod_api::SimHost, _e: &mut MonthEvent) {
        for command in PENDING.with(|pending| std::mem::take(&mut *pending.borrow_mut())) {
            host.command(Command::Rules(command));
        }
    }
}

fn probe() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(RuleProbe) } }
}

fn paths(dir: &Path) -> ModPaths {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    paths
}

/// Enables `id` (trusting `trusted`, a native mod's `id@version`) and loads the runtime from `paths`.
fn load(paths: ModPaths, id: &str, trusted: Option<&str>, linked: Vec<Linked>) -> Mods {
    let mut choices = Choices::default();
    choices.set_enabled(ModId::new(id).expect("a valid id"), true);
    if let Some(trusted) = trusted {
        choices.set_trusted(trusted.to_owned(), true);
    }
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions {
        paths: Some(paths),
        linked,
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

/// The engine's rules, decision sites and mod sites of this process, held for one test: another test that publishes
/// rules or installs a handler waits. A live (not deterministic) thread, as the play a rule changes. Dropping it
/// takes the session away and puts the original game back.
struct Held {
    _live: framework::clock::ThreadDeterministic,
    _published: super::PublishedRules,
    _decide: std::sync::MutexGuard<'static, ()>,
}

impl Held {
    fn new() -> Self {
        let decide = crate::mod_boot::decide_turn();
        let published = super::publish_for_test(engine::RuleSet::default());
        crate::mod_boot::release_engine_hooks();
        Held { _live: framework::clock::deterministic_on_this_thread(false), _published: published, _decide: decide }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        site::uninstall();
        super::forget_session();
        super::publish_current();
    }
}

/// The runtime installed at the game's sites, on the open city's world.
fn install(mods: Mods) {
    super::forget_session();
    site::install(site::Session { mods, world: Box::new(CityWorld) });
}

/// A month reaches the running mods, the next simulator tick merges the rules they set (the runtime publishes them
/// at the tick boundary), then the host's frame step brings the engine's rules in line with them.
fn month_then_frame() {
    site::with_session(|mods, world, out| {
        mods.month(world, &mut MonthEvent { date: Date::default() }, out);
        mods.tick(world, &mut TickEvent { date: Date::default(), speed: 1 }, 1.0, out);
    })
    .expect("a session is installed");
    site::with_mods(|mods| super::sync_session(mods)).expect("a session is installed");
    super::publish_current();
}

/// The probe sends `commands` at the next month.
fn probe_sends(commands: Vec<RuleCommand>) {
    PENDING.with(|pending| *pending.borrow_mut() = commands);
    month_then_frame();
}

/// One rule kind: a value off the original, the game's reader of it and what the reader answers for that value.
/// `with`: a rule of another kind the value needs to be valid, sent with it and reset with it.
struct Row {
    rule: Rule,
    with: Option<Rule>,
    read: fn() -> String,
    moved: String,
}

macro_rules! row {
    ($rule:expr, $read:expr, $moved:expr) => {
        Row { rule: $rule, with: None, read: || format!("{:?}", $read), moved: format!("{:?}", $moved) }
    };
    ($rule:expr, with $with:expr, $read:expr, $moved:expr) => {
        Row { rule: $rule, with: Some($with), read: || format!("{:?}", $read), moved: format!("{:?}", $moved) }
    };
}

/// The travel types whose previous-trip connection the path finder checks, as `PathPriorCheckTravelTypes` asks.
const CHECKED_TRAVEL_TYPES: u64 = 0x1be;

/// A carpool trip volume of 10 cars, with the ordinance enacted, as the traffic simulator routes it.
const CARPOOL_TRIPS: f32 = 10.0;
/// A transport menu id (the Road menu) and the extra group a rule adds to it.
const ROAD_MENU: u32 = 41;
const EXTRA_GROUP: u32 = 5;
/// A travel type (6, alone in its transit mode) whose networks a rule replaces.
const BUS: u8 = 6;

/// How many RUL2 override lines the network tool keeps after reading one.
fn rul2_lines_kept() -> usize {
    let mut rules = av_networks::network_tool_read_data::TileConflictRules::new();
    av_networks::network_tool_read_data::add_rule_overrides(b"1,2,0,3,4,0", b"5,6,0,7,8,0", &mut rules);
    rules.values().map(Vec::len).sum()
}

/// Whether an opaque base texture at a lot cell marks the cell covered (terrain under it is not drawn).
fn opaque_overlay_covers() -> bool {
    use av_iface::LotBaseTextureOccupantInterface as _;
    let occupant = av_lib::lot_base_texture_occupant::LotBaseTextureOccupant::new();
    let mut flags = [0; 4];
    flags[3] = 0xff;
    occupant.set_specs_raw(&[av_iface::LotBaseTextureOccupant_LotBaseTextureSpecification {
        texture_id: 0x5a00_1000,
        flag_44: 3,
        flag_45: 7,
        field_48: flags,
        ..Default::default()
    }]);
    let mut covered = false;
    occupant.is_cell_covered(3, 7, Some(&mut covered));
    covered
}

/// The network types the bus's transit mode runs on, as the traffic simulator builds its transit graph.
fn bus_networks() -> u32 {
    let mode = av_sim::path_finder::K_TRAVEL_MODE_TO_TRANSIT_NETWORK[usize::from(BUS)];
    av_sim::extension::with_rules(|rules| {
        av_sim::extension::transit_mode_networks(rules, &av_sim::extension::transit_network_types(rules), mode)
    })
}

/// The previous-trip grouping the traffic simulator and the path finder resolve from the rules.
fn prior_policy() -> av_sim::traffic_simulator::prior_groups::PriorPolicy {
    av_sim::extension::with_rules(av_sim::traffic_simulator::prior_groups::PriorPolicy::resolve)
}

/// One row per rule kind, read where the game reads it. Each value moves its reader off the original.
fn rows() -> Vec<Row> {
    use av_sim::extension as sim;
    vec![
        row!(
            Rule::NeighborCommuteEdges([0b0101, 0b1010, 0b0101, 0b1010]),
            sim::with_rules(sim::neighbor_commute_edges),
            [0b0101u8, 0b1010, 0b0101, 0b1010]
        ),
        row!(Rule::PathPriorCheckTravelTypes(CHECKED_TRAVEL_TYPES), prior_policy().checks(8), true),
        row!(Rule::TripCapacityWealthSource([0, 1, 2]), sim::with_rules(sim::trip_capacity_wealth_source), [0u8, 1, 2]),
        row!(Rule::PluginScan(PluginScan::ExtensionAndMagic), crate::res::fast_plugin_loading(), true),
        row!(
            Rule::OrdinanceTravelStrategyFallback(vec![OrdinanceTravelFallback { ordinance: 9, strategy: [1; 9] }]),
            av_sim::traffic_simulator::ordinance_travel_fallback_strategy(9),
            Some([1i32; 9])
        ),
        row!(
            Rule::OrdinanceCarVolumeCut {
                ordinance: av_sim::traffic_simulator::ORDINANCE_CARPOOL_INCENTIVE,
                applies: false
            },
            av_sim::traffic_simulator::carpool_car_volume(CARPOOL_TRIPS, true),
            CARPOOL_TRIPS
        ),
        row!(
            Rule::PropertyReadOverrides(vec![PropertyReadOverride {
                building_type: 1,
                property: 2,
                when_value: 3,
                read_as: 4
            }]),
            av_sim::residential_simulator::school_capacity_read(Some(1), 2, 3),
            4u32
        ),
        row!(Rule::SeaportTripFactorOrder([1, 0]), sim::with_rules(sim::seaport_trip_factor_order), [1u8, 0]),
        row!(
            Rule::BuildingStyleCheck(StyleCheck::ActiveStyles),
            sim::with_rules(sim::building_style_check),
            engine::StyleCheck::ActiveStyles
        ),
        row!(Rule::MissingMenuIcon(Some(0x77)), av_view::view3_d_win::missing_menu_icon(), Some(0x77u32)),
        row!(Rule::OpaqueOverlayMarksCovered(false), opaque_overlay_covers(), false),
        row!(Rule::ExemplarPatching(true), av_res::exemplar_patches::enabled(), true),
        row!(Rule::ClaimRul2Overrides(true), rul2_lines_kept(), 0usize),
        row!(Rule::StraightOnlyNetworks(Some(0)), av_networks::network_tool::straight_only_by(true, Some(3)), false),
        row!(Rule::AutoConnectStubNetworks(0), sim::with_rules(sim::auto_connect_stub_networks), 0u32),
        row!(
            Rule::TunnelRoutedNetworkTypes(vec![2, 6, 0, 1, 10, 12, 9, 11, 3, 8]),
            sim::with_rules(sim::tunnel_routed_network_types),
            vec![2u32, 6, 0, 1, 10, 12, 9, 11, 3, 8]
        ),
        row!(Rule::FerryMinClearance(12.5), av_networks::network_tool_ui::ferry_indicator_high(20.0, 0.0, None), true),
        row!(
            Rule::TransportMenuExtraGroups(vec![MenuGroup {
                id: EXTRA_GROUP,
                label: "Extra".to_owned(),
                icon: None,
                items: vec![ROAD_MENU]
            }]),
            av_view::view3_d_win::transport_menu_call(ROAD_MENU).a.contains(&EXTRA_GROUP),
            true
        ),
        row!(Rule::LotRoadAccessNetworks(0xc49), av_sim::lot::road_access_network_types(), 0xc49u32),
        row!(
            Rule::LotFacingNetworks { mask: 0xc49, low_priority: 0xc08 },
            av_sim::lot::lot_facing_networks(),
            engine::LotFacingNetworks { mask: 0xc49, low_priority: 0xc08 }
        ),
        row!(Rule::TransitNetworkTypes([1; 13]), av_sim::traffic_simulator::transit_network_types(), [1u32; 13]),
        row!(
            Rule::TravelTypeNetworkFlags(vec![TravelTypeFlags { travel_type: BUS, networks: 0x349 }]),
            bus_networks(),
            0x349u32
        ),
        row!(Rule::BridgeStepLateralPadding(0), av_networks::network_tool::bridge_step_lateral_padding(), 0i32),
        row!(Rule::MaxCitySide(1024), framework::city_limits::active_max_city_side(), 1024u32),
        row!(Rule::MaxRegionUnits(16), framework::city_limits::active_max_region_units(), 16u32),
        row!(Rule::RegionEdgeWalls(false), av_terrain::horizon_rules::edge_walls_follow_geometry(), true),
        row!(Rule::CityBackdrop(true), av_terrain::horizon_rules::city_backdrop(), true),
        row!(Rule::SeamApron(true), av_terrain::horizon_rules::seam_apron(), true),
        row!(
            Rule::PathPriorGroups(vec![PriorGroupRow { travel_type: 7, group: 1, rebuild_source: true }]),
            with Rule::PathPriorCheckTravelTypes(CHECKED_TRAVEL_TYPES),
            prior_policy().group_of(7),
            Some(1usize)
        ),
        row!(Rule::LeftHandMirroredPathTypes(0xfa), av_automata::path_info::left_hand_mirrored_path_types(), 0xfau32),
        row!(
            Rule::NightTextureLookup(NightLookup::ModelGroupThenId),
            av_render::model_maker::night_lookup_in_model_group(),
            true
        ),
        row!(Rule::TransportMapExtraNetworks(0x800), av_networks::network_layout_view::extra_map_networks(), 0x800u32),
    ]
}

/// Behaviour: the table holds one row per rule kind, every kind once.
/// Why: a new rule kind must get a row (its game reader) before it can be advertised as having an effect.
#[test]
fn the_rule_table_holds_every_kind_once() {
    let kinds: Vec<RuleKind> = rows().iter().map(|row| row.rule.kind()).collect();
    assert_eq!(kinds.len(), RuleKind::COUNT);
    for kind in RuleKind::ALL {
        assert_eq!(kinds.iter().filter(|k| **k == kind).count(), 1, "{kind:?}");
    }
}

/// Behaviour: for each rule kind, a running mod's `Set` reaches the reader the game calls after the host's frame
/// step, its `Reset` of that kind brings the original game's answer back, and after setting every kind at once a
/// `ResetAll` brings every original answer back.
/// Why: a rule is a mod's way to change the game; the merge, its translation and the engine's reader must all hold
/// for the value to have an effect, and a mod must be able to take it back.
#[test]
fn a_mods_rule_moves_the_games_reader_and_its_reset_brings_the_original_back() {
    let _held = Held::new();
    let rows = rows();
    let original: Vec<String> = rows.iter().map(|row| (row.read)()).collect();
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![Linked { locales: &[], manifest: PROBE, entry: probe }];
    install(load(paths(dir.path()), "rule-probe", Some("rule-probe@0.1.0"), linked));

    for (row, original) in rows.iter().zip(&original) {
        let kind = row.rule.kind();
        assert_ne!(*original, row.moved, "{kind:?}: the sample value must move the reader");
        let with = row.with.iter();
        probe_sends(with.clone().chain([&row.rule]).map(|rule| RuleCommand::Set(rule.clone())).collect());
        assert_eq!((row.read)(), row.moved, "{kind:?}: the mod's value");
        probe_sends([kind].into_iter().chain(with.map(Rule::kind)).map(RuleCommand::Reset).collect());
        assert_eq!((row.read)(), *original, "{kind:?}: reset to the original");
    }

    probe_sends(rows.iter().map(|row| RuleCommand::Set(row.rule.clone())).collect());
    for row in &rows {
        assert_eq!((row.read)(), row.moved, "{:?}: set with every other kind", row.rule.kind());
    }
    probe_sends(vec![RuleCommand::ResetAll]);
    for (row, original) in rows.iter().zip(&original) {
        assert_eq!((row.read)(), *original, "{:?}: after ResetAll", row.rule.kind());
    }
    assert!(engine::is_original(), "every kind is the original game's again");
}

// --- A wasm guest -------------------------------------------------------------------------------------------------

/// A signed LEB128 number, as a wasm `i32.const` immediate.
fn sleb(mut value: i64, out: &mut Vec<u8>) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        let done = (value == 0 && byte & 0x40 == 0) || (value == -1 && byte & 0x40 != 0);
        out.push(if done { byte } else { byte | 0x80 });
        if done {
            return;
        }
    }
}

/// An unsigned LEB128 number, as a wasm length or index.
fn uleb(mut value: usize, out: &mut Vec<u8>) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        out.push(if value == 0 { byte } else { byte | 0x80 });
        if value == 0 {
            return;
        }
    }
}

fn section(id: u8, body: &[u8], out: &mut Vec<u8>) {
    out.push(id);
    uleb(body.len(), out);
    out.extend_from_slice(body);
}

fn name(text: &str, out: &mut Vec<u8>) {
    uleb(text.len(), out);
    out.extend_from_slice(text.as_bytes());
}

fn i32_const(value: i64, out: &mut Vec<u8>) {
    out.push(0x41);
    sleb(value, out);
}

/// Where the guest keeps its two commands and the number of months it has seen.
const FIRST_AT: i64 = 1024;
const SECOND_AT: i64 = 1536;
const SEEN_AT: i64 = 2000;

/// The module of a guest (API 1.1) that subscribes to `Month`; at its first month it sends the wire command `first`,
/// at every later one `second`. Equivalent text:
///
/// ```text
/// (module
///   (import "host" "subscribe" (func $subscribe (param i32)))
///   (import "host" "command" (func $command (param i32 i32)))
///   (memory (export "memory") 1)
///   (func (export "mod_alloc") (param i32) (result i32) (i32.const 8192))
///   (func (export "mod_free") (param i32 i32))
///   (func (export "mod_api") (result i32) (i32.const 0x10001))
///   (func (export "mod_register") (call $subscribe (i32.const 2)))
///   (func (export "mod_call") (param i32 i32 i32) (result i64)
///     (if (i32.eqz (i32.load (i32.const 2000)))
///       (then (call $command (i32.const 1024) (i32.const <first>)))
///       (else (call $command (i32.const 1536) (i32.const <second>))))
///     (i32.store (i32.const 2000) (i32.const 1))
///     (i64.const 0))
///   (func (export "mod_job") (param i32 i32 i32))
///   (data (i32.const 1024) "<first>")
///   (data (i32.const 1536) "<second>"))
/// ```
fn rule_guest(first: &[u8], second: &[u8]) -> Vec<u8> {
    const I32: u8 = 0x7f;
    const I64: u8 = 0x7e;
    let mut out = b"\0asm\x01\0\0\0".to_vec();
    // Types: 0 (i32), 1 (i32 i32), 2 () -> i32, 3 (), 4 (i32 i32 i32) -> i64, 5 (i32) -> i32, 6 (i32 i32 i32).
    let types: [(&[u8], &[u8]); 7] = [
        (&[I32], &[]),
        (&[I32, I32], &[]),
        (&[], &[I32]),
        (&[], &[]),
        (&[I32; 3], &[I64]),
        (&[I32], &[I32]),
        (&[I32; 3], &[]),
    ];
    let mut body = Vec::new();
    uleb(types.len(), &mut body);
    for (params, results) in types {
        body.push(0x60);
        uleb(params.len(), &mut body);
        body.extend_from_slice(params);
        uleb(results.len(), &mut body);
        body.extend_from_slice(results);
    }
    section(1, &body, &mut out);
    // Imports: host.subscribe (function 0), host.command (function 1).
    let mut body = vec![2];
    for (field, ty) in [("subscribe", 0), ("command", 1)] {
        name("host", &mut body);
        name(field, &mut body);
        body.extend_from_slice(&[0x00, ty]);
    }
    section(2, &body, &mut out);
    // Functions 2..=7: mod_alloc, mod_free, mod_api, mod_register, mod_call, mod_job.
    section(3, &[6, 5, 1, 2, 3, 4, 6], &mut out);
    // One memory of one page.
    section(5, &[1, 0x00, 1], &mut out);
    let mut body = vec![7];
    for (field, kind, index) in [
        ("memory", 0x02, 0),
        ("mod_alloc", 0x00, 2),
        ("mod_free", 0x00, 3),
        ("mod_api", 0x00, 4),
        ("mod_register", 0x00, 5),
        ("mod_call", 0x00, 6),
        ("mod_job", 0x00, 7),
    ] {
        name(field, &mut body);
        body.extend_from_slice(&[kind, index]);
    }
    section(7, &body, &mut out);
    let mut alloc = vec![0];
    i32_const(8192, &mut alloc);
    let mut api = vec![0];
    i32_const(0x10001, &mut api);
    let mut register = vec![0];
    i32_const(i64::from(Hook::Month.wire_id()), &mut register);
    register.extend_from_slice(&[0x10, 0]);
    let mut call = vec![0];
    i32_const(SEEN_AT, &mut call);
    call.extend_from_slice(&[0x28, 2, 0, 0x45, 0x04, 0x40]);
    i32_const(FIRST_AT, &mut call);
    i32_const(i64::try_from(first.len()).expect("small"), &mut call);
    call.extend_from_slice(&[0x10, 1, 0x05]);
    i32_const(SECOND_AT, &mut call);
    i32_const(i64::try_from(second.len()).expect("small"), &mut call);
    call.extend_from_slice(&[0x10, 1, 0x0b]);
    i32_const(SEEN_AT, &mut call);
    i32_const(1, &mut call);
    call.extend_from_slice(&[0x36, 2, 0, 0x42, 0]);
    let mut body = vec![6];
    for mut code in [alloc, vec![0], api, register, call, vec![0]] {
        code.push(0x0b);
        uleb(code.len(), &mut body);
        body.extend_from_slice(&code);
    }
    section(10, &body, &mut out);
    let mut body = vec![2];
    for (at, bytes) in [(FIRST_AT, first), (SECOND_AT, second)] {
        body.push(0);
        i32_const(at, &mut body);
        body.push(0x0b);
        uleb(bytes.len(), &mut body);
        body.extend_from_slice(bytes);
    }
    section(11, &body, &mut out);
    out
}

/// Packs `code` as the wasm mod `id` (capability `rules`) in the mods folder of `paths`.
fn pack_wasm(paths: &ModPaths, id: &str, code: &[u8]) {
    let manifest = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.1\"\nkind = \"wasm\"\ncapabilities = [\"rules\"]\n"
    );
    let file = std::fs::File::create(paths.mods_dir.join(format!("{id}.{}", av_mods::names::PACKAGE_EXTENSION)))
        .expect("the package is made");
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default();
    for (entry, bytes) in [(av_mods::names::MANIFEST_FILE, manifest.as_bytes()), (av_mods::names::WASM_FILE, code)] {
        zip.start_file(entry, options).expect("an entry");
        zip.write_all(bytes).expect("written");
    }
    zip.finish().expect("the package is closed");
}

/// Behaviour: a wasm guest's `Rules::Set(MaxCitySide)` widens the city the engine opens once the host's frame step
/// ran, and its later `Reset` brings the original game's 256 cells back.
/// Why: a wasm mod's rule goes through the guest ABI and the runtime's own merge before the host publishes it.
#[test]
fn a_wasm_guests_rule_widens_the_city_and_its_reset_narrows_it_again() {
    let _held = Held::new();
    let first = avenue_mod_api::wire::to_bytes(&Command::Rules(RuleCommand::Set(Rule::MaxCitySide(1024))));
    let second = avenue_mod_api::wire::to_bytes(&Command::Rules(RuleCommand::Reset(RuleKind::MaxCitySide)));
    let dir = tempfile::tempdir().expect("a temp folder");
    let paths = paths(dir.path());
    pack_wasm(&paths, "rule-guest", &rule_guest(&first, &second));
    let mods = load(paths, "rule-guest", None, Vec::new());
    assert!(mods.has_running(), "the guest runs: {:?}", mods.log_lines("rule-guest"));
    install(mods);
    assert_eq!(framework::city_limits::active_max_city_side(), engine::ORIGINAL_MAX_CITY_SIDE);

    month_then_frame();
    assert_eq!(framework::city_limits::active_max_city_side(), 1024, "the guest's rule");
    month_then_frame();
    assert_eq!(framework::city_limits::active_max_city_side(), engine::ORIGINAL_MAX_CITY_SIDE, "its reset");
}
