use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use serde_json::{Value, json};

use super::*;

/// Runs `source` with the real prelude over a fake engine that answers every operation with `answer(op, args)`.
fn run_with(
    source: &str,
    limits: &Limits,
    answer: impl FnMut(&str, Value) -> Result<Value, String> + 'static,
) -> Outcome {
    run(source, &crate::api::prelude("default"), Box::new(answer), limits)
}

fn run_plain(source: &str) -> Outcome {
    run_with(source, &Limits::default(), |op, _| Err(format!("no engine here ({op})")))
}

/// Behaviour: TypeScript types, interfaces and casts are stripped and the code runs as JavaScript; the last
/// expression statement is the answer. Why: port-only tooling; scripts are written against api.d.ts.
#[test]
fn types_are_stripped_and_the_last_expression_answers() {
    let source = "interface P { x: number; label?: string }\n\
                  type Pair = [number, number];\n\
                  const p: P = { x: 2 } as P;\n\
                  function twice(v: number): number { return v * 2; }\n\
                  const pair: Pair = [1, 2];\n\
                  ({ y: twice(p.x), n: pair.length })";
    let stripped = strip_types(source).unwrap();
    assert!(!stripped.js.contains("interface") && !stripped.js.contains(": number"), "{}", stripped.js);
    let out = run_plain(source);
    assert!(out.ok, "{out:?}");
    assert_eq!(serde_json::from_str::<Value>(&out.answer).unwrap(), json!({ "y": 4, "n": 2 }));
    let out = run_plain("const a = 1;\nreturn { a };");
    assert_eq!(serde_json::from_str::<Value>(&out.answer).unwrap(), json!({ "a": 1 }));
    let out = run_plain("const s: string = 'plain text';\ns");
    assert_eq!(out.answer, "plain text");
}

/// Behaviour: console.log lines are captured in order before the answer, objects as JSON. Why: port-only
/// tooling; the console is how a script shows its steps.
#[test]
fn console_lines_come_before_the_answer() {
    let out = run_plain("console.log('a', 1, { b: [2] });\nconsole.warn('w');\n'done'");
    assert!(out.ok);
    assert_eq!(out.logs, vec!["a 1 {\"b\":[2]}".to_string(), "w".to_string()]);
    assert_eq!(out.render(1000), "a 1 {\"b\":[2]}\nw\n\ndone");
}

/// Behaviour: a script has no require, modules, network, timers, process or `QuickJS` std/os, and the engine's
/// raw natives are hidden behind the API objects. Why: port-only tooling; a script may only reach the game
/// through the typed API.
#[test]
fn the_sandbox_refuses_the_outside_world() {
    for (source, expect) in [
        ("require('fs')", "require is not defined"),
        ("fetch('http://localhost')", "fetch is not defined"),
        ("setTimeout(() => 1, 1)", "setTimeout is not defined"),
        ("process.exit(1)", "process is not defined"),
        ("import fs from 'fs';\nfs", "there are no modules"),
        ("export const a = 1;", "there are no modules"),
    ] {
        let out = run_plain(source);
        assert!(!out.ok, "{source} ran: {out:?}");
        assert!(out.answer.contains(expect), "{source}: {}", out.answer);
    }
    let out = run_plain("await import('fs')");
    assert!(!out.ok, "dynamic import ran: {out:?}");
    let out =
        run_plain("[typeof std, typeof os, typeof __call, typeof __log, typeof __settle, typeof game, typeof qa]");
    assert_eq!(
        serde_json::from_str::<Value>(&out.answer).unwrap(),
        json!(["undefined", "undefined", "undefined", "undefined", "undefined", "object", "object"])
    );
}

/// Behaviour: an endless loop stops at the time limit, an await that never settles is reported (there are no
/// timers), and output past the limit is cut with a notice. Why: port-only tooling; one bad script must not
/// hang the server or flood the agent's context.
#[test]
fn limits_stop_runaway_scripts() {
    let short = Limits { timeout: Duration::from_millis(300), ..Limits::default() };
    let out = run_with("let n = 0;\nwhile (true) { n++; }", &short, |_, _| Ok(Value::Null));
    assert!(!out.ok);
    assert!(out.answer.contains("time limit"), "{}", out.answer);
    let out = run_plain("await new Promise(() => {});");
    assert!(out.answer.contains("never finished"), "{}", out.answer);
    let small = Limits { max_output: 200, ..Limits::default() };
    let out = run_with("for (let i = 0; i < 100; i++) console.log('line ' + i);\n'x'.repeat(500)", &small, |_, _| {
        Ok(Value::Null)
    });
    assert!(out.logs.last().unwrap().contains("console output cut"), "{:?}", out.logs);
    let text = out.render(small.max_output);
    assert!(text.contains("[output cut:"), "{text}");
    let tight = Limits { memory_bytes: 16 << 20, ..Limits::default() };
    let out = run_with("const a: string[] = [];\nwhile (true) a.push('x'.repeat(4096) + a.length);", &tight, |_, _| {
        Ok(Value::Null)
    });
    assert!(!out.ok, "{out:?}");
}

/// Behaviour: an error names the script line it happened on (after the types were stripped) and the function,
/// and a syntax error names its line and column. Why: port-only tooling; the agent must find its mistake.
#[test]
fn errors_name_the_script_line() {
    let source = "type T = { a: number };\n\
                  const t: T = { a: 1 };\n\
                  function boom(x: T): never {\n\
                  \x20 throw new Error('bad ' + x.a);\n\
                  }\n\
                  boom(t);";
    let out = run_plain(source);
    assert!(!out.ok);
    assert!(out.answer.starts_with("Error: bad 1"), "{}", out.answer);
    assert!(out.answer.contains("at script line 4 (in boom): throw new Error"), "{}", out.answer);
    assert!(out.answer.contains("called from script line 6"), "{}", out.answer);
    assert!(!out.answer.contains("<eval>"), "{}", out.answer);
    let out = run_plain("const a = 1;\nconst b = ;");
    assert!(out.answer.contains("line 2"), "{}", out.answer);
}

/// Behaviour: a session method is one engine call ("session", [name, op, args]) with JSON in and out, and an
/// engine error is thrown at the script line that made the call. Why: port-only tooling; the session host
/// runs the operation (crate `host`).
#[test]
fn api_methods_reach_the_engine() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let seen = calls.clone();
    let source = "game.runMonths(2);\n\
                  const f = game.funds();\n\
                  game.setFunds(5);\n\
                  const other = qa.session('b', { profile: 'debug' });\n\
                  other.pause();\n\
                  ({ f, id: ids.speed.FAST })";
    let out = run_with(source, &Limits::default(), move |op, args| {
        seen.borrow_mut().push(json!([op, args]));
        Ok(if args.get(1) == Some(&json!("funds")) { json!(12345) } else { Value::Null })
    });
    assert!(out.ok, "{out:?}");
    let answer: Value = serde_json::from_str(&out.answer).unwrap();
    assert_eq!(answer["f"], json!(12345));
    assert_eq!(answer["id"], json!(av_e2e::ids::speed::FAST));
    assert_eq!(
        *calls.borrow(),
        vec![
            json!(["session", ["default", "runMonths", [2]]]),
            json!(["session", ["default", "funds", []]]),
            json!(["session", ["default", "setFunds", [5]]]),
            json!(["qa.open", ["b", { "profile": "debug" }]]),
            json!(["session", ["b", "pause", []]]),
        ]
    );
    let out = run_with("const a = 1;\ngame.tapText('Nope');", &Limits::default(), |_, _| Err("no window Nope".into()));
    assert!(!out.ok);
    assert!(out.answer.contains("no window Nope") && out.answer.contains("script line 2"), "{}", out.answer);
}
