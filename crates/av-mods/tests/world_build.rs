//! The world reads and the build commands of the mod API (`SimView::cells` / `hovered_cell` / `resource_loaded` /
//! `plugin_file_loaded` behind `sim-read`, `NetworkCommand::Drag` behind `networks`, `LotCommand::PlaceZoneCells` behind
//! `sim-write`). These rules of the mod host exist only in Avenue: the original has no mod API.

use std::path::Path;

use av_mods::{ChoiceStore, Choices, Linked, LoadOptions, ModPaths, Mods, Timing, WorldView, run_inline};
use avenue_mod_api::{
    API, CellGrid, CellInfo, CellRect, CellXZ, Command, Date, Hook, Hooks, MAX_ZONE_CELLS, Money, MonthEvent,
    NativeMod, NetworkKind, ObjRef, Registrar, SimHost, ZoneKind, ZoneType,
};
use avenue_mod_api::{LotCommand, NetworkCommand};

/// A 64×64 city whose world reads answer fixed values.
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
    fn saved_id(&self, object: ObjRef) -> Option<u64> {
        Some(object.raw())
    }
    fn cells(&self, rect: CellRect) -> Option<CellGrid> {
        let (origin, width, height) = CellGrid::clip(rect, self.city_cells())?;
        let water = CellInfo { is_water: true, ..CellInfo::default() };
        CellGrid::new(origin, width, height, vec![water; (width * height) as usize])
    }
    fn hovered_cell(&self) -> Option<CellXZ> {
        Some(CellXZ { x: 12, z: 34 })
    }
    fn resource_loaded(&self, type_id: u32, group: u32, instance: u32) -> bool {
        (type_id, group, instance) == (1, 2, 3)
    }
    fn plugin_file_loaded(&self, name_part: &str) -> bool {
        name_part == "NetworkAddonMod"
    }
}

fn cell(x: i32, z: i32) -> CellXZ {
    CellXZ { x, z }
}

/// Reads the world on the month and asks for every kind of build, good and bad.
struct Builder;

impl Hooks for Builder {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Month);
    }

    fn month(&self, host: &mut dyn SimHost, _e: &mut MonthEvent) {
        let grid = host.cells(CellRect { x0: -4, z0: 60, x1: 1, z1: 99 });
        let line = format!(
            "cells={:?} water={:?} hovered={:?} resource={} missing={} nam={} long={}",
            grid.as_ref().map(|g| (g.origin(), g.width(), g.height())),
            grid.as_ref().and_then(|g| g.get(cell(1, 63))).map(|c| c.is_water),
            host.hovered_cell(),
            host.resource_loaded(1, 2, 3),
            host.resource_loaded(1, 2, 4),
            host.plugin_file_loaded("NetworkAddonMod"),
            host.plugin_file_loaded(&"x".repeat(avenue_mod_api::world::MAX_PLUGIN_NAME_BYTES + 1)),
        );
        host.log(&line);
        host.command(Command::Network(NetworkCommand::Drag {
            kind: NetworkKind::Avenue,
            from: cell(1, 2),
            to: cell(9, 2),
        }));
        host.command(Command::Network(NetworkCommand::Drag {
            kind: NetworkKind::Pipe,
            from: cell(1, 2),
            to: cell(9, 2),
        }));
        host.command(Command::Network(NetworkCommand::Drag {
            kind: NetworkKind::Road,
            from: cell(1, 2),
            to: cell(64, 2),
        }));
        host.command(Command::Network(NetworkCommand::Drag {
            kind: NetworkKind::Road,
            from: cell(-1, 2),
            to: cell(3, 2),
        }));
        host.command(Command::Lots(LotCommand::PlaceZoneCells {
            zone: ZoneKind::ResidentialMedium,
            cells: vec![cell(5, 5), cell(5, 6)],
            auto_streets: false,
        }));
        host.command(Command::Lots(LotCommand::PlaceZoneCells {
            zone: ZoneKind::Airport,
            cells: vec![cell(5, 5)],
            auto_streets: true,
        }));
        host.command(Command::Lots(LotCommand::PlaceZoneCells {
            zone: ZoneKind::None,
            cells: Vec::new(),
            auto_streets: true,
        }));
        host.command(Command::Lots(LotCommand::PlaceZoneCells {
            zone: ZoneKind::CommercialLow,
            cells: vec![cell(5, 5), cell(5, 64)],
            auto_streets: true,
        }));
        host.command(Command::Lots(LotCommand::PlaceZoneCells {
            zone: ZoneKind::CommercialLow,
            cells: vec![cell(1, 1); MAX_ZONE_CELLS + 1],
            auto_streets: true,
        }));
    }
}

fn builder() -> NativeMod {
    NativeMod { api: API, create: || -> Box<dyn Hooks> { Box::new(Builder) } }
}

fn manifest(extra: &str) -> &'static str {
    let text = format!(
        "id = \"builder\"\nname = \"builder\"\nversion = \"1.0.0\"\napi = \"1.0\"\nkind = \"native\"\n{extra}\n[native]\nbuild = \"test\"\n"
    );
    Box::leak(text.into_boxed_str())
}

fn load(dir: &Path, manifest: &'static str) -> Mods {
    let paths = ModPaths { mods_dir: dir.join("mods"), settings_dir: dir.join("settings") };
    std::fs::create_dir_all(&paths.mods_dir).expect("the folder is made");
    let parsed = av_mods::Manifest::parse(manifest).expect("a valid manifest");
    let mut choices = Choices::default();
    choices.set_enabled(parsed.id.clone(), true);
    choices.set_trusted(parsed.trust_key(), true);
    ChoiceStore::in_folder(&paths.settings_dir).save(&choices).expect("choices are saved");
    Mods::load(LoadOptions {
        paths: Some(paths),
        linked: vec![Linked { locales: &[], manifest, entry: builder }],
        build: "test".to_owned(),
        timing: Timing::Deterministic,
        spawn: run_inline(),
    })
}

fn month(mods: &mut Mods) -> Vec<Command> {
    let mut out = Vec::new();
    mods.month(&World, &mut MonthEvent { date: Date::default() }, &mut out);
    out.into_iter().map(|order| order.command).collect()
}

fn log(mods: &Mods) -> Vec<String> {
    mods.log_lines("builder").iter().map(|line| (*line).to_owned()).collect()
}

fn avenue() -> Command {
    Command::Network(NetworkCommand::Drag { kind: NetworkKind::Avenue, from: cell(1, 2), to: cell(9, 2) })
}

fn medium_residential() -> Command {
    Command::Lots(LotCommand::PlaceZoneCells {
        zone: ZoneKind::ResidentialMedium,
        cells: vec![cell(5, 5), cell(5, 6)],
        auto_streets: false,
    })
}

/// Behaviour: with none of the capabilities listed, every world read answers its default and every build command is
/// dropped with a line in the mod's log that names the missing capability.
#[test]
fn world_reads_and_builds_are_denied_when_the_list_omits_them() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), manifest("capabilities = [\"funds\"]"));
    assert_eq!(month(&mut mods), []);
    let log = log(&mods);
    assert!(
        log.iter().any(|l| l
            .contains("cells=None water=None hovered=None resource=false missing=false nam=false long=false")),
        "{log:?}"
    );
    assert_eq!(log.iter().filter(|l| l.contains("\"networks\"")).count(), 4, "{log:?}");
    assert_eq!(log.iter().filter(|l| l.contains("\"sim-write\"")).count(), 5, "{log:?}");
}

/// Behaviour: with the capabilities listed, the reads answer the world's values (the rectangle clipped to the city, a
/// plugin name over the cap refused) and only the well-formed builds come out, in queue order; each dropped one says
/// why in the mod's log.
#[test]
fn world_reads_and_builds_are_allowed_when_declared() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), manifest("capabilities = [\"sim-read\", \"sim-write\", \"networks\"]"));
    assert_eq!(month(&mut mods), [avenue(), medium_residential()]);
    let log = log(&mods);
    assert!(
        log.iter().any(|l| l.contains("cells=Some((CellXZ { x: 0, z: 60 }, 2, 4)) water=Some(true)")
            && l.contains("hovered=Some(CellXZ { x: 12, z: 34 }) resource=true missing=false nam=true long=false")),
        "{log:?}"
    );
    assert!(log.iter().any(|l| l.contains("Pipe") && l.contains("cannot be dragged")), "{log:?}");
    assert_eq!(log.iter().filter(|l| l.contains("outside the city")).count(), 3, "{log:?}");
    assert!(log.iter().any(|l| l.contains("Airport") && l.contains("cannot be placed")), "{log:?}");
    let bounds = format!("a zone needs 1..={MAX_ZONE_CELLS} cells");
    assert_eq!(log.iter().filter(|l| l.contains(&bounds)).count(), 2, "none and too many: {log:?}");
}

/// Behaviour: each build command needs its own capability: `networks` alone lays networks but zones nothing, and
/// `sim-write` alone zones but lays nothing.
#[test]
fn each_build_command_needs_its_own_capability() {
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), manifest("capabilities = [\"networks\"]"));
    assert_eq!(month(&mut mods), [avenue()]);
    let dir = tempfile::tempdir().expect("a temp folder");
    let mut mods = load(dir.path(), manifest("capabilities = [\"sim-write\"]"));
    assert_eq!(month(&mut mods), [medium_residential()]);
}
