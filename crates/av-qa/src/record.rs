//! `qa.record`: a session's journal as an e2e test. Each journaled step becomes the `Game` call the host made for
//! it (crate `host`), each `expect` an assertion through `av_e2e::qa::expect_read` (the same read and comparison the
//! session used), so the test fails or passes as the session did. The file goes to crates/av-e2e/tests/qa_<name>.rs
//! and is listed in tests/it.rs.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

use crate::host::{Args, button_of, expected_text, menu_of, net_of, setting_of, template_of, zone_of};

/// A test name: lowercase letters, digits and `_`, starting with a letter.
pub fn check_test_name(name: &str) -> Result<(), String> {
    let ok = name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && name.len() <= 60
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if ok { Ok(()) } else { Err(format!("bad test name {name:?}: snake_case, starting with a letter")) }
}

/// `text` as the test's doc comment lines (`    /// ...`), wrapped to stay within the 120 columns of the repository.
fn doc_lines(text: &str) -> String {
    const WIDTH: usize = 116;
    let mut out = String::new();
    let mut line = String::from("    ///");
    for word in text.split_whitespace() {
        if line.len() > "    ///".len() && line.len() + 1 + word.len() > WIDTH {
            out.push_str(&line);
            out.push('\n');
            line = String::from("    ///");
        }
        line.push(' ');
        line.push_str(word);
    }
    out.push_str(&line);
    out.push('\n');
    out
}

fn lit(s: &str) -> String {
    format!("{s:?}")
}

/// The Rust call of one journaled step.
fn step_code(op: &str, a: &Args<'_>, step: &Value, uses: &mut BTreeSet<&'static str>) -> Result<String, String> {
    let rect = |i: usize| -> Result<String, String> {
        let (x1, z1, x2, z2) = a.rect(i)?;
        Ok(format!("{x1}, {z1}, {x2}, {z2}"))
    };
    let btn = |i: usize, uses: &mut BTreeSet<&'static str>| -> Result<String, String> {
        uses.insert("Btn");
        Ok(format!("Btn::{:?}", button_of(a.opt_str(i).as_deref())?))
    };
    Ok(match op {
        "newCity" => match a.opt_str(0) {
            Some(n) => format!("g.enter_new_city_named({})?;", lit(&n)),
            None => "g.enter_new_city()?;".into(),
        },
        "loadFixture" => {
            uses.insert("FixturePlace");
            let o = a.obj(1);
            let field = |k: &str| match o.get(k).and_then(Value::as_str) {
                Some(v) => format!("Some({}.into())", lit(v)),
                None => "None".into(),
            };
            let place = if o.is_empty() {
                "FixturePlace::default()".to_string()
            } else {
                format!(
                    "FixturePlace {{ region: {}, file: {}, city: {} }}",
                    field("region"),
                    field("file"),
                    field("city")
                )
            };
            format!("g.load_fixture({}, &{place})?;", lit(&a.str(0, "fixture")?))
        }
        "loadCityFromData" => format!(
            "g.load_city_from_data({}, {}, {})?;",
            lit(&a.str(0, "region")?),
            lit(&a.str(1, "file")?),
            lit(&a.str(2, "city")?)
        ),
        "template" => {
            uses.insert("Template");
            format!("g.load_template(Template::{:?})?;", template_of(&a.str(0, "template")?)?)
        }
        "tap" => match a.0.first() {
            Some(Value::String(p)) => format!("g.tap_path({})?;", lit(p)),
            _ => format!("g.tap({})?;", a.u32(0, "window id")?),
        },
        "tapText" => format!("g.tap_text({})?;", lit(&a.str(0, "text")?)),
        "click" => format!("g.click_button({}, {}, {})?;", a.i32(0, "x")?, a.i32(1, "y")?, btn(2, uses)?),
        "hover" => format!("g.hover({}, {})?;", a.i32(0, "x")?, a.i32(1, "y")?),
        "drag" => {
            let (x1, y1) = a.pair(0, "from")?;
            let (x2, y2) = a.pair(1, "to")?;
            let o = a.obj(2);
            uses.insert("Btn");
            let b = button_of(o.get("button").and_then(Value::as_str))?;
            let steps = o.get("steps").and_then(Value::as_u64).map_or(8, |s| s.clamp(1, 1000));
            format!("g.drag(({x1}, {y1}), ({x2}, {y2}), Btn::{b:?}, {steps})?;")
        }
        "key" => format!("g.key({})?;", lit(&a.str(0, "key")?)),
        "typeText" => format!("g.type_text({})?;", lit(&a.str(0, "text")?)),
        "mapClick" => format!("g.map_click({}, {}, {})?;", a.i32(0, "x")?, a.i32(1, "z")?, btn(2, uses)?),
        "dragCells" => {
            let cells = a.value(0);
            let list = cells.as_array().ok_or("cells must be a list")?;
            let mut parts = Vec::new();
            for c in list {
                let (x, z) = Args(std::slice::from_ref(c)).pair(0, "a cell")?;
                parts.push(format!("({x}, {z})"));
            }
            format!("g.drag_cells(&[{}])?;", parts.join(", "))
        }
        "showCells" => format!("g.show_cells({})?;", rect(0)?),
        "openMenu" => {
            uses.insert("Menu");
            format!("g.open_menu(Menu::{:?})?;", menu_of(&a.str(0, "menu")?)?)
        }
        "pick" => {
            uses.insert("Menu");
            format!("g.pick(Menu::{:?}, {})?;", menu_of(&a.str(0, "menu")?)?, a.u32(1, "item")?)
        }
        "pickNet" => {
            uses.insert("Net");
            format!("g.pick_net(Net::{:?})?;", net_of(&a.str(0, "net")?)?)
        }
        "pickTool" => {
            uses.insert("Menu");
            format!("g.pick_tool_button(Menu::{:?}, {})?;", menu_of(&a.str(0, "menu")?)?, lit(&a.str(1, "tool")?))
        }
        "cancel" => "g.cancel()?;".into(),
        "pause" => "g.pause();".into(),
        "resume" => "g.resume();".into(),
        "setSpeed" => format!("g.set_speed({})?;", a.u32(0, "speed")?),
        "runDays" => format!("g.run_days({})?;", a.int(0, "days")?),
        "runMonths" => format!("g.run_months({})?;", a.int(0, "months")?),
        "frames" => format!("g.frames({});", a.u32(0, "count")?),
        "save" => {
            uses.insert("saves");
            "g.save_numbered(&saves)?;".into()
        }
        "reload" => "g.reload()?;".into(),
        "placeZone" => {
            uses.insert("Zone");
            format!("g.setup().place_zone(Zone::{:?}, {})?;", zone_of(&a.str(0, "zone")?)?, rect(1)?)
        }
        "placeNetwork" => {
            uses.insert("Net");
            format!("g.setup().place_network(Net::{:?}, {})?;", net_of(&a.str(0, "net")?)?, rect(1)?)
        }
        "placeLot" => {
            let facing = if a.0.get(3).is_some_and(|v| !v.is_null()) { a.u32(3, "facing")? } else { 0 };
            format!("g.setup().place_lot({}, {}, {}, {facing})?;", a.u32(0, "lot id")?, a.i32(1, "x")?, a.i32(2, "z")?)
        }
        "demolish" => format!("g.setup().demolish({})?;", rect(0)?),
        "flatten" => format!("g.setup().flatten({}, {:?})?;", rect(0)?, a.f32(4, "height")?),
        "setFunds" => format!("g.setup().funds({})?;", a.int(0, "funds")?),
        "command" => format!("g.setup().command({})?;", lit(&a.str(0, "command")?)),
        "mods.enable" => {
            let on = if a.0.get(1).is_some_and(|v| !v.is_null()) { a.bool(1, "on")? } else { true };
            format!("g.enable_mod({}, {on})?;", lit(&a.str(0, "mod id")?))
        }
        "mods.setting" => {
            uses.insert("SettingValue");
            let value = match setting_of(&a.value(2))? {
                avenue_mod_api::SettingValue::Bool(b) => format!("SettingValue::Bool({b})"),
                avenue_mod_api::SettingValue::Int(i) => format!("SettingValue::Int({i})"),
                avenue_mod_api::SettingValue::Float(f) => format!("SettingValue::Float({f:?})"),
                avenue_mod_api::SettingValue::Text(t) => format!("SettingValue::Text({}.into())", lit(&t)),
            };
            format!("g.set_mod_setting({}, {}, {value})?;", lit(&a.str(0, "mod id")?), lit(&a.str(1, "key")?))
        }
        "expect" => {
            uses.insert("qa");
            let path = match a.opt_str(3) {
                Some(p) => format!("Some({})", lit(&p)),
                None => "None".into(),
            };
            let pass = step.get("pass").and_then(Value::as_bool);
            let actual = step.get("actual").and_then(Value::as_str).unwrap_or("?");
            let note = match pass {
                Some(true) => format!("// The session read {actual}."),
                Some(false) => format!("// FAILED in the session: it read {actual}."),
                None => String::new(),
            };
            let call = format!(
                "qa::expect_read(g, {}, {path}, {}, {})?;",
                lit(&a.str(0, "read")?),
                lit(&a.str(1, "comparison")?),
                lit(&expected_text(&a.value(2)))
            );
            if note.is_empty() { call } else { format!("{note}\n{call}") }
        }
        other => return Err(format!("{other} cannot be replayed (only journaled operations and expect)")),
    })
}

/// The test file of `steps`.
pub fn render(name: &str, steps: &[Value], behaviour: &str, why: &str) -> Result<String, String> {
    check_test_name(name)?;
    let mut uses = BTreeSet::new();
    let mut body = Vec::new();
    for (i, step) in steps.iter().enumerate() {
        let op = step.get("op").and_then(Value::as_str).ok_or_else(|| format!("step {}: no op", i + 1))?;
        let args = step.get("args").and_then(Value::as_array).cloned().unwrap_or_default();
        let code = step_code(op, &Args(&args), step, &mut uses).map_err(|e| format!("step {} ({op}): {e}", i + 1))?;
        body.push(code);
    }
    if body.is_empty() {
        return Err("no steps to record (the session's journal is empty)".into());
    }
    let mut out = String::new();
    let _ = writeln!(
        out,
        "//! Recorded by `qa.record` (crates/av-qa, docs/QA.md) from a QA session of {} steps.",
        steps.len()
    );
    let _ = writeln!(out, "//! Edit it like any e2e test; keep the Behaviour and Why lines true.");
    let _ = writeln!(out);
    if uses.contains("SettingValue") {
        let _ = writeln!(out, "use avenue_mod_api::SettingValue;");
    }
    let mut qa_items: Vec<&str> = Vec::new();
    if uses.contains("qa") || uses.contains("saves") {
        qa_items.push("self");
    }
    if uses.contains("FixturePlace") {
        qa_items.push("FixturePlace");
    }
    match qa_items.as_slice() {
        [] => {}
        ["self"] => {
            let _ = writeln!(out, "use av_e2e::qa;");
        }
        items => {
            let _ = writeln!(out, "use av_e2e::qa::{{{}}};", items.join(", "));
        }
    }
    if uses.contains("Zone") {
        let _ = writeln!(out, "use av_e2e::state::Zone;");
    }
    let mut top: Vec<&str> = ["Btn", "Menu", "Net", "Template"].into_iter().filter(|u| uses.contains(u)).collect();
    top.push("e2e_test");
    if top.len() == 1 {
        let _ = writeln!(out, "use av_e2e::e2e_test;");
    } else {
        let _ = writeln!(out, "use av_e2e::{{{}}};", top.join(", "));
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "e2e_test!(");
    out.push_str(&doc_lines(&format!("Behaviour: {behaviour}")));
    out.push_str(&doc_lines(&format!("Why: {why}")));
    let _ = writeln!(out, "    fn {name}(g) {{");
    if uses.contains("saves") {
        let _ = writeln!(out, "        let saves = qa::fresh_dir(&g.out().join(\"qa-saves\"))?;");
    }
    for code in body {
        for line in code.lines() {
            let _ = writeln!(out, "        {line}");
        }
    }
    let _ = writeln!(out, "        Ok(())");
    let _ = writeln!(out, "    }}");
    let _ = writeln!(out, ");");
    Ok(out)
}

/// Lists `module` in the e2e harness (tests/it.rs), in name order among the other test files; no change when it
/// is there already.
pub fn register(it_rs: &str, module: &str) -> String {
    let entry = format!("#[path = \"{module}.rs\"]\nmod {module};\n");
    if it_rs.contains(&format!("mod {module};")) {
        return it_rs.to_string();
    }
    let mut insert_at = None;
    let mut last_end = None;
    let mut offset = 0;
    let lines: Vec<&str> = it_rs.split_inclusive('\n').collect();
    for (i, line) in lines.iter().enumerate() {
        if line.starts_with("#[path = ")
            && let Some(next) = lines.get(i + 1)
            && let Some(m) = next.strip_prefix("mod ").and_then(|r| r.trim_end().strip_suffix(';'))
        {
            if insert_at.is_none() && m > module {
                insert_at = Some(offset);
            }
            last_end = Some(offset + line.len() + next.len());
        }
        offset += line.len();
    }
    let at = insert_at.or(last_end).unwrap_or(it_rs.len());
    let mut out = String::with_capacity(it_rs.len() + entry.len());
    out.push_str(&it_rs[..at]);
    if at == it_rs.len() && !it_rs.ends_with('\n') && !it_rs.is_empty() {
        out.push('\n');
    }
    out.push_str(&entry);
    out.push_str(&it_rs[at..]);
    out
}

/// What `qa.record` takes besides the steps.
#[derive(Clone, Debug, Default)]
pub struct RecordOptions {
    pub run: bool,
    pub overwrite: bool,
    pub behaviour: Option<String>,
    pub why: Option<String>,
    pub target_dir: Option<PathBuf>,
}

/// Writes and registers the test, and runs it when asked.
pub fn record(repo: &Path, name: &str, steps: &[Value], opts: &RecordOptions) -> Result<Value, String> {
    let module = format!("qa_{name}");
    let tests = repo.join("crates").join("av-e2e").join("tests");
    let file = tests.join(format!("{module}.rs"));
    if file.exists() && !opts.overwrite {
        return Err(format!("{} exists: pick another name or pass {{overwrite: true}}", file.display()));
    }
    let behaviour = opts.behaviour.as_deref().unwrap_or("TODO: what the original game does here.");
    let why = opts.why.as_deref().unwrap_or("TODO: where the original does it (its function), or the bug id.");
    let text = render(name, steps, behaviour, why)?;
    std::fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))?;
    let it = tests.join("it.rs");
    let before = std::fs::read_to_string(&it).map_err(|e| format!("{}: {e}", it.display()))?;
    let after = register(&before, &module);
    if after != before {
        std::fs::write(&it, after).map_err(|e| format!("{}: {e}", it.display()))?;
    }
    let test = format!("{module}::{name}");
    let target = opts.target_dir.as_ref().map(|t| format!("CARGO_TARGET_DIR={} ", t.display())).unwrap_or_default();
    let command = format!("{target}tools/sc4 test -p av-e2e --release --test it {module}::");
    let mut answer = json!({ "file": file.display().to_string(), "test": test, "command": command });
    if opts.run {
        let mut cmd = Command::new(repo.join("tools").join("sc4"));
        cmd.current_dir(repo).args(["test", "-p", "av-e2e", "--release", "--test", "it", &format!("{module}::")]);
        if let Some(t) = &opts.target_dir {
            cmd.env("CARGO_TARGET_DIR", t);
        }
        let out = cmd.output().map_err(|e| format!("tools/sc4 test: {e}"))?;
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        let lines: Vec<&str> = text.lines().collect();
        let tail = lines[lines.len().saturating_sub(40)..].join("\n");
        answer["ran"] = json!({ "ok": out.status.success(), "output": tail });
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Behaviour: a journal becomes the e2e test that makes the same `Game` calls, with only the imports it uses,
    /// each expect asserting through `qa::expect_read`, and a failed expect marked. Why: port-only tooling; the
    /// recorded test must replay the session exactly and compile without warnings.
    #[test]
    fn a_journal_becomes_the_same_game_calls() {
        let steps = json!([
            { "op": "template", "args": ["basic"] },
            { "op": "placeZone", "args": ["ResLow", 1, 2, 3, 4] },
            { "op": "click", "args": [10, 20, "right"] },
            { "op": "runMonths", "args": [2] },
            { "op": "save", "args": [] },
            { "op": "setFunds", "args": [5000] },
            { "op": "expect", "args": ["population", ">", 100, null], "pass": false, "actual": "7" },
        ]);
        let text = render("pop_grows", steps.as_array().unwrap(), "B", "W").unwrap();
        assert!(text.contains("use av_e2e::qa;\n"));
        assert!(text.contains("use av_e2e::state::Zone;\n"));
        assert!(text.contains("use av_e2e::{Btn, Template, e2e_test};\n"));
        assert!(text.contains("    /// Behaviour: B\n    /// Why: W\n    fn pop_grows(g) {\n"));
        assert!(text.contains("g.load_template(Template::Basic)?;"));
        assert!(text.contains("g.setup().place_zone(Zone::ResLow, 1, 2, 3, 4)?;"));
        assert!(text.contains("g.click_button(10, 20, Btn::Right)?;"));
        assert!(text.contains("let saves = qa::fresh_dir(&g.out().join(\"qa-saves\"))?;"));
        assert!(text.contains("g.setup().funds(5000)?;"));
        assert!(text.contains(
            "// FAILED in the session: it read 7.\n        qa::expect_read(g, \"population\", None, \">\", \"100\")?;"
        ));
        let long = "word ".repeat(60);
        let wrapped = render("pop_grows", steps.as_array().unwrap(), &long, "W").unwrap();
        assert!(wrapped.lines().all(|l| l.len() <= 120), "{wrapped}");
        assert!(wrapped.contains("    /// Behaviour: word word") && wrapped.contains("\n    /// word word"));
        assert!(render("x", &[json!({ "op": "windows", "args": [] })], "B", "W").is_err());
        assert!(render("Bad-Name", steps.as_array().unwrap(), "B", "W").is_err());
    }

    /// Behaviour: a new test file is listed in name order among the harness's `#[path] mod` pairs, once. Why:
    /// port-only tooling; tests/it.rs must list every test file (`every_test_file_is_listed`).
    #[test]
    fn the_test_is_listed_in_order_once() {
        let it = "//! h\n\n#[path = \"a.rs\"]\nmod a;\n#[path = \"zz.rs\"]\nmod zz;\n\nfn f() {}\n";
        let out = register(it, "qa_x");
        assert_eq!(
            out,
            "//! h\n\n#[path = \"a.rs\"]\nmod a;\n#[path = \"qa_x.rs\"]\nmod qa_x;\n#[path = \"zz.rs\"]\nmod zz;\n\nfn f() {}\n"
        );
        assert_eq!(register(&out, "qa_x"), out);
        let last = register("#[path = \"a.rs\"]\nmod a;\n// end\n", "b");
        assert_eq!(last, "#[path = \"a.rs\"]\nmod a;\n#[path = \"b.rs\"]\nmod b;\n// end\n");
    }
}
