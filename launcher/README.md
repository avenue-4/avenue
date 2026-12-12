# Avenue Launcher

A desktop launcher for the engine (`avenue`): pick the SimCity 4 Deluxe data, the profile, the mods and their
settings, and the display flags, browse and install audited mods from the Avenue registry, then launch and watch
the output. Tauri v2: a Rust backend in `src-tauri/`, and a Preact + TypeScript + Vite + Tailwind CSS frontend in
`src/`, managed with `pnpm`. The shared design system (`@avenue/ui`) is installed from the public website repository
([alessandro-amos/avenue-web](https://github.com/alessandro-amos/avenue-web), `packages/ui`).

## Setup

Node.js and pnpm, and for the desktop app the Rust toolchain and the
[Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) of your system:

```sh
cd launcher
pnpm install
```

## Preview the UI in a browser

```sh
pnpm dev            # http://localhost:1420
```

Outside Tauri, `src/api.ts` answers every launcher command from `src/mock.ts` with preview data. Toggles, the
settings dialog, profiles, search and a simulated launch with streamed logs all work, and their state is kept in
`localStorage` (Settings → "Reset preview data").

The Discover page talks to a real registry when one runs. The registry sends no CORS headers, so the browser
reaches it through the Vite proxy `/__registry` → `AVENUE_REGISTRY_URL` (default `http://127.0.0.1:8000`, a local
registry; the registry server is not part of this repository).

Installs from the live registry download the real package and check its SHA-256 in the browser
(`crypto.subtle`), then record it in the mock. When the registry is not running, Discover falls back to a preview
catalog whose digests are computed from the bytes it serves. One entry ("Tampered Mirror") serves bytes that do
not match, to show the refusal.

## Build the frontend

```sh
pnpm build          # tsc -b && vite build → dist/
```

## Run the desktop app

```sh
pnpm build                      # the window loads ../dist
cd src-tauri && cargo run
```

For hot reload, `pnpm tauri dev` starts `pnpm dev` and opens the window on `http://localhost:1420`
(`beforeDevCommand`). `pnpm tauri build` bundles `.app` / `.dmg` / `.msi` / AppImage, running `pnpm build`
first (`beforeBuildCommand`).

`src-tauri` is its own Cargo workspace (`[workspace]` in its `Cargo.toml`), so the root workspace never builds it.
The launcher starts the engine installed by Settings > Updates, an `avenue` next to the launcher, or the
path set in Settings. A debug build of the launcher also finds the repository's own `target/release/avenue`.

## Tests

```sh
cargo test --manifest-path launcher/src-tauri/Cargo.toml -p avenue-launcher
# plus the round trip against a running registry:
cargo test --manifest-path launcher/src-tauri/Cargo.toml -p avenue-launcher -- --include-ignored
```

## The mod registry

`src-tauri/src/registry.rs` is the client of the registry's HTTP API:

| Command | Registry call | What it does |
|---|---|---|
| `fetch_registry_mods(query?)` | `GET {url}/api/v1/mods?q=` | The audited mods (kind, runtime, downloads, latest version, SHA-256), plus the installed version and whether an update is available |
| `inspect_registry_mod(slug, id, version, expectedSha256)` | `GET {url}/api/v1/mods/{slug}/versions/{version}/download` | Downloads and checks the `.citymod` and returns its manifest for the permissions dialog; installs nothing |
| `download_registry_mod(slug, id, version, expectedSha256)` | the same, unless the inspected package is still held | Installs only if the SHA-256 equals `expectedSha256` and the `X-Avenue-SHA256` header, and `mod.toml` names the listed `id` and `version` |

The URL is `AVENUE_REGISTRY_URL` at build time; a debug build also reads it at run time and defaults to
`http://127.0.0.1:8000`. A release build talks `https://` only and, built without the variable, uses the public
registry `https://mods.avenue4.dev`. A checked package is written to a hidden temporary file (the engine
skips dot files) and renamed to `<mods>/<id>.citymod`. Older packages of the same mod are then removed. A wrong
digest, a mismatched or a bad package installs nothing.

## What it reads and writes

The launcher writes the same files `crates/av-mods` reads when the engine starts, in the same format, so the
in-game Mods screen and the launcher agree:

| What | Where | Format (source) |
|---|---|---|
| Mod packages | `AVENUE_MODS`, else `<data dir>/dev.avenue4.launcher/Mods/*.citymod` | zip with `mod.toml` (`package.rs`, `discovery.rs`) |
| Enabled / trusted | `<settings>/choices.toml` | `enabled = [ids]`, `trusted = ["id@version"]` (`choices.rs`) |
| Package origin | `<mods>/.avenue-origin.toml` | per id: version, SHA-256, size and whether the registry verified it (`mods.rs`) |
| Mod settings | `<settings>/<id>.toml` | one key per setting, in schema order; a choice is saved as its option text (`settings/values.rs`) |
| Launcher settings | `<config dir>/dev.avenue4.launcher/avenue-launcher.toml` | profiles, game data path, display, registry URL, extra args and env, error reports consent (`config.rs`) |
| Error reports | `<config dir>/dev.avenue4.launcher/avenue-error-reports.json` | the unsent queue (at most 20) and the list of sent reports; internal state, not settings (`error_reports.rs`) |
| Legacy plugins | `<documents>/SimCity 4/Plugins` (on) and `<documents>/SimCity 4/PluginsDisabled` (off) | classic plugin files (`.dat`, `.sc4lot`, `.sc4desc`, `.sc4model`, `.sc4plugin`) or folders placed by hand; turning one off moves it to `PluginsDisabled` (`mods.rs`) |

`<settings>` depends on the profile. The `enhanced` profile uses the engine's own folder
(`AVENUE_MODS_SETTINGS`, else `<config dir>/dev.avenue4.launcher/ModSettings`). Every other profile has its own folder under
`<config dir>/dev.avenue4.launcher/LauncherProfiles/<id>/ModSettings`. A profile with mods off gets an empty folder, so no
mod loads. The launcher always passes the folder to the engine as `AVENUE_MODS_SETTINGS`.

A mod is on or off. Turning a native mod on writes `enabled` and `trusted` in one save, so the engine runs it at
the next start. Built-in mods and packages the registry verified (the origin file still matches the package on
disk) turn on in one click. Native code nobody verified (a sideloaded `.citymod`, or an unverified registry
listing) turns on only after the player answers "Enable anyway". Turning a mod off removes its trust only when it
was not curated. Before every launch and every list, the launcher heals the older half-on state: an enabled native
mod without trust is trusted when curated and turned off when not.

The `enhanced` profile starts with the preset `mods::ENHANCED_PRESET` turned on for the installed mods it names,
written only when its `choices.toml` does not exist yet. Vanilla keeps no mods.

The settings file was `avenue-launcher.json` before launcher config version 2. On the first start with only the
JSON file there, the launcher reads it, writes `avenue-launcher.toml` and renames the JSON file to
`avenue-launcher.json.bak` (never deleted; an older `.bak` is kept as `.bak.1`, ...). A JSON config keeps its
resolution: a width and height become `resolution = "custom"`, none becomes `"saved"`. New configs start with
`"auto"`. The launcher writes no other JSON settings file; the mod settings and choices were already TOML.

Window size: "Auto" passes no `-r` (the engine opens at the display's size, in points, by itself), "Saved" keeps the
size the game saved (`AVENUE_CLASSIC_RES=1` stops the engine from replacing it with the display's size) and "Custom"
passes `-r<W>x<H>x32`.

UI: every profile has a UI setting. `classic` (the only choice of the Vanilla profile, and the default of new
profiles) passes `--ui-theme classic`: the game's own panels. The `enhanced` profile starts on `default`. The HTML HUD is an installable theme: `default` or the id of a theme
mod found in the mods folder (`theme/theme.toml`) passes `--ui-theme <base>` and `AVENUE_HTML_UI_DIR=<theme folder>`.
A saved `console` choice is read as `default`. With no theme named, an enabled HUD theme mod turns the HUD on, so
the launcher always names one.

Launch flags map to the engine's own switches and variables: `-w`/`-f`, `-r<W>x<H>x32`,
`-CustomResolution:enabled`, `-intro:off`, `--real-user-dir`, `AVENUE_GAMEDATA`, `AVENUE_MUTE`, `AVENUE_VSYNC`,
`AVENUE_MAX_FPS`, `AVENUE_ORIGINAL_FPS_CAP`, `AVENUE_CLASSIC_RES` and `AVENUE_HTML_UI_DIR`.

`avenue://install/<slug>/<version>` links (`deep_link.rs`) are parsed strictly; the audited version and SHA-256 come
from the registry, the player confirms, and the mod is turned on in the active profile after the install, unless it
is native code nobody verified. The launcher reads such a link from its arguments; registering the scheme with the
operating system is part of the installer.

## Error reports

Off unless the player turns them on. On the first open the launcher asks once ("Send error reports" or "Don't
send"); closing the dialog answers nothing and it asks again at the next start. Settings › Privacy shows the
status, the date, a switch, what a report contains with an example, and the reports sent so far.

`src-tauri/src/error_reports.rs` holds the rules and their tests. In short: only `[errorReports] consent =
"granted"` with the current notice version, a timestamp and an install id counts; only the consent command writes
it (`save_launcher_config` keeps the value already held, and the JSON migration drops any); every report, queue
write and request needs a `GrantedConsent` token that only a fresh read of the config file can produce; the
engine's output is kept for a report only when the consent was granted at launch; turning reports off deletes the
unsent queue first. A launcher built with `AVENUE_ERROR_REPORTS=off` never sends.

A report is posted to `{registryUrl}/api/v1/error-reports` with a 5-second
timeout. One that fails waits in a queue of at most 20 for the next start. The fields: launcher and engine
versions, OS and arch, the kind (engine crash or non-zero exit, engine panic, launcher error), exit code or
signal, the panic message and the last 200 lines of engine output with the home folder replaced by `~` and the
user name removed, the enabled mods and their versions, a random install id (new at each grant), a random report
id and the time. A Stop, a clean exit or SIGINT/SIGTERM/SIGHUP is not reported.

## Layout

```
launcher/
  index.html, vite.config.ts, tsconfig*.json, package.json, public/brand/ (wordmark, AV4 emblem)
  src/
    main.tsx, App.tsx   shell, boot, events, shortcuts (⌘1–6 pages, ⌘K search, ⌘↵ launch, ⌘S save settings)
    api.ts              Tauri commands and events, or the mock; browser registry client
    mock.ts             browser-preview backend and preview registry
    types.ts            the JSON shapes of the Rust structs
    state.ts            shared state context and formatters
    index.css           Tailwind v4 theme (design tokens)
    components/         Sidebar, ModSettingsModal, ModPage, AvenueLogo, ui (raised keys, dropdown, filter rail, switches, toasts, ...)
    views/              Play, Mods, Discover, DataProfiles, Settings, Console
  src-tauri/
    src/lib.rs          #[tauri::command]s
    src/mods.rs         discovery, manifest checks, choices, settings values
    src/registry.rs     registry client, SHA-256 verified install
    src/config.rs       avenue-launcher.toml (and the migration from avenue-launcher.json), folder rules
    src/error_reports.rs  opt-in error reports: consent, report, queue, sending
    src/launch.rs       binary lookup, command line, process + log streaming
```
