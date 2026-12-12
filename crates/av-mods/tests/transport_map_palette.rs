//! The palette hook of the transport map (API 1.2): every subscriber's colours, kept apart per mod in load order,
//! and only for mods that hold the `ui` capability.

use std::path::Path;

use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModId, ModPaths, Mods, Timing, WorldView, run_inline};
use avenue_mod_api::{
    API, CellXZ, Date, Hook, Hooks, MapColour, Money, NativeMod, ObjRef, Registrar, SimView, TransportMapPaletteEvent,
    ZoneType,
};

/// A manifest of a native mod with the capabilities `caps`, loaded after `after` when it is not empty.
fn manifest(id: &str, caps: &str, after: &str) -> &'static str {
    let load = if after.is_empty() { String::new() } else { format!("[load]\nafter = [\"{after}\"]\n") };
    let text = format!(
        "id = \"{id}\"\nname = \"{id}\"\nversion = \"1.0.0\"\napi = \"1.2\"\nkind = \"native\"\ncapabilities = [{caps}]\n{load}[native]\nbuild = \"test\"\n"
    );
    Box::leak(text.into_boxed_str())
}

struct World;

impl WorldView for World {
    fn date(&self) -> Date {
        Date::default()
    }
    fn funds(&self) -> Money {
        Money(0)
    }
    fn residential_population(&self) -> u32 {
        0
    }
    fn city_cells(&self) -> (u32, u32) {
        (64, 64)
    }
    fn zone_at(&self, _cell: CellXZ) -> Option<ZoneType> {
        None
    }
    fn saved_id(&self, _object: ObjRef) -> Option<u64> {
        None
    }
}

/// Styles every network of the event in `ARGB`, plus network 0 (which the event never lists).
struct Styler<const ARGB: u32>;

impl<const ARGB: u32> Hooks for Styler<ARGB> {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::TransportMapPalette);
    }
    fn transport_map_palette(&self, _view: &dyn SimView, e: &TransportMapPaletteEvent) -> Vec<MapColour> {
        e.networks().map(|network_type| MapColour { network_type, argb: ARGB }).collect()
    }
}

fn styler<const ARGB: u32>() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Styler::<ARGB>) } }
}

fn start(dir: &Path, linked: Vec<Linked>, ids: &[&str]) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    std::fs::create_dir_all(&paths.settings_dir).expect("the folder is made");
    let mut choices = Choices::default();
    for id in ids {
        choices.set_enabled(ModId::new(*id).expect("a valid id"), true);
        choices.set_trusted(format!("{id}@1.0.0"), true);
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

/// Behaviour: the palette site returns each subscriber's colours with its id, in load order and not merged; a mod
/// without the `ui` capability is not called; with no subscriber the answer is empty.
/// Why: the host merges per network (last writer wins) and names both mods on a conflict, so it needs the owners.
#[test]
fn the_palette_answers_stay_apart_per_mod_in_load_order() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let linked = vec![
        Linked { locales: &[], manifest: manifest("b", "\"ui\"", "a"), entry: styler::<0xff00_ff00> },
        Linked { locales: &[], manifest: manifest("a", "\"ui\"", ""), entry: styler::<0xff00_00ff> },
        Linked { locales: &[], manifest: manifest("plain", "", "b"), entry: styler::<0xffff_0000> },
    ];
    let mut mods = start(dir.path(), linked, &["a", "b", "plain"]);
    assert!(mods.wants(Hook::TransportMapPalette));
    let event = TransportMapPaletteEvent { revision: 1, base: [0; 14], extra_networks: (1 << 7) | (1 << 11) };
    let answers = mods.transport_map_palette(&World, &event, &mut Vec::new());
    let colours = |argb| vec![MapColour { network_type: 7, argb }, MapColour { network_type: 11, argb }];
    let id = |id: &str| ModId::new(id).expect("a valid id");
    assert_eq!(answers, [(id("a"), colours(0xff00_00ff)), (id("b"), colours(0xff00_ff00))]);

    let empty = tempfile::tempdir().expect("a temp folder");
    let mut none = start(empty.path(), Vec::new(), &[]);
    assert!(none.transport_map_palette(&World, &event, &mut Vec::new()).is_empty());
}
