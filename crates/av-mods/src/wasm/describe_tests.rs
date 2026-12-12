//! The settings sandbox against hostile modules: each one is refused cleanly, with the reason named, and never
//! reaches a host function.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use avenue_mod_api::{LocalizedText, SettingDef, SettingOption, SettingSchema};

use super::Engine;
use super::describe::{
    DESCRIBE_FUEL, SettingsExtractError, describe_module, describe_wasm_settings, extract_wasm_settings, sandbox_engine,
};
use super::engine::EpochTicker;
use crate::runtime::limits::{DESCRIBE_DEADLINE_US, EPOCH_TICK_US, Timing};
use crate::settings::declared::{MAX_SCHEMA_JSON_BYTES, SettingsSchemaError};

/// The localized settings a well-behaved guest declares: a toggle, a slider and a choice, in English and Portuguese.
fn localized_settings() -> Vec<SettingDef> {
    let text = |en: &str, pt: &str| LocalizedText::new(en).with("pt-BR", pt);
    vec![
        SettingDef::toggle("fade", text("Fade vehicles", "Esmaecer veículos"), true),
        SettingDef::float("speed", text("Speed", "Velocidade"), 1.0, 0.25, 4.0).group(text("Traffic", "Trânsito")),
        SettingDef::choice(
            "style",
            text("Style", "Estilo"),
            "long",
            vec![
                SettingOption::new("short", text("Short", "Curto")),
                SettingOption::new("long", text("Long", "Longo")),
            ],
        )
        .description(text("How trips are drawn", "Como as viagens são desenhadas"))
        .requires_restart(),
    ]
}

/// Bytes as a WAT string literal.
fn wat_bytes(bytes: &[u8]) -> String {
    bytes.iter().fold(String::with_capacity(bytes.len() * 3), |mut out, byte| {
        let _ = write!(out, "\\{byte:02x}");
        out
    })
}

/// `(pointer << 32) | length` as a WAT constant expression.
fn packed(pointer: u64, length: u64) -> String {
    format!("(i64.const {})", (pointer << 32) | length)
}

/// A module with one page of memory, `data` at 1024, `extra` items, and `avenue_describe_settings` running `body`.
fn module(extra: &str, data: &[u8], body: &str) -> Vec<u8> {
    let text = format!(
        "(module {extra} (memory (export \"memory\") 1) (data (i32.const 1024) \"{}\") \
         (func (export \"avenue_describe_settings\") (result i64) {body}))",
        wat_bytes(data)
    );
    wat::parse_str(text).expect("valid text")
}

/// A module answering `json` the way `export!` does.
fn answering(json: &[u8]) -> Vec<u8> {
    module("", json, &packed(1024, json.len() as u64))
}

#[test]
fn a_valid_localized_schema_is_read() {
    let settings = localized_settings();
    let json = SettingSchema::new(settings.clone()).to_json();
    let extract = describe_wasm_settings(&answering(json.as_bytes())).expect("read");
    assert_eq!(extract.settings, settings);
    assert!(extract.executed);
    assert!(extract.fuel_used < DESCRIBE_FUEL);
    assert_eq!(extract.settings[1].label.get("pt-BR"), "Velocidade");
    assert_eq!(extract.settings[1].label.get("de"), "Speed");
}

#[test]
fn a_module_without_the_export_is_never_instantiated() {
    // Instantiating it would run the start function's endless loop (and run out of fuel).
    let bytes = wat::parse_str(
        "(module (memory (export \"memory\") 1) (func $spin (loop (br 0))) (start $spin) \
         (func (export \"mod_api\") (result i32) (i32.const 0)))",
    )
    .expect("valid text");
    let extract = describe_wasm_settings(&bytes).expect("nothing to read");
    assert!(extract.settings.is_empty());
    assert!(!extract.executed);
    assert_eq!(extract.fuel_used, 0);
}

#[test]
fn an_answer_of_zero_declares_nothing() {
    let extract = describe_wasm_settings(&module("", b"", "(i64.const 0)")).expect("read");
    assert!(extract.settings.is_empty() && extract.executed);
}

#[test]
fn an_endless_loop_runs_out_of_fuel_at_once() {
    let engine = sandbox_engine().expect("the engine");
    let bytes = module("", b"", "(loop (br 0)) (i64.const 0)");
    let compiled = wasmtime::Module::from_binary(engine, &bytes).expect("compiles");
    let started = Instant::now();
    let error = describe_module(engine, &compiled).expect_err("cut");
    let took = started.elapsed();
    assert_eq!(error, SettingsExtractError::OutOfFuel);
    assert!(took < Duration::from_millis(50), "the loop ran {took:?}");
}

#[test]
fn an_endless_start_function_runs_out_of_fuel() {
    let bytes = module("(func $spin (loop (br 0))) (start $spin)", b"", "(i64.const 0)");
    assert_eq!(extract_wasm_settings(&bytes), Err(SettingsExtractError::OutOfFuel));
}

#[test]
fn a_memory_bomb_is_refused() {
    let grow = module("", b"", "(drop (memory.grow (i32.const 65535))) (i64.const 0)");
    assert_eq!(extract_wasm_settings(&grow), Err(SettingsExtractError::OverLimit));
    // Just past 4 MiB, one page at a time, also traps.
    let step = module("", b"", "(drop (memory.grow (i32.const 64))) (i64.const 0)");
    assert_eq!(extract_wasm_settings(&step), Err(SettingsExtractError::OverLimit));
    // A module that starts with more than 4 MiB is not instantiated.
    let big = wat::parse_str(
        "(module (memory (export \"memory\") 65) (func (export \"avenue_describe_settings\") (result i64) \
         (i64.const 0)))",
    )
    .expect("valid text");
    assert_eq!(extract_wasm_settings(&big), Err(SettingsExtractError::OverLimit));
}

#[test]
fn a_table_bomb_is_refused() {
    let bytes =
        module("(table $t 1 funcref)", b"", "(drop (table.grow $t (ref.null func) (i32.const 100000))) (i64.const 0)");
    assert_eq!(extract_wasm_settings(&bytes), Err(SettingsExtractError::OverLimit));
}

#[test]
fn an_answer_outside_the_memory_is_refused_without_panic() {
    let page = 65_536;
    for (pointer, length) in [(0xFFFF_FFF0, 100), (page - 10, 100), (page, 1), (u64::from(u32::MAX), 1)] {
        let error = extract_wasm_settings(&module("", b"", &packed(pointer, length))).expect_err("refused");
        assert!(matches!(error, SettingsExtractError::OutOfBounds { .. }), "{pointer:#x}+{length}: {error:?}");
    }
    let over = module("", b"", &packed(0, MAX_SCHEMA_JSON_BYTES as u64 + 1));
    assert!(matches!(extract_wasm_settings(&over), Err(SettingsExtractError::TooLarge { .. })));
    // Bytes that are not JSON are a schema error.
    let garbage = module("", b"\x00\xff\xfe", &packed(1024, 3));
    assert!(matches!(extract_wasm_settings(&garbage), Err(SettingsExtractError::Schema(SettingsSchemaError::Json(_)))));
}

#[test]
fn a_call_to_any_host_import_traps() {
    for (import, call) in [
        ("(import \"host\" \"log\" (func $f (param i32 i32)))", "(call $f (i32.const 0) (i32.const 4))"),
        ("(import \"host\" \"command\" (func $f (param i32 i32)))", "(call $f (i32.const 0) (i32.const 4))"),
        (
            "(import \"wasi_snapshot_preview1\" \"fd_write\" (func $f (param i32 i32 i32 i32) (result i32)))",
            "(drop (call $f (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 0)))",
        ),
        ("(import \"env\" \"system\" (func $f (param i32) (result i32)))", "(drop (call $f (i32.const 0)))"),
    ] {
        let bytes = module(import, b"", &format!("{call} (i64.const 0)"));
        let error = extract_wasm_settings(&bytes).expect_err("trapped");
        assert!(matches!(error, SettingsExtractError::HostCall { .. }), "{import}: {error:?}");
    }
    // From the start function too, before the export is called.
    let start = module(
        "(import \"host\" \"rand\" (func $rand (result i32))) (func $s (drop (call $rand))) (start $s)",
        b"",
        "(i64.const 0)",
    );
    assert_eq!(
        extract_wasm_settings(&start),
        Err(SettingsExtractError::HostCall { module: "host".to_owned(), name: "rand".to_owned() })
    );
    // An import that is never called does no harm.
    let unused = module("(import \"host\" \"log\" (func $f (param i32 i32)))", b"", "(i64.const 0)");
    assert_eq!(extract_wasm_settings(&unused), Ok(Vec::new()));
}

#[test]
fn imports_other_than_functions_are_refused() {
    let memory = wat::parse_str(
        "(module (import \"env\" \"memory\" (memory 1)) (export \"memory\" (memory 0)) \
         (func (export \"avenue_describe_settings\") (result i64) (i64.const 0)))",
    )
    .expect("valid text");
    assert!(matches!(
        extract_wasm_settings(&memory),
        Err(SettingsExtractError::ForbiddenImport { kind: "memory", .. })
    ));
    let global = module("(import \"env\" \"g\" (global i32))", b"", "(i64.const 0)");
    assert!(matches!(
        extract_wasm_settings(&global),
        Err(SettingsExtractError::ForbiddenImport { kind: "global", .. })
    ));
}

#[test]
fn an_export_of_the_wrong_type_is_refused() {
    let wrong = wat::parse_str(
        "(module (memory (export \"memory\") 1) (func (export \"avenue_describe_settings\") (param i32) (result i64) \
         (i64.const 0)))",
    )
    .expect("valid text");
    assert_eq!(extract_wasm_settings(&wrong), Err(SettingsExtractError::BadExport));
    let no_memory =
        wat::parse_str("(module (func (export \"avenue_describe_settings\") (result i64) (i64.const 0)))").unwrap();
    assert_eq!(extract_wasm_settings(&no_memory), Err(SettingsExtractError::BadExport));
}

#[test]
fn deep_recursion_traps_cleanly() {
    let bytes = module("(func $down (call $down))", b"", "(call $down) (i64.const 0)");
    let error = extract_wasm_settings(&bytes).expect_err("trapped");
    assert!(matches!(error, SettingsExtractError::Trap(_) | SettingsExtractError::OutOfFuel), "{error:?}");
}

#[test]
fn a_hostile_schema_is_refused_after_the_sandbox() {
    let hundred: Vec<_> = (0..100).map(|i| SettingDef::toggle(format!("k{i}"), "K", true)).collect();
    let json = SettingSchema::new(hundred).to_json();
    assert!(matches!(
        extract_wasm_settings(&answering(json.as_bytes())),
        Err(SettingsExtractError::Schema(SettingsSchemaError::TooManySettings { count: 100, .. }))
    ));
    let bidi = SettingSchema::new(vec![SettingDef::toggle("k", "safe\u{202e}exe.txt", true)]).to_json();
    assert!(matches!(
        extract_wasm_settings(&answering(bidi.as_bytes())),
        Err(SettingsExtractError::Schema(SettingsSchemaError::Unusable { .. }))
    ));
    // 60 KiB of padding in a label fits the memory and the byte cap, not the label cap.
    let long = SettingSchema::new(vec![SettingDef::toggle("k", "x".repeat(60 * 1024), true)]).to_json();
    assert!(matches!(
        extract_wasm_settings(&answering(long.as_bytes())),
        Err(SettingsExtractError::Schema(SettingsSchemaError::Unusable { .. }))
    ));
}

#[test]
fn a_module_that_does_not_compile_is_an_error() {
    assert!(matches!(extract_wasm_settings(b"\0asm\x01\0\0\0garbage"), Err(SettingsExtractError::Compile(_))));
    assert!(matches!(extract_wasm_settings(b"MZ\x90\0"), Err(SettingsExtractError::Compile(_))));
}

/// A play engine that counts no fuel, its epoch advanced by the game's ticker.
struct FuelFree {
    engine: wasmtime::Engine,
    _ticker: EpochTicker,
}

impl FuelFree {
    fn new() -> FuelFree {
        let mut config = Engine::config(Timing::Play);
        config.consume_fuel(false);
        let engine = wasmtime::Engine::new(&config).expect("the engine is made");
        let ticker = EpochTicker::start(engine.clone()).expect("the ticker starts");
        FuelFree { engine, _ticker: ticker }
    }

    fn describe(&self, bytes: &[u8]) -> Result<super::SettingsExtract, SettingsExtractError> {
        let compiled = wasmtime::Module::from_binary(&self.engine, bytes).expect("compiles");
        describe_module(&self.engine, &compiled)
    }
}

/// Behaviour: on a play engine that counts no fuel, a schema is still read (with no fuel reported), and a module
/// looping in `avenue_describe_settings` is cut by the epoch at its quarter-second deadline. Why: play moves its hang
/// guard from fuel to the epoch, and reading a schema must neither fail there nor hang the load.
#[test]
fn describe_settings_works_on_a_fuel_free_play_engine() {
    let fuel_free = FuelFree::new();
    let settings = localized_settings();
    let json = SettingSchema::new(settings.clone()).to_json();
    let extract = fuel_free.describe(&answering(json.as_bytes())).expect("read");
    assert_eq!(extract.settings, settings);
    assert!(extract.executed);
    assert_eq!(extract.fuel_used, 0);
    let started = Instant::now();
    let error = fuel_free.describe(&module("", b"", "(loop (br 0)) (i64.const 0)")).expect_err("cut");
    let took = started.elapsed();
    assert_eq!(error, SettingsExtractError::OutOfTime);
    let deadline = Duration::from_micros(DESCRIBE_DEADLINE_US);
    // Never before the deadline (the wall clock decides, not the tick count); after it, two ticks and room for a
    // busy machine that holds the ticker thread back.
    let slack = Duration::from_micros(2 * EPOCH_TICK_US) + Duration::from_millis(100);
    assert!(took >= deadline && took <= deadline + slack, "the loop ran {took:?}");
}

/// Behaviour: on the game's engines, which count fuel, a looping schema still runs out of fuel at once. Why: fuel
/// stays the bound wherever the engine counts it; the epoch deadline is only for engines that do not.
#[test]
fn a_metered_game_engine_still_cuts_by_fuel() {
    for timing in [Timing::Play, Timing::Deterministic] {
        let engine = Engine::new(timing).expect("the engine is made");
        if !engine.metered() {
            continue;
        }
        let raw = wasmtime::Engine::new(&Engine::config(timing)).expect("the engine is made");
        let compiled =
            wasmtime::Module::from_binary(&raw, &module("", b"", "(loop (br 0)) (i64.const 0)")).expect("compiles");
        let started = Instant::now();
        assert_eq!(describe_module(&raw, &compiled), Err(SettingsExtractError::OutOfFuel), "{timing:?}");
        assert!(started.elapsed() < Duration::from_millis(50), "{timing:?}");
    }
}
