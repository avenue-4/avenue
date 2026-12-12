# Modding Avenue

Avenue is an independent reimplementation of SimCity 4 Deluxe. Mods are the only place for changes to gameplay or
visuals. Every mod is off by default, and with every mod off the game is the original: each hook site is
`if !ACTIVE { the original's code }`, one relaxed atomic load and a branch, and the closure that builds the event
never runs.

This file covers the engine side of mods. The full guide (the manifest, every hook, settings, save data, the UI and
publishing) is at [docs.avenue4.dev](https://docs.avenue4.dev). The design is in `docs/ARCHITECTURE.md`, "Mods". The
API is `crates/mod-api`, published on crates.io as `avenue-mod-api`; this engine serves API line **1.1** and every
older 1.x line.

## Kinds of mod

| | wasm | native | content |
|---|---|---|---|
| what it is | `<id>.citymod` with `mod.wasm` (built for `wasm32-unknown-unknown`) | `<id>.citymod` with the Rust source; the launcher builds it on the player's machine | `<id>.citymod` with plugin files |
| API | `mod-api` hooks, settings, attachments, UI | the same, through a C ABI | none: it adds or overrides resources like Plugins |
| runs in | the wasmtime sandbox, with only the capabilities it declares | the game process, after the player trusts it | the resource manager |

Most mods are wasm mods. No mod is compiled into the engine; the official ones (autosave, community-fixes,
visual-clarity, giant-city) each have a public repository under [github.com/avenue-4](https://github.com/avenue-4)
and install from [mods.avenue4.dev](https://mods.avenue4.dev).

## Where things live

| | macOS | Linux | Windows |
|---|---|---|---|
| mods folder (packages) | `~/Library/Application Support/sc4port/Mods` | `$XDG_DATA_HOME/sc4port/Mods` | `%APPDATA%\sc4port\Mods` |
| settings (`choices.toml`, `<id>.toml`) | `~/Library/Application Support/sc4port/ModSettings` | `$XDG_CONFIG_HOME/sc4port/ModSettings` | `%APPDATA%\sc4port\ModSettings` |

`AVENUE_MODS=<dir>` replaces the mods folder and `AVENUE_MODS_SETTINGS=<dir>` replaces the settings folder (tests,
portable installs). The launcher keeps its own mods and settings folders per profile and passes them to the engine
this way (`launcher/README.md`). `choices.toml` holds what the player turned on:

```toml
enabled = ["autosave"]
trusted = ["autosave@0.1.0"]
```

No file means no mod is on. A mod's settings are `<id>.toml`: one `key = value` per setting (a choice is written
as its option's text). A missing file or a bad value gives the declared default.

## A wasm mod, step by step

The template is `examples/mods/template`. The worked example is `examples/mods/monthly_report`: a settings page and
one hook that writes a line to the log each simulated month, with tests that drive it through a fake host. Both are
members of this workspace, so `cargo test -p mod_template -p monthly_report` builds and tests them.

### 1. Start from the template

With the creator CLI ([avenue-4/avenue-cli](https://github.com/avenue-4/avenue-cli)):

```sh
rustup target add wasm32-unknown-unknown
avenue mod new "My Mod" --template wasm
```

Or copy `examples/mods/template` out of this repository, rename the package in its `Cargo.toml` and depend on the
published API instead of the path: `avenue-mod-api = "0.0.1"`.

### 2. The manifest (`mod.toml`)

```toml
id = "my_mod"                # stable: [a-z0-9][a-z0-9_.-]*, at most 64 characters
name = "My Mod"
version = "0.1.0"            # semver
authors = ["you"]
description = "One line for the Mods screen."
api = "1.1"                  # the mod-api line the mod is built against
kind = "wasm"                # "wasm", "native" or "content"
capabilities = []            # default deny: every capability the code uses ("funds", "ui", "sim-read", ...)

[dependencies]               # optional: other mods, id = version requirement; dependencies load first
# better_roads = "^1"

# [dependencies.community_fixes]   # the table form also pins settings of the dependency while this mod is on
# version = "^0.1"
# settings = { some_fix = true }

[load]                       # optional: ordering without a dependency
# after = ["better_roads"]
# before = []
# priority = 0               # ties: lower first, then by id

# conflicts = ["other_mod"]  # optional: never both

[settings.report_every]      # one table per setting, in page order
kind = "int"                 # bool, int, float, string or choice
default = 1000
min = 100
max = 100000
```

Unknown fields are errors. A broken manifest shows up on the Mods screen with its reason and the game still
starts. `avenue mod check` validates a manifest the way the game does.

Turning a mod on turns on its dependencies that are installed in a version it accepts. Turning a dependency off
turns its dependents off: their choice stays on and their row says what they need.

The table form pins settings: while the mod is on, each listed setting of the dependency reads the pinned value,
whatever the player saved; the player's value stays in the settings file and comes back when the mod goes off. A
pinned key the dependency does not declare, or a value of another kind, out of range or not one of the options, is
a manifest error of the mod that pins. Two mods may pin one setting only to the same value. A pinned setting cannot
be edited on the settings page.

### 3. The mod, its hooks and its settings

A mod implements `Hooks` (`Send + Sync`, every method takes `&self`, so state lives in atomics or behind a lock).
`register` is called once at load and says which hooks the mod wants. Settings are declared in `mod.toml` only: the
Mods screen and the launcher generate the settings page from it, and the code reads the current value with
`host.setting("key")`.

```rust
use std::sync::atomic::{AtomicU64, Ordering};

use avenue_mod_api::{Hook, Hooks, Registrar, SettingValue, SimHost, TickEvent};

#[derive(Default)]
pub struct MyMod {
    passes: AtomicU64,
}

impl Hooks for MyMod {
    fn register(&self, r: &mut dyn Registrar) {
        r.subscribe(Hook::Tick);
    }

    fn tick(&self, host: &mut dyn SimHost, e: &mut TickEvent) {
        let n = self.passes.fetch_add(1, Ordering::Relaxed) + 1;
        let every = match host.setting("report_every") {
            Some(SettingValue::Int(every)) => u64::try_from(every).unwrap_or(1000).max(1),
            _ => 1000,
        };
        if n % every == 0 {
            host.log(&format!("{n} passes, day number {}", e.date.day_number));
        }
    }
}

avenue_mod_api::export!(MyMod);   // in src/lib.rs: the entry point the game calls
```

A mod reads its settings at each call, so an edit on the page applies at once; a mod that caches them subscribes
to `Hook::SettingsChanged`.

A hook only gets the event and a host, valid for the length of the call. A mod never mutates the game's objects:
it queues commands, and the site applies them in order when the hook returns. Each hook has a kind: a notice returns
nothing, a cancellable hook returns a `Flow`, a replacement returns an `Option` (the first mod in load order that
answers `Some` wins), a collection appends to a buffer. The list of hooks is the `Hook` enum in `mod-api`, and
docs.avenue4.dev describes each one.

A hook panic or an overrun does not stop the game: the host throttles the mod (its notices run every 2nd, then
every 4th step) and then switches it off for the session, with a message that names the mod. The original's
answer stands where a hook was cut.

### 4. Translating a mod (`locales/`)

`mod.toml` holds the English texts, or `locales/en.toml` does. Put the translations in `locales/<tag>.toml` next to
it (`en`, `pt-BR`, `es`, `de`, `ru`, `zh-CN`, any locale tag): the file name is the language. Every part is
optional; what a file leaves out stays English.

```toml
[mod]
name = "Salvamento automático"      # the mod's name
summary = "Salva a cidade a cada poucos meses."   # replaces `description` in the Mods screen and the launcher

[settings.interval_months]          # one table per translated setting; the key must be declared in mod.toml
label = "Meses entre salvamentos"
description = "Quantos meses passam entre dois salvamentos."

[settings.style]
choices = ["curto", "longo"]        # a choice setting only: one text per entry of `options`, in the same order
```

A `.citymod` carries the files as `locales/<tag>.toml` entries (`avenue mod pack` includes the folder). An unknown
field, a setting `mod.toml` does not declare, `choices` with another count than `options` (or on a setting that is
not a choice), a text over its length (128 characters for a name, label or option, 512 for a summary or
description) or a file name that is not a locale tag is an error: the mod is refused and the problem is shown on
the Mods screen, and `avenue mod check` reports it. The values a settings file keeps (an option's value, a key) are
never translated.

### 5. Build, test and try it

```sh
cargo test                                               # the mod's own tests, natively
cargo build --release --target wasm32-unknown-unknown    # the module, shipped as mod.wasm
avenue mod pack                                          # <id>.citymod
avenue mod watch                                         # rebuild and repack into the mods folder on every change
```

`examples/mods/monthly_report/src/tests.rs` shows how to drive a mod's hooks with the fake host of
`avenue_mod_api::testing`.

### 6. Enable it

Install the package in the mods folder (or let `avenue mod watch` put it there), then turn it on in the launcher,
or in the game: open the Play Options dialog (in the region or in a city) and click **Mods**, beside Credits. The
choice is saved to `choices.toml` at once and mods are loaded at boot, so restart the game. The row then says
"running" with its time per step, and **Settings** opens the generated page, where edits apply at once. A mod that
is cut or disabled shows its reason on its row.

`Host::log` lines go to the game's standard error as `[mod my_mod] ...` and are kept for the Mods screen.

### 7. Publish it

`avenue mod publish` checks the package, builds the module on your machine and uploads it together with its
source to the registry, where it is reviewed before it is listed. A code mod is published with a public `https://`
source repository and an OSI license (`license` and `repository` in `Cargo.toml`). See
[docs.avenue4.dev](https://docs.avenue4.dev) for the details.

## Community fixes

Deliberate fixes of bugs of the original game ship as the `community_fixes` mod
([avenue-4/community-fixes](https://github.com/avenue-4/community-fixes)), one setting per fix. Like every mod it
is off by default, so the engine alone is the original. Another mod can turn fixes on by pinning their settings
(`[dependencies.community_fixes] settings = { ... }`). Fixes that follow a community DLL plugin credit its original
project in that mod's README and in [`THIRD_PARTY_NOTICES.md`](../THIRD_PARTY_NOTICES.md).

Automated runs (the scenario suites, the e2e harness, the crawler) get empty mod folders of their own, so they run
the unmodded game unless the run turns a mod on.

## A content mod

1. Make a package `my_content.citymod`: a zip with `mod.toml` (`kind = "content"`) and the plugin files (`.dat`,
   `.sc4lot`, `.sc4desc`, `.sc4model`), or run `avenue mod new "My Content" --template content`.
2. Put it in the mods folder, enable it and restart.

When enabled, its files are registered right after the original's Plugins folders, in load order, so a later mod
overrides an earlier one the way plugins do. What is in the original's `Plugins` folders loads as it always did
and is not managed here. `examples/mods/save_stamp_demo` is a content mod that declares it breaks original saves
(`[compatibility] breaks_original_saves = true`), to try the save-compatibility stamp.

## Rules

- A mod changes the game only through its hook answers and its queued commands. It cannot reach the simulation's
  objects.
- Never panic on purpose. A panic or an overrun gets the mod throttled and then switched off.
- Keep hooks cheap: `tick` runs every simulator pass. A wasm call has a fuel budget and a 25 ms hang guard; a mod
  that takes more than its share of a simulator step (5% unless it declares another) is throttled, and three cut
  calls in a short window switch it off.
- An `ObjRef` is valid for one call.
