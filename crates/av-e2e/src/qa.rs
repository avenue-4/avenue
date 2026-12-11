//! Exists only in Avenue: the steps of a QA session (crates/av-qa, docs/QA.md) that have no single `Game` call
//! elsewhere in this crate. The session host runs them, and the tests `qa.record` writes call them, so a recorded
//! test replays exactly what the session did: a fixture opened by name, a right click, the speed buttons' commands,
//! numbered save copies, a reload, the mods, and the comparison behind every `expect`.

use std::path::{Path, PathBuf};

use av_test::ui::{self, Btn};
use avenue_mod_api::SettingValue;

use crate::Game;

/// The region, the file name and the city of the fixtures whose name starts with `E2E-Big-City`: their regional
/// record puts them on the Timbuktu tile that `GameData/Regions/Timbuktu` holds as an unfounded city of that file
/// name (tests/big_city.rs).
const BIG_CITY: (&str, &str, &str) = ("Timbuktu", "City - New City (24).sc4", "E2E Big City");

/// Where a fixture opened by [`Game::load_fixture`] goes and which city it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FixturePlace {
    pub region: Option<String>,
    pub file: Option<String>,
    pub city: Option<String>,
}

/// One mod as a session lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub enabled: bool,
    pub trusted: bool,
    pub status: String,
}

impl Game {
    /// Opens `scenarios/fixtures/<fixture>.sc4` (or `fixture` itself when it names a `.sc4` path relative to the
    /// repository root) with [`Game::load_city_fixture`]. The big-city fixtures know their region, file name and
    /// city; any other fixture needs all three in `place`.
    pub fn load_fixture(&self, fixture: &str, place: &FixturePlace) -> Result<(), String> {
        let src = if Path::new(fixture).extension().is_some_and(|e| e.eq_ignore_ascii_case("sc4")) {
            fixture.to_string()
        } else {
            format!("scenarios/fixtures/{fixture}.sc4")
        };
        let stem = Path::new(fixture).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let known = stem.starts_with("E2E-Big-City").then_some(BIG_CITY);
        let pick = |given: &Option<String>, default: Option<&str>, what: &str| {
            given.clone().or_else(|| default.map(str::to_string)).ok_or_else(|| {
                format!("fixture {fixture}: give its {what} (only the E2E-Big-City fixtures have defaults)")
            })
        };
        let region = pick(&place.region, known.map(|k| k.0), "region")?;
        let file = pick(&place.file, known.map(|k| k.1), "file name in the region")?;
        let city = pick(&place.city, known.map(|k| k.2), "city name")?;
        self.load_city_fixture(&region, &src, &file, &city)
    }

    /// A click at a screen point with either button, then a few frames to settle (`click_at` is the left button).
    pub fn click_button(&self, x: i32, y: i32, b: Btn) -> Result<(), String> {
        self.note(format!("click {x},{y} ({b:?})"));
        ui::schedule(ui::click_ops(x, y, b))?;
        self.settle(6)?;
        Ok(())
    }

    /// The speed buttons' commands: 0 `SimSpeedSlow`, 1 `SimSpeedMedium`, 2 `SimSpeedFast` (each also resumes a
    /// paused simulation).
    pub fn set_speed(&self, speed: u32) -> Result<(), String> {
        let command = match speed {
            0 => "SimSpeedSlow",
            1 => "SimSpeedMedium",
            2 => "SimSpeedFast",
            other => return self.err(format!("speed {other}: the game has 0 (slow), 1 (medium) and 2 (fast)")),
        };
        self.note(command);
        let status = self.k.exec(command).status;
        if status != 0 {
            return self.err(format!("{command}: status {status}"));
        }
        self.frames(2);
        Ok(())
    }

    /// Saves the city to its own file (the city's save path) and copies it to `<dir>/save-<n>.sc4` with the next
    /// free `n`, so later saves keep earlier ones to compare. Returns the copy.
    pub fn save_numbered(&self, dir: &Path) -> Result<PathBuf, String> {
        self.pause();
        self.save_new_city()?;
        let path = self.k.save_city_now()?;
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let n = (1..).find(|n| !dir.join(format!("save-{n}.sc4")).exists()).unwrap_or(1);
        let copy = dir.join(format!("save-{n}.sc4"));
        std::fs::copy(&path, &copy).map_err(|e| format!("{} -> {}: {e}", path.display(), copy.display()))?;
        self.note(format!("save -> {}", copy.display()));
        Ok(copy)
    }

    /// Saves the city, leaves it for the region screen and opens it again ([`Game::reload_city`]), paused.
    pub fn reload(&self) -> Result<(), String> {
        let name = self.k.city_name().ok_or("no city to reload")?;
        self.pause();
        self.save_new_city()?;
        self.k.save_city_now()?;
        self.k.quit_city()?;
        self.reload_city(&name)
    }

    /// The mods the game found, as the Mods screen lists them.
    pub fn mods(&self) -> Result<Vec<ModInfo>, String> {
        let rows = av_mods::site::with_mods(|m| m.rows()).ok_or("the game has no mod session")?;
        Ok(rows
            .into_iter()
            .map(|r| ModInfo {
                id: r.id.to_string(),
                name: r.name,
                version: r.version,
                enabled: r.enabled,
                trusted: r.trusted,
                status: format!("{:?}", r.status),
            })
            .collect())
    }

    /// Enables (trusting it first) or disables a mod and applies the change live, as the Mods screen's checkbox
    /// does.
    pub fn enable_mod(&self, id: &str, on: bool) -> Result<(), String> {
        self.note(format!("mod {id} {}", if on { "on" } else { "off" }));
        let done = av_mods::site::with_session(|mods, world, out| -> Result<(), av_mods::ModError> {
            if on {
                mods.set_trusted(id, true)?;
            }
            mods.set_enabled(id, on)?;
            if on && !mods.is_running(id) {
                mods.enable_live_in(world, id, out)?;
            } else if !on && mods.is_running(id) {
                mods.disable_live_in(world, id, out)?;
            }
            Ok(())
        })
        .ok_or("the game has no mod session")?;
        done.map_err(|e| format!("mod {id}: {e}"))?;
        self.frames(1);
        Ok(())
    }

    /// One setting of a running mod, as its settings page edits it (saved, then handed to the mod).
    pub fn set_mod_setting(&self, id: &str, key: &str, value: SettingValue) -> Result<(), String> {
        self.note(format!("mod {id} setting {key} = {value:?}"));
        let done = av_mods::site::with_session(|mods, world, out| mods.edit_setting(world, id, key, value, out))
            .ok_or("the game has no mod session")?;
        done.map_err(|e| format!("mod {id} setting {key}: {e}"))?;
        self.frames(1);
        Ok(())
    }
}

/// How an `expect` compares: numerically when both sides read as numbers, else as text (`==`, `!=` only).
/// `actual` is the `Debug` text of the value read; a quoted string, `Some(x)` and `None` (`null`) are unwrapped.
pub fn compare(actual: &str, op: &str, expected: &str) -> Result<bool, String> {
    let a = plain(actual);
    let e = plain(expected);
    if let (Ok(x), Ok(y)) = (a.parse::<f64>(), e.parse::<f64>()) {
        return match op {
            "==" => Ok(x == y),
            "!=" => Ok(x != y),
            "<" => Ok(x < y),
            "<=" => Ok(x <= y),
            ">" => Ok(x > y),
            ">=" => Ok(x >= y),
            other => Err(format!("unknown comparison {other:?} (==, !=, <, <=, >, >=)")),
        };
    }
    match op {
        "==" => Ok(a == e),
        "!=" => Ok(a != e),
        other => Err(format!("{other} compares numbers; {actual:?} or {expected:?} is not one")),
    }
}

/// A value's text without the wrappers `Some(..)` and quotes; `None` reads as `null`.
fn plain(text: &str) -> String {
    let mut t = text.trim();
    while let Some(inner) = t.strip_prefix("Some(").and_then(|r| r.strip_suffix(')')) {
        t = inner.trim();
    }
    if t == "None" {
        return "null".to_string();
    }
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        return t[1..t.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\");
    }
    t.to_string()
}

/// An `expect` of a recorded test: `label` names what was read, `actual` is its `Debug` text.
pub fn expect(label: &str, actual: &str, op: &str, expected: &str) -> Result<(), String> {
    if compare(actual, op, expected)? {
        Ok(())
    } else {
        Err(format!("expected {label} {op} {expected}, the game has {actual}"))
    }
}

/// Reads one value of the game as the text an `expect` compares (the value's `Debug` text, or JSON for a
/// snapshot path): `funds`, `population`, `date` (Y-M-D), `year`, `month`, `day`, `dayNumber`, `currentTool`,
/// `modal`, `inCity`, `paused`, `established`, `cityName`, `speed`, `zone` (`path` "x,z"), `visible` (`path` a
/// window target), `invariants` ("ok" or the first broken one), `dump` (`path` a dump record key, e.g. "budget 0") and `snapshot` (`path` dotted, e.g.
/// "budget.funds"; numbers index lists).
pub fn read(g: &Game, what: &str, path: Option<&str>) -> Result<String, String> {
    let need = |what: &str| path.ok_or_else(|| format!("read {what} needs a path"));
    Ok(match what {
        "funds" => format!("{:?}", g.funds()?),
        "population" => format!("{:?}", g.population()?),
        "date" => {
            let d = g.date()?;
            format!("{}-{:02}-{:02}", d.year, d.month, d.day)
        }
        "year" => g.date()?.year.to_string(),
        "month" => g.date()?.month.to_string(),
        "day" => g.date()?.day.to_string(),
        "dayNumber" => g.date()?.day_number.to_string(),
        "currentTool" => format!("{:?}", g.current_tool()),
        "modal" => format!("{:?}", g.modal()),
        "inCity" => g.in_city().to_string(),
        "paused" => g.paused().to_string(),
        "established" => g.established()?.to_string(),
        "cityName" => format!("{:?}", g.k.city_name()),
        "speed" => format!("{:?}", g.speed().map(|s| s.raw())),
        "zone" => {
            let (x, z) = cell_of(need("zone")?)?;
            format!("{:?}", g.zone(x, z)?)
        }
        "visible" => g.visible(need("visible")?).to_string(),
        "invariants" => g.check_invariants().err().unwrap_or_else(|| "ok".to_string()),
        "dump" => {
            let key = need("dump")?;
            format!("{:?}", g.dump()?.get(key))
        }
        "snapshot" => {
            let v = debug_json(&format!("{:#?}", g.snapshot()?));
            match path {
                None => v.to_string(),
                Some(p) => at_path(&v, p).ok_or_else(|| format!("the snapshot has no {p:?}"))?.to_string(),
            }
        }
        other => {
            return Err(format!(
                "nothing to read called {other:?}: funds, population, date, year, month, day, dayNumber, currentTool, \
                 modal, inCity, paused, established, cityName, speed, zone, visible, invariants, dump, snapshot"
            ));
        }
    })
}

/// "x,z" as a cell.
fn cell_of(text: &str) -> Result<(i32, i32), String> {
    let mut parts = text.split(',').map(|p| p.trim().parse::<i32>());
    match (parts.next(), parts.next(), parts.next()) {
        (Some(Ok(x)), Some(Ok(z)), None) => Ok((x, z)),
        _ => Err(format!("{text:?} is not a cell \"x,z\"")),
    }
}

/// The step a recorded test asserts with: reads `what` (see [`read`]) and compares it.
pub fn expect_read(g: &Game, what: &str, path: Option<&str>, op: &str, expected: &str) -> Result<(), String> {
    let actual = read(g, what, path)?;
    let label = path.map_or_else(|| what.to_string(), |p| format!("{what} {p}"));
    expect(&label, &actual, op, expected)
}

/// An empty folder at `path` (what was there is removed first).
pub fn fresh_dir(path: &Path) -> Result<PathBuf, String> {
    if path.exists() {
        std::fs::remove_dir_all(path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    std::fs::create_dir_all(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path.to_path_buf())
}

/// The record-by-record differences between two saves (`av_test::save_records`, the canonical comparison the
/// reload tests use); empty when they hold the same city.
pub fn save_diff(a: &Path, b: &Path) -> Result<Vec<String>, String> {
    use av_test::save_records::{Sides, differences, read_save};
    let (sa, sb) = (read_save(a)?, read_save(b)?);
    let mut out: Vec<String> = sa.bad_crc.iter().map(|o| format!("bad CRC in save a: {o}")).collect();
    out.extend(sb.bad_crc.iter().map(|o| format!("bad CRC in save b: {o}")));
    out.extend(differences(&sa, &sb, Sides { a: "a", b: "b", only_a: "save a", only_b: "save b" }));
    Ok(out)
}

/// The value at a dotted path of a JSON value (numbers index lists).
pub fn at_path<'v>(v: &'v serde_json::Value, path: &str) -> Option<&'v serde_json::Value> {
    path.split('.').filter(|s| !s.is_empty()).try_fold(v, |v, seg| match v {
        serde_json::Value::Array(items) => seg.parse::<usize>().ok().and_then(|i| items.get(i)),
        serde_json::Value::Object(map) => map.get(seg),
        _ => None,
    })
}

/// The pretty `Debug` text (`{:#?}`) of a value as JSON: structs and maps become objects (a struct's name is
/// dropped), lists and tuples arrays, `Some(x)` is `x`, `None` null, numbers and booleans themselves, and every
/// other leaf (an enum variant, a quoted string) its text.
pub fn debug_json(text: &str) -> serde_json::Value {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let mut i = 0;
    let Some(first) = lines.first() else { return serde_json::Value::Null };
    i += 1;
    debug_value(first.trim_end_matches(','), &lines, &mut i)
}

fn debug_value(head: &str, lines: &[&str], i: &mut usize) -> serde_json::Value {
    use serde_json::{Map, Value};
    let close = |l: &str, c: char| l.starts_with(c) && l.trim_end_matches(',').len() == 1;
    if head.ends_with('{') {
        let mut map = Map::new();
        while *i < lines.len() && !close(lines[*i], '}') {
            let line = lines[*i];
            *i += 1;
            let (key, rest) = split_key(line);
            map.insert(key, debug_value(rest.trim_end_matches(','), lines, i));
        }
        *i += 1;
        return Value::Object(map);
    }
    if head.ends_with('[') {
        let mut items = Vec::new();
        while *i < lines.len() && !close(lines[*i], ']') {
            let line = lines[*i];
            *i += 1;
            items.push(debug_value(line.trim_end_matches(','), lines, i));
        }
        *i += 1;
        return Value::Array(items);
    }
    if let Some(name) = head.strip_suffix('(') {
        let mut items = Vec::new();
        while *i < lines.len() && !close(lines[*i], ')') {
            let line = lines[*i];
            *i += 1;
            items.push(debug_value(line.trim_end_matches(','), lines, i));
        }
        *i += 1;
        let name = name.trim();
        return match (name, items.len()) {
            ("Some", 1) | ("", 1) => items.remove(0),
            ("", _) => Value::Array(items),
            (_, 1) if !items[0].is_object() && !items[0].is_array() => {
                Value::String(format!("{name}({})", leaf_text(&items[0])))
            }
            (_, 1) => {
                let mut map = Map::new();
                map.insert(name.to_string(), items.remove(0));
                Value::Object(map)
            }
            _ => {
                let mut map = Map::new();
                map.insert(name.to_string(), Value::Array(items));
                Value::Object(map)
            }
        };
    }
    debug_leaf(head)
}

fn leaf_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// `key: rest` of a struct field or map entry; a quoted key may hold ": ".
fn split_key(line: &str) -> (String, &str) {
    if let Some(body) = line.strip_prefix('"') {
        let mut escaped = false;
        for (n, c) in body.char_indices() {
            match c {
                '\\' if !escaped => escaped = true,
                '"' if !escaped => {
                    let key = body[..n].replace("\\\"", "\"").replace("\\\\", "\\");
                    let rest = body[n + 1..].trim_start_matches(':').trim_start();
                    return (key, rest);
                }
                _ => escaped = false,
            }
        }
    }
    match line.split_once(": ") {
        Some((k, rest)) => (k.to_string(), rest),
        None => (line.trim_end_matches(['{', '[', '(', ',']).trim().to_string(), line),
    }
}

fn debug_leaf(text: &str) -> serde_json::Value {
    use serde_json::Value;
    match text {
        "None" => return Value::Null,
        "true" => return Value::Bool(true),
        "false" => return Value::Bool(false),
        "[]" => return Value::Array(Vec::new()),
        "{}" => return Value::Object(serde_json::Map::new()),
        _ => {}
    }
    if let Ok(n) = text.parse::<i64>() {
        return Value::from(n);
    }
    if let Ok(n) = text.parse::<u64>() {
        return Value::from(n);
    }
    if let Ok(f) = text.parse::<f64>()
        && f.is_finite()
        && text.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '-')
    {
        return Value::from(f);
    }
    if text.len() >= 2 && text.starts_with('"') && text.ends_with('"') {
        return Value::String(text[1..text.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\"));
    }
    Value::String(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::{at_path, compare, debug_json};

    /// Behaviour: numbers compare as numbers whatever their Rust type's text, other values as text without the
    /// `Some`, quote and `None` wrappers. Why: port-only tooling; a recorded test must decide exactly as the session
    /// that recorded it did.
    #[test]
    fn expects_compare_numbers_and_plain_text() {
        assert!(compare("1200", ">", "1000").unwrap());
        assert!(compare("12.5", "<=", "12.5").unwrap());
        assert!(compare("Some(7)", "==", "7").unwrap());
        assert!(compare("Some(\"cSC4ViewInputControlZone\")", "==", "cSC4ViewInputControlZone").unwrap());
        assert!(compare("None", "==", "null").unwrap());
        assert!(compare("true", "!=", "false").unwrap());
        assert!(compare("ResLow", "<", "x").is_err());
        assert!(compare("1", "~", "1").is_err());
    }
    /// Behaviour: the pretty `Debug` text of nested structs, lists, maps, options and tuples reads as JSON, and a
    /// dotted path finds a value in it. Why: port-only tooling; `snapshot` reads and `expect`s go through it.
    #[test]
    fn pretty_debug_reads_as_json() {
        #[derive(Debug)]
        #[allow(dead_code)]
        struct Inner {
            funds: i64,
            rate: f32,
            name: String,
            tool: Option<u32>,
            none: Option<u32>,
            kind: Kind,
        }
        #[derive(Debug)]
        #[allow(dead_code)]
        enum Kind {
            Plain,
            Other(i32),
        }
        #[derive(Debug)]
        #[allow(dead_code)]
        struct Outer {
            budget: Inner,
            list: Vec<(i32, i32)>,
            map: std::collections::BTreeMap<String, Kind>,
            empty: Vec<u8>,
        }
        let value = Outer {
            budget: Inner {
                funds: -5,
                rate: 7.5,
                name: "a: \"b\"".into(),
                tool: Some(3),
                none: None,
                kind: Kind::Plain,
            },
            list: vec![(1, 2), (3, 4)],
            map: [("k: 1".to_string(), Kind::Other(9))].into_iter().collect(),
            empty: Vec::new(),
        };
        let json = debug_json(&format!("{value:#?}"));
        assert_eq!(at_path(&json, "budget.funds"), Some(&serde_json::json!(-5)));
        assert_eq!(at_path(&json, "budget.rate"), Some(&serde_json::json!(7.5)));
        assert_eq!(at_path(&json, "budget.name"), Some(&serde_json::json!("a: \"b\"")));
        assert_eq!(at_path(&json, "budget.tool"), Some(&serde_json::json!(3)));
        assert_eq!(at_path(&json, "budget.none"), Some(&serde_json::Value::Null));
        assert_eq!(at_path(&json, "budget.kind"), Some(&serde_json::json!("Plain")));
        assert_eq!(at_path(&json, "list.1"), Some(&serde_json::json!([3, 4])));
        assert_eq!(at_path(&json, "map.k: 1"), Some(&serde_json::json!("Other(9)")));
        assert_eq!(at_path(&json, "empty"), Some(&serde_json::json!([])));
        assert_eq!(at_path(&json, "budget.missing"), None);
    }
}
