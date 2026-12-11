# Modding UI standard

A mod has two places to show itself: the launcher, before and between sessions, and the game, while a city runs.
Each value lives in exactly one of them. This page says which goes where and how the two stay in sync.

## Launcher configuration

What it is: the mod's settings page, drawn by the launcher from data, without running mod code.

- Declared in `mod.toml` as `[settings.<key>]` tables (type, default, range or choices, label, help text), in page
  order. A mod may also declare the same keys with `Registrar::setting`; a key declared in both must agree.
- Stored per mod in `<settings_dir>/<id>.toml` (`ModPaths::settings_file`). The launcher writes this file; the game
  reads it at load and again on `ModControl::SettingsChanged`.
- Enable, disable and trust choices live in `choices.toml`, also written by the launcher.

Use it for values a player sets once and keeps: difficulty multipliers, feature switches, keybinding defaults,
colour schemes, limits. Rule of thumb: if the value belongs in a save-independent preferences file, it is a
launcher setting.

## In-game runtime UI

What it is: controls the game draws for the mod inside the running game, tied to the city in front of the player.

A mod with the `ui` capability describes its elements with commands (`avenue_mod_api::ui`); it never draws:

| Command | Shows | Example |
|---|---|---|
| `RegisterToolbarButton` | a button in the strip at the top right of the city view | "Road tools (Alt+R)" |
| `RegisterPanel`, `SetPanelOpen` | a window under the strip: title, close button, tabs, widgets | the tools' options |
| `UpdateWidget` | a new text or value in a widget of a panel | "Network: Avenue" |
| `ShowToast` | a line in the banner at the top centre, for its seconds | "Placed 2x2 Road Roundabout" |
| `RegisterKeybinding` | nothing; a key the game turns into a `UiAction` | a hotkey |
| `RegisterHud` | an always-on element: the classic UI keeps it without drawing it, the HTML HUD publishes it to themes as `mods.<id>.huds` | Mayor Dashboard HUD: funds trend next to the date |

The widgets of a panel are `Label` (wraps over up to four lines), `Button`, `Toggle` (the game's checkbox), `Slider`
(`-` / value / `+`, one step a click), `Separator` and `Row` (its widgets side by side in equal cells). A panel is as
wide as the mod asked and as tall as it asked or as its tallest tab needs, inside the screen.

What the player does comes back to the owner as `Hook::UiAction` (27), after the game updated its own copy of the
element (a toggle is flipped, a slider moved, a closed panel closed):

| The player | `id` | `value` |
|---|---|---|
| clicks a toolbar button, presses a key binding | the element's id | none |
| clicks a button of a panel | `panel/widget` | none |
| clicks a toggle | `panel/widget` | `Bool`, the new state |
| moves a slider | `panel/widget` | `Float`, the new value |
| picks a tab | the panel's id | `Text`, the tab's id |
| closes a panel with its close button | the panel's id | `Bool(false)` |

A key binding fires only when no mod's `Hook::Key` (26, cancellable) cancelled the key, so a mod handles a key in
one of the two, never both.

Keys: the mods are asked before the game, wherever the keyboard is (the city view, a panel, a button), except in a
text field and under a modal window. A cancelled key never reaches the game, so a mod must take only keys the game
does not use: the plain letters are the game's tools (`R` is the road tool) and `F9` to `F12` its option dialogs.
Use a letter with Alt and say the shortcut where the player sees it (the toolbar button's label, the panel's title,
a toast).

How it is drawn (`avenue::mod_world::ui`): the game's own way. Each element is a generated UI script built by the
game's UI script service from the retail controls (push button, checkbox, text, flat rectangle), a child of the
main window like every game window, so the window manager routes the mouse: a click on a panel or the strip never
reaches the city under it, and the toast banner lets the mouse through. No foreign widget toolkit. The windows are
rebuilt only when the mods' UI changed. They exist only while a mod runs on an open city view, and never in
deterministic runs.

Three rules keep an overlay on the city view working, for the strip, the panels, the toasts and a HUD mod's dock:

- its root window has no private buffer (`winflag_pbuff=no`): the city view repaints the whole screen every frame,
  and only a window that draws straight to the screen is drawn again on top of it;
- it has no title bar, and making it leaves the keyboard where it was (a new window takes it otherwise);
- the strip sits left of any game window in the top right corner (the tutorial, a message box), and the panels
  follow it.

Use it for things that only make sense with a city open: live readouts, one-off actions on the current city,
camera control, tool modes. Rule of thumb: if the value changes every month or applies to one city, it is runtime
UI or city state (an attachment saved with the city), never a launcher setting.

### Where a mod's parts show in the HTML HUD

- A mod's keys stand on the key bar, after the mayor keys, lit while the mod's panel with the key's id is open. Its
  open panels float at the top left; a panel of buttons alone with a key's id is a menu that drops from that key.
- Keys show an icon, never text, because names change length with every language: a key's `label` and `tooltip`
  are the name and the detail line of its tooltip. A theme's own controls do the same with `title="Name: detail"`.
- A click calls `mod.action(<mod>, <id>)`: the key's id, or `<panel>/<widget>` for a control with its new value
  (`Bool` for a toggle, `Float` for a slider step, none for a button). A panel's close key sends the panel's id with
  `false`. The mod answers with commands: it opens and closes its panels and updates its widgets itself.
- A theme folder (`AVENUE_HTML_UI_DIR`) adds parts without copying its base: `[[ui.fragment]]` entries in
  `theme.toml` (`slot`, `entry`) put a template into a slot; its `<style>` applies inside the part only. A fragment
  whose manifest id is a code mod's id sees that mod's data as `mod` and may call `mod.action` for it.
- Slots: every theme places `overlay`, `top-right`, `left-rail`, `panel`, `query-card`, `toast` and `toolbar`;
  the default theme also places `key-bar` (end of the key bar), `mayor-view` (a view of the mayor panel, shown by its
  own `local.view`), `status-strip` (the readouts of the bottom strip) and `region-top` (the region's top strip).
- Example: `examples/mods/ui_examples` (a wasm mod: Desk key and panel, Tools menu, toasts, a HUD line) with its theme folder
  `examples/mods/ui_examples/theme` (a key-bar tray of picture tiles, a status-strip readout, restyled toasts).

## The classic UI is the default; Blitz themes are mods

With no choice made the game draws the native classic UI (`ui_bridge::theme_of(None)` is `None`). The HTML HUD is an
opt-in, in this order of strength: `--ui-theme <name>`, then `AVENUE_HTML_UI=<name>`, then an enabled mod with
`capabilities = ["ui"]` and a `[ui] theme`. An explicit `classic` (or an empty value) beats a mod. Disabling the mod
brings the classic UI back, and a build without the `blitz-ui` feature, or a deterministic run that did not ask for the
HUD, keeps the classic UI. The installable default HUD is `mods/avenue_console`: `kind = "content"`,
`capabilities = ["ui"]`, `[ui] theme = "default"`, no code. `console` is accepted everywhere as another name
for `default`.

### The `[ui]` section of `mod.toml`

A `[ui]` table without the capability `ui` is a manifest error, and any key other than these is an error too:

| Key | Meaning |
|---|---|
| `theme` | The HUD theme the mod turns on while it is enabled: a built-in one (`default`, `modern-l`) or the theme folder the mod ships (`ui/<theme>/theme.toml`) |
| `extends` | The theme this one stands on, when it adds to another instead of replacing it |
| `[[ui.fragment]]` | `slot` and `entry`: a template put into a slot. `entry` is a relative path inside the package |

### The theme folder

A theme folder's `theme.toml` has `id`, `name`, `version`, `kind = "ui-theme"` and optional `extends` (a built-in theme:
`core`, `modern-l`, `default`; default `default`), `css`, `scss` (Sass compiled in memory, no `@import`), `templates`,
`fonts` and `[[ui.fragment]]`. These keys may also sit in a `[ui]` table. The folder (or its `ui/` subfolder) holds
`tokens.css`/`theme.css` (read by default), `templates/<name>.html`, `icons/<name>.svg`, `fonts/`, `tex/` (pictures
named `url(tex/<file>)`) and data files such as `minimap.toml`. Files are looked up by name from the top layer down: a
template, icon or token a theme doesn't have comes from the layer below. Colours and geometry are CSS custom
properties (`--av-*` in `core`; `--mat`, `--ink`, `--lamp`, `--fillet`, ... in the default theme), so a `tokens.css` that
changes them recolours the whole HUD. Templates use `{{ }}`, `av-if`, `av-for`, `class:name`, `on:click="call(...)"`,
`<av-slot>`, `<av-include>`, `<av-icon>` and `<av-view>`; they read one typed snapshot per frame (`city`, `funds`,
`date`, `speed`, `rci`, `scene`, `mods.<id>`, ...) and `local.*` for the HUD's own state. Calls go only through the
closed list of `call` names.

Try a folder with `AVENUE_HTML_UI=<name> AVENUE_HTML_UI_DIR=<folder>` (saved changes reload live); `AVENUE_MODS` points the
game at a scratch mods folder; the HUD's end-to-end tests are
`cargo test --release -p av-e2e --features blitz-ui --test blitz_hud`. Package with `zip -rX my_theme.citymod mod.toml
<theme folder>` and publish it from a Creator account.

### Third-party theme mods

A `.citymod` can ship its own theme folder, at `ui/<theme>/` (with `ui/<theme>/theme.toml`), and name it with
`[ui] theme = "<theme>"` plus `capabilities = ["ui"]`. `tools/sc4 mod pack` packs `ui/` (and `theme/` when `mod.toml`
has a `[ui]` section), and Avenue loads the unpacked folder directly. A theme that names no `extends` stands on
`default`. Saved changes to the folder are hot reloaded. A fragment's `<style>` is scoped to the fragment. Sass is
compiled in memory with no filesystem access (`@import` is not followed) and a compile over 2 seconds is given up.
Security: trust follows where the theme was loaded from, never the `id` in its `theme.toml`. A folder theme that
declares `id = "default"` is still untrusted markup, so the calls that destroy player data (such as deleting a region)
are refused for it; only the built-in themes may run them. `tools/sc4 mod check` validates the manifest and the `[ui]`
files.

### Scaling, accessibility and failure

The HUD is laid out in logical pixels and drawn at the window's whole-number scale factor; the default theme slims its bar
below 1800 px, moves readouts into the strip below 1550 px and no longer fits below 1260 px. Controls show icons with a
`title="Name: detail"` tooltip; selected states are light and relief, not hue alone. A theme file that fails to load (bad
manifest, CSS or Sass error, a template with a syntax error, a path that is absolute, climbs out of the folder or leaves
it through a symlink) is reported and skipped, so the layer below shows through and the HUD never breaks; an unknown
theme name falls back to `modern-l` with an error.

## No duplication

- A setting has one owner. The launcher page is the editor for every `[settings.*]` key. An in-game panel may show
  a setting and may offer a shortcut to change it, but it writes through the same `<id>.toml` file and the same
  validation (`Schema`), never through a private copy.
- Per-city state is never a setting. It lives in the mod's attachments and is saved with the city.
- Enable, disable and reload are launcher actions. An in-game control that toggles a mod sends the same
  `ModControl` the launcher sends.

## Sync

Both sides change the game through one queue, `ModControl` (`Enable`, `Disable`, `Reload`, `SettingsChanged`).
Any thread may hold a `ModControlTx` (`Mods::control()`); `site::frame(dt)` drains it once per frame, also while
the city is paused, and recomputes the active flag.

- Settings: the launcher writes `<id>.toml`; a file watcher on the game side sends `SettingsChanged(id)`; the game
  re-reads and validates the file and raises `Hook::SettingsChanged` for that mod. An in-game edit takes the same
  path in reverse: write the file, then send `SettingsChanged`. The file is always the source of truth.
- Enable and disable: code mods (`wasm`, `native`) apply live (`ToggleMode::Live`): the game unloads or loads the
  instance, keeps its city state parked across the toggle and raises `Disabling` / `Enabled`. Content mods
  (`ToggleMode::Restart`) wait for the next start; the launcher shows that with `Mods::needs_restart_for(id)`, and
  `Mods::pending_live()` lists the code mods whose saved choice is not applied yet.
- Reload: a new `mod.wasm` replaces the running one only if it boots, declares the same things and fits the
  budget; otherwise the old instance keeps running and the problem is logged.

Current gaps: the file watcher and the per-frame `site::frame` call belong to `avenue` and are not wired yet;
`ModControl` can already be sent and drained.
