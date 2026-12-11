//! The session host (`av_qa-host`): one process per session holding one headless game (`av_e2e::Game`, the null
//! GPU and the virtual clock of the e2e tests), serving the engine's requests (crate `proto`) one at a time on the
//! game thread. It ends on `close`, after its idle time without a request, or when the game panics (the answer to
//! that request says so).
//!
//! Every request that changes the game is journaled with its arguments, and every `expect` with what it found, so
//! `qa.record` can turn a session into an e2e test that replays it with the same `Game` calls.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use av_e2e::qa::{FixturePlace, at_path, compare, debug_json, read, save_diff};
use av_e2e::read::Area;
use av_e2e::state::Zone;
use av_e2e::{Btn, Game, Menu, Net, Template};
use avenue_mod_api::SettingValue;
use serde_json::{Value, json};

use crate::proto::{self, Answer, Request};

/// The operations of a session, as the API's `Session` methods (api.d.ts) name them.
pub const SESSION_OPS: &[&str] = &[
    "info",
    "newCity",
    "loadFixture",
    "loadCityFromData",
    "template",
    "tap",
    "tapText",
    "click",
    "hover",
    "drag",
    "key",
    "typeText",
    "mapClick",
    "dragCells",
    "showCells",
    "openMenu",
    "pick",
    "pickNet",
    "pickTool",
    "cancel",
    "pause",
    "resume",
    "setSpeed",
    "runDays",
    "runMonths",
    "frames",
    "date",
    "funds",
    "population",
    "currentTool",
    "modal",
    "paused",
    "speed",
    "inCity",
    "cityName",
    "established",
    "zoneAt",
    "windows",
    "uiTree",
    "catalog",
    "dump",
    "dumpCells",
    "snapshot",
    "lots",
    "checkInvariants",
    "checkSaveReload",
    "shot",
    "save",
    "reload",
    "saveDiff",
    "placeZone",
    "placeNetwork",
    "placeLot",
    "demolish",
    "flatten",
    "setFunds",
    "command",
    "mods.list",
    "mods.enable",
    "mods.setting",
    "expect",
    "journal",
    "clearJournal",
];

/// The operations that change the game: the journal keeps them for `qa.record` (crate `record` replays each).
pub const JOURNALED_OPS: &[&str] = &[
    "newCity",
    "loadFixture",
    "loadCityFromData",
    "template",
    "tap",
    "tapText",
    "click",
    "hover",
    "drag",
    "key",
    "typeText",
    "mapClick",
    "dragCells",
    "showCells",
    "openMenu",
    "pick",
    "pickNet",
    "pickTool",
    "cancel",
    "pause",
    "resume",
    "setSpeed",
    "runDays",
    "runMonths",
    "frames",
    "save",
    "reload",
    "placeZone",
    "placeNetwork",
    "placeLot",
    "demolish",
    "flatten",
    "setFunds",
    "command",
    "mods.enable",
    "mods.setting",
];

/// Every menu of the game's tool bar, for the names a script uses.
pub const MENUS: [Menu; 24] = [
    Menu::Roads,
    Menu::Highways,
    Menu::Rail,
    Menu::Transit,
    Menu::Air,
    Menu::Sea,
    Menu::ZoneR,
    Menu::ZoneC,
    Menu::ZoneI,
    Menu::Power,
    Menu::Water,
    Menu::Garbage,
    Menu::Police,
    Menu::Fire,
    Menu::Health,
    Menu::Education,
    Menu::Parks,
    Menu::Landmarks,
    Menu::Rewards,
    Menu::Trees,
    Menu::Raise,
    Menu::Lower,
    Menu::Level,
    Menu::Bulldoze,
];

/// Every network a tool lays.
pub const NETS: [Net; 12] = [
    Net::Road,
    Net::OneWayRoad,
    Net::Avenue,
    Net::Street,
    Net::GroundHighway,
    Net::Highway,
    Net::Rail,
    Net::Monorail,
    Net::LightRail,
    Net::Subway,
    Net::PowerLine,
    Net::Pipe,
];

pub fn menu_of(name: &str) -> Result<Menu, String> {
    MENUS.into_iter().find(|m| format!("{m:?}").eq_ignore_ascii_case(name)).ok_or_else(|| {
        let names: Vec<String> = MENUS.iter().map(|m| format!("{m:?}")).collect();
        format!("no menu {name:?}; the menus are {}", names.join(", "))
    })
}

pub fn net_of(name: &str) -> Result<Net, String> {
    NETS.into_iter().find(|n| n.name().eq_ignore_ascii_case(name)).ok_or_else(|| {
        let names: Vec<&str> = NETS.iter().map(|n| n.name()).collect();
        format!("no network {name:?}; the networks are {}", names.join(", "))
    })
}

pub fn zone_of(name: &str) -> Result<Zone, String> {
    (0..=15).map(Zone::from_raw).find(|z| format!("{z:?}").eq_ignore_ascii_case(name)).ok_or_else(|| {
        let names: Vec<String> = (0..=15).map(|v| format!("{:?}", Zone::from_raw(v))).collect();
        format!("no zone {name:?}; the zones are {}", names.join(", "))
    })
}

pub fn button_of(name: Option<&str>) -> Result<Btn, String> {
    match name.unwrap_or("left").to_ascii_lowercase().as_str() {
        "left" => Ok(Btn::Left),
        "right" => Ok(Btn::Right),
        "middle" => Ok(Btn::Middle),
        other => Err(format!("no mouse button {other:?}: left, right or middle")),
    }
}

pub fn template_of(name: &str) -> Result<Template, String> {
    match name.to_ascii_lowercase().as_str() {
        "flatempty" | "flat_empty" | "flat" => Ok(Template::FlatEmpty),
        "basic" => Ok(Template::Basic),
        "traffic" => Ok(Template::Traffic),
        other => Err(format!("no template {other:?}: flatEmpty, basic or traffic")),
    }
}

/// A mod setting's value from JSON.
pub fn setting_of(v: &Value) -> Result<SettingValue, String> {
    match v {
        Value::Bool(b) => Ok(SettingValue::Bool(*b)),
        Value::Number(n) if n.is_i64() => Ok(SettingValue::Int(n.as_i64().unwrap_or(0))),
        Value::Number(n) => Ok(SettingValue::Float(n.as_f64().unwrap_or(0.0))),
        Value::String(s) => Ok(SettingValue::Text(s.clone())),
        other => Err(format!("a setting is a boolean, a number or a string, not {other}")),
    }
}

/// The text an `expect` value compares as: a string itself, anything else its JSON.
pub fn expected_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// The arguments of one request, read by position.
pub struct Args<'a>(pub &'a [Value]);

/// A whole number a script sent as a float (`2.0`), when it fits an `i64`.
#[expect(clippy::cast_possible_truncation, reason = "checked whole and within the i64 range first")]
fn whole(f: f64) -> Option<i64> {
    (f.fract() == 0.0 && (-9.2e18..9.2e18).contains(&f)).then_some(f as i64)
}

impl Args<'_> {
    fn get(&self, i: usize) -> Option<&Value> {
        self.0.get(i).filter(|v| !v.is_null())
    }

    pub fn str(&self, i: usize, what: &str) -> Result<String, String> {
        self.opt_str(i).ok_or_else(|| format!("argument {} ({what}) must be a string", i + 1))
    }

    pub fn opt_str(&self, i: usize) -> Option<String> {
        self.get(i).and_then(Value::as_str).map(str::to_string)
    }

    pub fn int(&self, i: usize, what: &str) -> Result<i64, String> {
        let v = self.get(i).ok_or_else(|| format!("argument {} ({what}) is missing", i + 1))?;
        v.as_i64()
            .or_else(|| whole(v.as_f64()?))
            .ok_or_else(|| format!("argument {} ({what}) must be a whole number, not {v}", i + 1))
    }

    pub fn i32(&self, i: usize, what: &str) -> Result<i32, String> {
        i32::try_from(self.int(i, what)?).map_err(|_| format!("argument {} ({what}) is out of range", i + 1))
    }

    pub fn u32(&self, i: usize, what: &str) -> Result<u32, String> {
        u32::try_from(self.int(i, what)?).map_err(|_| format!("argument {} ({what}) is out of range", i + 1))
    }

    #[expect(clippy::cast_possible_truncation, reason = "a script number is an f64; the game takes an f32")]
    pub fn f32(&self, i: usize, what: &str) -> Result<f32, String> {
        let v = self.get(i).ok_or_else(|| format!("argument {} ({what}) is missing", i + 1))?;
        v.as_f64().map(|f| f as f32).ok_or_else(|| format!("argument {} ({what}) must be a number", i + 1))
    }

    pub fn bool(&self, i: usize, what: &str) -> Result<bool, String> {
        self.get(i).and_then(Value::as_bool).ok_or_else(|| format!("argument {} ({what}) must be true or false", i + 1))
    }

    /// `[a, b]`.
    pub fn pair(&self, i: usize, what: &str) -> Result<(i32, i32), String> {
        pair_of(self.get(i), what)
    }

    pub fn obj(&self, i: usize) -> serde_json::Map<String, Value> {
        self.get(i).and_then(Value::as_object).cloned().unwrap_or_default()
    }

    pub fn value(&self, i: usize) -> Value {
        self.get(i).cloned().unwrap_or(Value::Null)
    }

    /// Four numbers: x1, z1, x2, z2 from position `i`.
    pub fn rect(&self, i: usize) -> Result<(i32, i32, i32, i32), String> {
        Ok((self.i32(i, "x1")?, self.i32(i + 1, "z1")?, self.i32(i + 2, "x2")?, self.i32(i + 3, "z2")?))
    }
}

fn pair_of(v: Option<&Value>, what: &str) -> Result<(i32, i32), String> {
    let bad = || format!("{what} must be a pair [a, b] of whole numbers");
    let items = v.and_then(Value::as_array).ok_or_else(bad)?;
    let num = |x: &Value| x.as_i64().and_then(|n| i32::try_from(n).ok());
    match items.as_slice() {
        [a, b] => Ok((num(a).ok_or_else(bad)?, num(b).ok_or_else(bad)?)),
        _ => Err(bad()),
    }
}

/// A host's own state next to the game.
pub struct HostState {
    pub name: String,
    /// The session's folder: saves, shots.
    pub dir: PathBuf,
    pub journal: Vec<Value>,
    pub last_save: Option<PathBuf>,
}

fn unit<T>(r: Result<T, String>) -> Result<Value, String> {
    r.map(|_| Value::Null)
}

fn lines_of(block: &avenue::city_dump::Block, kinds: &[String]) -> Vec<String> {
    block
        .order
        .iter()
        .filter_map(|key| block.records.get(key))
        .filter(|line| kinds.is_empty() || kinds.iter().any(|k| line.split(' ').next() == Some(k.as_str())))
        .cloned()
        .collect()
}

fn kinds_of(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

fn check(r: Result<(), String>) -> Value {
    match r {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "problems": e }),
    }
}

/// One request on the game thread.
pub fn dispatch(g: &Game, st: &mut HostState, op: &str, args: &[Value]) -> Result<Value, String> {
    let a = Args(args);
    let result = run_op(g, st, op, &a)?;
    if JOURNALED_OPS.contains(&op) {
        st.journal.push(json!({ "op": op, "args": args }));
    }
    Ok(result)
}

fn run_op(g: &Game, st: &mut HostState, op: &str, a: &Args<'_>) -> Result<Value, String> {
    match op {
        "info" => Ok(json!({
            "name": st.name,
            "pid": std::process::id(),
            "host": std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default(),
            "deterministic": framework::clock::deterministic(),
            "inCity": g.in_city(),
            "city": g.k.city_name(),
            "frames": g.frame_count(),
            "dir": st.dir.display().to_string(),
        })),
        "newCity" => match a.opt_str(0) {
            Some(name) => unit(g.enter_new_city_named(&name)),
            None => unit(g.enter_new_city()),
        },
        "loadFixture" => {
            let place = a.obj(1);
            let field = |k: &str| place.get(k).and_then(Value::as_str).map(str::to_string);
            let place = FixturePlace { region: field("region"), file: field("file"), city: field("city") };
            unit(g.load_fixture(&a.str(0, "fixture")?, &place))
        }
        "loadCityFromData" => unit(g.load_city_from_data(&a.str(0, "region")?, &a.str(1, "file")?, &a.str(2, "city")?)),
        "template" => unit(g.load_template(template_of(&a.str(0, "template")?)?)),
        "tap" => match a.0.first() {
            Some(Value::String(path)) => unit(g.tap_path(path)),
            _ => unit(g.tap(a.u32(0, "window id")?)),
        },
        "tapText" => unit(g.tap_text(&a.str(0, "text")?)),
        "click" => unit(g.click_button(a.i32(0, "x")?, a.i32(1, "y")?, button_of(a.opt_str(2).as_deref())?)),
        "hover" => unit(g.hover(a.i32(0, "x")?, a.i32(1, "y")?)),
        "drag" => {
            let o = a.obj(2);
            let b = button_of(o.get("button").and_then(Value::as_str))?;
            let steps = o.get("steps").and_then(Value::as_u64).map_or(8, |s| s.clamp(1, 1000) as u32);
            unit(g.drag(a.pair(0, "from")?, a.pair(1, "to")?, b, steps))
        }
        "key" => unit(g.key(&a.str(0, "key")?)),
        "typeText" => unit(g.type_text(&a.str(0, "text")?)),
        "mapClick" => unit(g.map_click(a.i32(0, "x")?, a.i32(1, "z")?, button_of(a.opt_str(2).as_deref())?)),
        "dragCells" => {
            let cells = a.value(0);
            let list = cells.as_array().ok_or("cells must be a list of [x, z]")?;
            let cells = list.iter().map(|c| pair_of(Some(c), "a cell")).collect::<Result<Vec<_>, _>>()?;
            unit(g.drag_cells(&cells))
        }
        "showCells" => {
            let (x1, z1, x2, z2) = a.rect(0)?;
            unit(g.show_cells(x1, z1, x2, z2))
        }
        "openMenu" => unit(g.open_menu(menu_of(&a.str(0, "menu")?)?)),
        "pick" => unit(g.pick(menu_of(&a.str(0, "menu")?)?, a.u32(1, "item")?)),
        "pickNet" => unit(g.pick_net(net_of(&a.str(0, "net")?)?)),
        "pickTool" => unit(g.pick_tool_button(menu_of(&a.str(0, "menu")?)?, &a.str(1, "tool")?)),
        "cancel" => unit(g.cancel()),
        "pause" => {
            g.pause();
            Ok(Value::Null)
        }
        "resume" => {
            g.resume();
            Ok(Value::Null)
        }
        "setSpeed" => unit(g.set_speed(a.u32(0, "speed")?)),
        "runDays" | "runMonths" => {
            let n = a.int(0, "count")?;
            let stats = if op == "runDays" { g.run_days(n)? } else { g.run_months(n)? };
            Ok(
                json!({ "frames": stats.frames, "wallMs": u64::try_from(stats.wall_ms).unwrap_or(u64::MAX), "days": stats.days }),
            )
        }
        "frames" => {
            g.frames(a.u32(0, "count")?);
            Ok(Value::Null)
        }
        "date" => {
            let d = g.date()?;
            Ok(json!({ "year": d.year, "month": d.month, "day": d.day, "dayNumber": d.day_number }))
        }
        "funds" => Ok(json!(g.funds()?)),
        "population" => Ok(json!(g.population()?)),
        "currentTool" => Ok(json!(g.current_tool())),
        "modal" => Ok(json!(g.modal())),
        "paused" => Ok(json!(g.paused())),
        "speed" => Ok(json!(g.speed().map(av_e2e::state::sim::SimSpeed::raw))),
        "inCity" => Ok(json!(g.in_city())),
        "cityName" => Ok(json!(g.k.city_name())),
        "established" => Ok(json!(g.established()?)),
        "zoneAt" => Ok(json!(format!("{:?}", g.zone(a.i32(0, "x")?, a.i32(1, "z")?)?))),
        "windows" => Ok(Value::Array(
            g.windows()
                .iter()
                .map(|r| {
                    json!({
                        "depth": r.depth, "id": r.id, "kind": r.kind, "enabled": r.enabled,
                        "rect": [r.rect.0, r.rect.1, r.rect.2, r.rect.3], "chain": r.chain, "text": g.caption(r),
                    })
                })
                .collect(),
        )),
        "uiTree" => Ok(json!(g.ui_tree())),
        "catalog" => Ok(Value::Array(
            g.catalog()
                .iter()
                .map(|c| {
                    json!({
                        "view": c.view, "index": c.index, "id": c.id, "itemType": c.item_type, "enabled": c.enabled,
                        "name": c.name, "point": c.point.map(|(x, y)| [x, y]),
                    })
                })
                .collect(),
        )),
        "dump" => Ok(json!(lines_of(&g.dump()?, &kinds_of(&a.value(0))))),
        "dumpCells" => Ok(json!(lines_of(&g.dump_cells()?, &kinds_of(&a.value(0))))),
        "snapshot" => {
            let v = debug_json(&format!("{:#?}", g.snapshot()?));
            match a.opt_str(0) {
                None => Ok(v),
                Some(p) => at_path(&v, &p).cloned().ok_or_else(|| format!("the snapshot has no {p:?}")),
            }
        }
        "lots" => {
            let area = match a.value(0).as_array() {
                Some(r) if r.len() == 4 => {
                    let n = |i: usize| r[i].as_i64().and_then(|v| i32::try_from(v).ok()).ok_or("bad area");
                    Area::new(n(0)?, n(1)?, n(2)?, n(3)?)
                }
                _ => {
                    let (w, h) = g.city_size()?;
                    Area::new(0, 0, w.cast_signed() - 1, h.cast_signed() - 1)
                }
            };
            Ok(debug_json(&format!("{:#?}", g.lots(area)?)))
        }
        "checkInvariants" => Ok(check(g.check_invariants())),
        "checkSaveReload" => Ok(check(g.check_save_reload())),
        "shot" => {
            let path =
                a.opt_str(0).map_or_else(|| proto::numbered(&st.dir.join("shots"), "shot", "png"), PathBuf::from);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
            }
            Ok(json!(g.shot(&path)?.display().to_string()))
        }
        "save" => {
            let path = g.save_numbered(&st.dir.join("saves"))?;
            st.last_save = Some(path.clone());
            Ok(json!(path.display().to_string()))
        }
        "reload" => unit(g.reload()),
        "saveDiff" => {
            let first = match a.opt_str(0) {
                Some(p) => PathBuf::from(p),
                None => st.last_save.clone().ok_or("saveDiff: no save yet (call save() first, or give two paths)")?,
            };
            let second = if let Some(p) = a.opt_str(1) {
                PathBuf::from(p)
            } else {
                let p = g.save_numbered(&st.dir.join("saves"))?;
                st.last_save = Some(p.clone());
                p
            };
            Ok(json!(save_diff(&first, &second)?))
        }
        "placeZone" => {
            let (x1, z1, x2, z2) = a.rect(1)?;
            unit(g.setup().place_zone(zone_of(&a.str(0, "zone")?)?, x1, z1, x2, z2))
        }
        "placeNetwork" => {
            let (x1, z1, x2, z2) = a.rect(1)?;
            unit(g.setup().place_network(net_of(&a.str(0, "net")?)?, x1, z1, x2, z2))
        }
        "placeLot" => {
            let facing = if a.0.get(3).is_some_and(|v| !v.is_null()) { a.u32(3, "facing")? } else { 0 };
            unit(g.setup().place_lot(a.u32(0, "lot id")?, a.i32(1, "x")?, a.i32(2, "z")?, facing))
        }
        "demolish" => {
            let (x1, z1, x2, z2) = a.rect(0)?;
            unit(g.setup().demolish(x1, z1, x2, z2))
        }
        "flatten" => {
            let (x1, z1, x2, z2) = a.rect(0)?;
            unit(g.setup().flatten(x1, z1, x2, z2, a.f32(4, "height")?))
        }
        "setFunds" => unit(g.setup().funds(a.int(0, "funds")?)),
        "command" => unit(g.setup().command(&a.str(0, "command")?)),
        "mods.list" => Ok(Value::Array(
            g.mods()?
                .iter()
                .map(|m| {
                    json!({ "id": m.id, "name": m.name, "version": m.version, "enabled": m.enabled,
                            "trusted": m.trusted, "status": m.status })
                })
                .collect(),
        )),
        "mods.enable" => {
            let on = if a.0.get(1).is_some_and(|v| !v.is_null()) { a.bool(1, "on")? } else { true };
            unit(g.enable_mod(&a.str(0, "mod id")?, on))
        }
        "mods.setting" => unit(g.set_mod_setting(&a.str(0, "mod id")?, &a.str(1, "key")?, setting_of(&a.value(2))?)),
        "expect" => {
            let what = a.str(0, "read")?;
            let cmp = a.str(1, "comparison")?;
            let expected = expected_text(&a.value(2));
            let path = a.opt_str(3);
            let actual = read(g, &what, path.as_deref())?;
            let pass = compare(&actual, &cmp, &expected)?;
            st.journal.push(json!({
                "op": "expect", "args": [what, cmp, a.value(2), path], "pass": pass, "actual": actual,
            }));
            Ok(json!({ "pass": pass, "actual": actual }))
        }
        "journal" => Ok(Value::Array(st.journal.clone())),
        "clearJournal" => {
            st.journal.clear();
            Ok(Value::Null)
        }
        other => Err(format!("no session operation {other:?}")),
    }
}

/// The command line of `av_qa-host`.
#[derive(Clone, Debug, Default)]
pub struct HostArgs {
    pub name: String,
    pub socket: String,
    pub record: PathBuf,
    pub dir: PathBuf,
    pub repo: PathBuf,
    pub target_dir: PathBuf,
    pub idle: Duration,
    pub wallclock: bool,
}

impl HostArgs {
    pub fn parse(args: &[String]) -> Result<HostArgs, String> {
        let mut out = HostArgs { idle: Duration::from_mins(30), ..HostArgs::default() };
        let mut it = args.iter();
        while let Some(flag) = it.next() {
            let mut value = || it.next().cloned().ok_or_else(|| format!("{flag} needs a value"));
            match flag.as_str() {
                "--name" => out.name = value()?,
                "--socket" => out.socket = value()?,
                "--record" => out.record = PathBuf::from(value()?),
                "--dir" => out.dir = PathBuf::from(value()?),
                "--repo" => out.repo = PathBuf::from(value()?),
                "--target-dir" => out.target_dir = PathBuf::from(value()?),
                "--idle-secs" => {
                    out.idle = Duration::from_secs(value()?.parse().map_err(|_| "--idle-secs takes seconds")?);
                }
                "--wallclock" => out.wallclock = true,
                other => return Err(format!("unknown argument {other}")),
            }
        }
        if out.name.is_empty() || out.socket.is_empty() || out.dir.as_os_str().is_empty() {
            return Err("usage: av-qa-host --name N --socket S --dir D [--record F] [--repo R] [--target-dir T] \
                        [--idle-secs N] [--wallclock]"
                .into());
        }
        Ok(out)
    }
}

/// One request handed to the game thread, with where its answer goes.
type Job = (Request, mpsc::Sender<Answer>);

/// Ends the host: its record and socket go, then the process, without the game thread's TLS destructors.
fn end(args: &HostArgs, code: i32, why: &str) -> ! {
    eprintln!("av-qa-host {}: {why}", args.name);
    if !args.record.as_os_str().is_empty() {
        let _ = std::fs::remove_file(&args.record);
    }
    if !cfg!(windows) {
        let _ = std::fs::remove_file(&args.socket);
    }
    let _ = std::io::stderr().flush();
    let _ = std::io::stdout().flush();
    // SAFETY: ends the process at once; the game's thread-local destructors must not run (they crash).
    unsafe { libc::_exit(code) }
}

/// Sets an environment variable of the host process; only called from `main` before any other thread starts.
fn set_env(key: &str, value: impl AsRef<std::ffi::OsStr>) {
    // SAFETY: the process is still single-threaded (see the callers), so nothing reads the environment meanwhile.
    unsafe { std::env::set_var(key, value) }
}

/// A template grower: the e2e harness grows a missing template by running the current binary again with
/// `SC4E2E_GROW_TEMPLATE` (`Game::load_template`), so the host does what a test binary's child does then: boot,
/// play the recipe, store the city, exit.
fn grow_template(t: Template) -> ! {
    let Some(game_data) = av_test::game_data() else {
        eprintln!("no GameData");
        // SAFETY: ends the process at once.
        unsafe { libc::_exit(3) }
    };
    set_env("AVENUE_GAMEDATA", &game_data);
    set_env("TZ", "UTC");
    let grower = std::thread::Builder::new().name("game".into()).stack_size(64 << 20).spawn(move || {
        let grown = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Game::boot_named("av-qa-grow")?.generate_template(t)
        }));
        let code = match grown {
            Ok(Ok(())) => 0,
            Ok(Err(e)) => {
                eprintln!("growing {t:?}: {e}");
                1
            }
            Err(_) => 101,
        };
        let _ = std::io::stderr().flush();
        // SAFETY: ends the process without the game thread's thread-local destructors.
        unsafe { libc::_exit(code) }
    });
    if let Ok(h) = grower {
        let _ = h.join();
    }
    // SAFETY: as above; the game thread normally exits the process first.
    unsafe { libc::_exit(2) }
}

/// `av_qa-host`'s main.
pub fn main() -> ! {
    if let Some(t) =
        std::env::var(av_e2e::child::GROW_TEMPLATE_ENV).ok().and_then(|name| Template::from_city_name(&name))
    {
        grow_template(t);
    }
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let args = match HostArgs::parse(&argv) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    let Some(game_data) = av_test::game_data() else {
        end(&args, 3, "no GameData (set AVENUE_GAMEDATA or install the game)");
    };
    // The boot reads these once.
    set_env("AVENUE_GAMEDATA", &game_data);
    set_env("TZ", "UTC");
    if !args.target_dir.as_os_str().is_empty() {
        // The e2e harness keeps its generated data (logs, and templates keyed to the binary that grew them) under
        // `<CARGO_TARGET_DIR>/av-e2e`. A folder of the host's own keeps the e2e test binaries and the host from
        // regrowing each other's templates.
        set_env("CARGO_TARGET_DIR", args.target_dir.join("av-qa"));
    }
    if !args.repo.as_os_str().is_empty() {
        // The fixture loader finds the repository from the e2e crate's folder.
        set_env("CARGO_MANIFEST_DIR", args.repo.join("crates").join("av-e2e"));
    }
    if args.wallclock {
        set_env("SC4TEST_WALLCLOCK", "1");
    }
    let _ = std::fs::create_dir_all(&args.dir);
    let listener = match proto::listen(&args.socket) {
        Ok(l) => l,
        Err(e) => end(&args, 4, &format!("cannot listen on {}: {e}", args.socket)),
    };
    let (jobs_tx, jobs_rx) = mpsc::channel::<Job>();
    std::thread::spawn(move || {
        use interprocess::local_socket::traits::ListenerExt as _;
        for conn in listener.incoming() {
            let Ok(conn) = conn else { continue };
            let jobs = jobs_tx.clone();
            std::thread::spawn(move || serve_connection(conn, &jobs));
        }
    });
    let game_args = args.clone();
    let game = std::thread::Builder::new()
        .name("game".into())
        .stack_size(64 << 20)
        .spawn(move || game_thread(&game_args, &jobs_rx))
        .unwrap_or_else(|e| end(&args, 5, &format!("no game thread: {e}")));
    let _ = game.join();
    end(&args, 6, "the game thread ended");
}

fn serve_connection(conn: interprocess::local_socket::Stream, jobs: &mpsc::Sender<Job>) {
    let mut reader = BufReader::new(conn);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        let answer = match serde_json::from_str::<Request>(line.trim()) {
            Err(e) => Answer::error(format!("a bad request ({e})")),
            Ok(request) => {
                let (tx, rx) = mpsc::channel();
                if jobs.send((request, tx)).is_err() {
                    return;
                }
                rx.recv().unwrap_or_else(|_| Answer::error("the session ended"))
            }
        };
        let mut text = serde_json::to_string(&answer).unwrap_or_else(|_| r#"{"ok":false,"error":"?"}"#.into());
        text.push('\n');
        let stream = reader.get_mut();
        if stream.write_all(text.as_bytes()).and_then(|()| stream.flush()).is_err() {
            return;
        }
    }
}

fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic".into())
}

fn game_thread(args: &HostArgs, jobs: &mpsc::Receiver<Job>) {
    let booted = std::panic::catch_unwind(|| Game::boot_named(&format!("qa-{}", args.name)));
    let game = match booted {
        Ok(Ok(g)) => g,
        Ok(Err(e)) => fail_all(args, jobs, &format!("the game did not boot: {e}")),
        Err(p) => fail_all(args, jobs, &format!("the game panicked while booting: {}", panic_text(&*p))),
    };
    let mut state = HostState { name: args.name.clone(), dir: args.dir.clone(), journal: Vec::new(), last_save: None };
    loop {
        let (request, reply) = match jobs.recv_timeout(args.idle) {
            Ok(job) => job,
            Err(mpsc::RecvTimeoutError::Timeout) => end(args, 0, "idle timeout"),
            Err(mpsc::RecvTimeoutError::Disconnected) => end(args, 0, "no more connections"),
        };
        if request.op == "close" {
            let _ = reply.send(Answer::value(Value::Bool(true)));
            // Lets the connection thread write the answer.
            std::thread::sleep(Duration::from_millis(200));
            end(args, 0, "closed");
        }
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            dispatch(&game, &mut state, &request.op, &request.args)
        }));
        match run {
            Ok(Ok(v)) => {
                let _ = reply.send(Answer::value(v));
            }
            Ok(Err(e)) => {
                let _ = reply.send(Answer::error(e));
            }
            Err(p) => {
                let tree = std::panic::catch_unwind(av_test::ui::tree_text).unwrap_or_default();
                let message = format!(
                    "the game panicked in {}: {} (the session ended; its log has the backtrace)",
                    request.op,
                    panic_text(&*p)
                );
                eprintln!("{message}\nwindow tree at the panic:\n{tree}");
                let _ = reply.send(Answer::error(message));
                std::thread::sleep(Duration::from_millis(200));
                end(args, 101, "panic");
            }
        }
    }
}

/// Answers every request with `why` for a while (so the engine reads it), then ends.
fn fail_all(args: &HostArgs, jobs: &mpsc::Receiver<Job>, why: &str) -> ! {
    eprintln!("{why}");
    while let Ok((_, reply)) = jobs.recv_timeout(Duration::from_secs(10)) {
        let _ = reply.send(Answer::error(why));
    }
    end(args, 7, why);
}

/// The host binary of a target dir and profile.
pub fn host_binary(target_dir: &Path, profile: &str) -> PathBuf {
    target_dir.join(profile).join(format!("av-qa-host{}", std::env::consts::EXE_SUFFIX))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: every session operation is a method of api.d.ts's Session and every journaled one is a session
    /// operation. Why: port-only tooling; the prelude builds the methods from this list, so the typed API and the
    /// host must not drift apart.
    #[test]
    fn the_typed_api_names_every_session_operation() {
        let api = crate::api::API_DTS;
        for op in SESSION_OPS {
            let method = op.rsplit('.').next().unwrap_or(op);
            assert!(api.contains(&format!(" {method}(")), "api.d.ts has no {method}(");
        }
        for op in JOURNALED_OPS {
            assert!(SESSION_OPS.contains(op), "{op} is journaled but not an operation");
        }
    }

    /// Behaviour: menus, networks, zones, buttons and templates are found by their names, case aside, and a wrong
    /// name lists the right ones. Why: port-only tooling; scripts name them as strings.
    #[test]
    fn names_map_to_the_game_enums() {
        assert_eq!(menu_of("zoner").unwrap(), Menu::ZoneR);
        assert_eq!(net_of("Road").unwrap(), Net::Road);
        assert_eq!(zone_of("ResLow").unwrap(), Zone::ResLow);
        assert!(matches!(button_of(Some("Right")).unwrap(), Btn::Right));
        assert!(matches!(template_of("flatEmpty").unwrap(), Template::FlatEmpty));
        assert!(menu_of("nope").unwrap_err().contains("Bulldoze"));
        assert!(zone_of("x").unwrap_err().contains("IndHigh"));
    }

    /// Behaviour: the host's command line reads back what the engine passes. Why: port-only tooling.
    #[test]
    fn host_arguments_parse() {
        let argv: Vec<String> =
            ["--name", "a", "--socket", "/tmp/s", "--dir", "/tmp/d", "--idle-secs", "5", "--wallclock"]
                .iter()
                .map(ToString::to_string)
                .collect();
        let a = HostArgs::parse(&argv).unwrap();
        assert_eq!((a.name.as_str(), a.idle, a.wallclock), ("a", Duration::from_secs(5), true));
        assert!(HostArgs::parse(&[]).is_err());
    }
}
