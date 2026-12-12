<p align="center">
  <img src="docs/brand/avenue4-480.png" alt="Avenue 4" width="480">
</p>

<p align="center">
  <img src="https://img.shields.io/badge/written%20in-Rust-b7410e?logo=rust&logoColor=white" alt="Written in Rust">
  <img src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue" alt="License: GPL-3.0-or-later">
</p>

Avenue is a native Rust and wgpu engine for SimCity 4 Deluxe that plays your own copy of the game and keeps its
saves compatible with the original.

Website: [avenue4.dev](https://avenue4.dev) · Mods: [mods.avenue4.dev](https://mods.avenue4.dev) ·
Docs: [docs.avenue4.dev](https://docs.avenue4.dev) · Roadmap: [avenue4.dev/roadmap](https://avenue4.dev/roadmap)

## What Avenue is

Avenue reads the game's `.dat` archives from your install and runs the city, the region, the simulation and the
interface itself. It builds on macOS, Windows and Linux.

The engine in this repository is **vanilla**: the original game, rule for rule, with the same simulation. A city you
save here opens in SimCity 4 Deluxe, and a save from SimCity 4 Deluxe opens here. No mod is hardcoded in the engine;
everything beyond the original game arrives as a mod through a generic extension layer (`mod-api`, a WASM mod
runtime and the Blitz HTML/CSS UI engine).

## Quick start

You need your own copy of SimCity 4 Deluxe and a Rust toolchain (`rustup` picks the version pinned in
`rust-toolchain.toml`). On Linux, also install the system libraries for audio, input and windowing (on Debian and
Ubuntu: `pkg-config libasound2-dev libudev-dev libx11-dev libxkbcommon-dev libwayland-dev`).

```sh
git clone https://github.com/avenue-4/avenue
cd avenue
cargo run --release                      # the game (the HTML HUD is built in and off until a theme is chosen)
cargo run --release -- --vanilla         # the original game, mods off
```

Avenue looks for the game in the default Steam install on macOS and Linux (including the Steam Flatpak), and on
Windows in every Steam library and the default GOG, EA App / Origin and retail folders. For any other install, set
`AVENUE_GAMEDATA` to the folder that holds `SimCity_1.dat`.

On first run Avenue copies your regions into its own data folder and plays the copy, so your saves in
`Documents/SimCity 4` stay as they are. Pass `--real-user-dir` to play the real ones.

The launcher in `launcher/` (Tauri) manages profiles, mods and updates. It needs Node.js and `pnpm`:

```sh
cd launcher && pnpm install && pnpm tauri dev
```

## Installing the 0.0.1 launcher

The 0.0.1 builds are not code-signed yet, so the operating system warns before the first start.

- **macOS:** move `Avenue 4 Launcher.app` to `/Applications`, then clear the download quarantine once:

  ```sh
  xattr -dr com.apple.quarantine "/Applications/Avenue 4 Launcher.app"
  ```

- **Windows:** when SmartScreen shows "Windows protected your PC", click **More info**, then **Run anyway**.

**Uninstalling.** On macOS, move `/Applications/Avenue 4 Launcher.app` to the Trash. On Windows, open
Settings > Apps > Installed apps, pick Avenue 4 Launcher and choose Uninstall. Both leave your settings and the copy of
your regions in place; delete them by hand if you want them gone:

| System | Launcher settings | Avenue's copy of your regions |
|---|---|---|
| macOS | `~/Library/Application Support/dev.avenue4.launcher` | `~/Library/Application Support/sc4port` |
| Windows | `%APPDATA%\dev.avenue4.launcher` | `%APPDATA%\sc4port` |
| Linux | `$XDG_DATA_HOME/dev.avenue4.launcher` | `$XDG_DATA_HOME/sc4port` |

Your original saves in `Documents/SimCity 4` are never touched by uninstalling.

## Mods

**WASM mods.** Code mods are WebAssembly modules built against [`mod-api`](crates/mod-api) (API line 1.1) and
loaded by the engine's sandboxed runtime. No mod ships inside the engine. Mods are distributed through the registry
at [mods.avenue4.dev](https://mods.avenue4.dev).

**Classic plugins.** `.dat`, `.sc4lot`, `.sc4model` and `.sc4desc` files work as they do in the original game.

The examples in [`examples/mods/`](examples/mods) are for mod authors; `template` and `monthly_report` are members
of the workspace and build and test with it. The game does not load them by default.

| Example | Shows |
|---|---|
| [`template`](examples/mods/template) | The smallest WASM mod. Copy it to start your own. |
| [`monthly_report`](examples/mods/monthly_report) | A settings page and a monthly hook, with tests that drive it through a fake host. |
| [`ui_examples`](examples/mods/ui_examples) | A WASM mod with its own key, panel, menu, toasts and theme parts. |
| [`save_stamp_demo`](examples/mods/save_stamp_demo) | A content mod that declares it breaks original saves, to try the save stamp. |

The modding guide, including how to publish a mod, lives at [docs.avenue4.dev](https://docs.avenue4.dev);
[`docs/MODDING.md`](docs/MODDING.md) covers the engine side. Mods are built, packed and published with the `avenue`
creator CLI, which lives in its own repository: [avenue-4/avenue-cli](https://github.com/avenue-4/avenue-cli).

## Repository layout

| Path | Contents |
|---|---|
| [`crates/`](crates) | The engine: simulation, rendering, audio, UI, saves, the mod runtime and the `avenue` binary. |
| [`examples/mods/`](examples/mods) | Example mods for mod authors. |
| [`launcher/`](launcher) | The desktop launcher (Tauri and Preact). |
| [`docs/`](docs) | Architecture and modding references. |
| [`scenarios/`](scenarios) | Lua gameplay scenarios run by the headless test kernel. |

## Legal and credits

Avenue is an independent reimplementation of SimCity 4 Deluxe and is not affiliated with or endorsed by Electronic
Arts or Maxis. It requires your own copy of SimCity 4 Deluxe. This repository ships no game files.

Avenue is licensed under GPL-3.0-or-later ([`LICENSE`](LICENSE)). The website and the mod registry are not part of
this repository. Code, libraries and fonts from other projects, with their authors and licences, are listed in
[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md). To report a vulnerability, see [`SECURITY.md`](SECURITY.md).
