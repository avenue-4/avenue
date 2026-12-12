// Behaviour: the built-in profiles start as the backend's do (Vanilla: no mods, the classic UI, no preset;
// Enhanced: mods on, the default HUD theme and the official preset), a saved file is normalized the same way
// (Vanilla is always mod-free on the classic UI, an older launcher's `console` theme is the default theme), and
// switching the active profile switches the settings folder a launch uses. VSync off is always `AVENUE_VSYNC=0` and
// no frame cap at all adds `AVENUE_MAX_FPS=0`, exactly as `launch.rs` (checked against its own fixture).
// Why: the browser preview is where the window is designed and checked; a preview that launched Vanilla with
// mods, or an uncapped game without `AVENUE_VSYNC=0`, showed a command line the real launcher never runs.

import "./setup";

import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";

import { MODS_PROFILE_ENV, WIN32_PARITY_ENV, displayEnv, profileEnv } from "../src/launchEnv";
import { createMock } from "../src/mock";
import { commandText } from "../src/platform";
import { CLASSIC_THEME, DEFAULT_UI_THEME, ENHANCED_PRESET, defaultProfiles, modPreset, normalizeProfiles, profileActions } from "../src/profiles";
import type { Display, LaunchPreview, LauncherConfig, Profile } from "../src/types";
import { launcherFile } from "./source";

/** The preview keeps its config in localStorage (each test starts from an empty one) and sizes Auto from the screen. */
beforeEach(() => {
  Object.defineProperty(globalThis, "screen", { value: { width: 2560, height: 1440 }, configurable: true, writable: true });
  const store = new Map<string, string>();
  const shim = {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, String(v)),
    removeItem: (k: string) => void store.delete(k),
    clear: () => store.clear(),
  };
  Object.defineProperty(globalThis, "localStorage", { value: shim, configurable: true, writable: true });
});

const DISPLAY: Display = { windowMode: "windowed", resolution: "saved", width: null, height: null, customResolution: false, vsync: false, maxFps: 0, originalFpsCap: false, mute: false, skipIntro: false, fpsHud: "off" };

const vsyncOf = (env: [string, string][]) => env.filter(([k]) => k === "AVENUE_VSYNC").map(([, v]) => v);

test("the launch env is launch.rs's, case by case from its fixture", () => {
  // `src-tauri/tests/fixtures/launch_env.json` is written by the Rust test
  // `the_launch_env_fixture_is_what_command_line_sets` from `command_line` itself.
  const table = JSON.parse(launcherFile("src-tauri/tests/fixtures/launch_env.json")) as { display: Display; env: [string, string][] }[];
  assert.ok(table.length >= 5, "the fixture covers the frame-rate cases");
  for (const { display, env } of table) assert.deepEqual(displayEnv(display), env, JSON.stringify(display));
});

test("VSync off is always passed, with or without a cap", () => {
  assert.deepEqual(vsyncOf(displayEnv(DISPLAY)), ["0"], "no cap: nothing holds the game at the display's rate");
  assert.deepEqual(vsyncOf(displayEnv({ ...DISPLAY, maxFps: 60 })), ["0"], "a cap of 120 or less: the engine would turn VSync on");
  assert.deepEqual(vsyncOf(displayEnv({ ...DISPLAY, originalFpsCap: true })), ["0"]);
  assert.deepEqual(vsyncOf(displayEnv({ ...DISPLAY, vsync: true })), ["1"], "VSync asked for wins");
  assert.deepEqual(displayEnv({ ...DISPLAY, mute: true, fpsHud: "advanced" }), [
    ["AVENUE_MUTE", "1"],
    ["AVENUE_VSYNC", "0"],
    ["AVENUE_MAX_FPS", "0"],
    ["AVENUE_FPS_HUD", "advanced"],
  ]);
});

test("the preview's launch of the default config is uncapped with VSync off", async () => {
  const mock = createMock();
  const preview = await mock.invoke<LaunchPreview>("preview_launch", { profileId: "enhanced" });
  assert.deepEqual(vsyncOf(preview.env), ["0"]);
  assert.deepEqual(preview.env.filter(([k]) => k === "AVENUE_MAX_FPS"), [["AVENUE_MAX_FPS", "0"]]);
});

test("Vanilla and Enhanced start as the backend's defaults", () => {
  const [vanilla, enhanced, custom] = defaultProfiles();
  assert.deepEqual([vanilla.id, vanilla.modsEnabled, vanilla.uiTheme, modPreset(vanilla)], ["vanilla", false, CLASSIC_THEME, []]);
  assert.deepEqual([enhanced.id, enhanced.modsEnabled, enhanced.uiTheme, modPreset(enhanced)], ["enhanced", true, CLASSIC_THEME, ENHANCED_PRESET], "a new config starts on the classic interface");
  assert.deepEqual([custom.modsEnabled, custom.uiTheme, modPreset(custom)], [true, CLASSIC_THEME, []], "only Enhanced gets the preset");
  // The same names as the backend's constants.
  const mods = launcherFile("src-tauri/src/mods.rs");
  const preset = /pub const ENHANCED_PRESET: &\[&str\] = &\[([^\]]*)\]/.exec(mods)?.[1];
  assert.deepEqual(preset?.split(",").map((s) => s.trim().replace(/"/g, "")), [...ENHANCED_PRESET]);
  assert.match(mods, new RegExp(`pub const DEFAULT_THEME: &str = "${DEFAULT_UI_THEME}";`));
  assert.match(mods, new RegExp(`pub const CLASSIC_THEME: &str = "${CLASSIC_THEME}";`));
});

test("a saved file is normalized: Vanilla stays mod-free on the classic UI, the old console theme is the default", () => {
  const saved: Profile[] = [
    { id: "Vanilla", name: "Mine", description: "", modsEnabled: true, accent: "slate", uiTheme: "default", uiThemeDir: "/my/theme", win32Parity: false },
    { id: "enhanced", name: "", description: "", modsEnabled: false, accent: "amber", uiTheme: "", win32Parity: false },
    { id: "custom", name: "C", description: "", modsEnabled: false, accent: "indigo", uiTheme: "console", uiThemeDir: "  ", win32Parity: false },
    { id: "custom", name: "C2", description: "", modsEnabled: true, accent: "teal", uiTheme: "", win32Parity: false },
  ];
  const { profiles, active } = normalizeProfiles(saved, "gone");
  assert.deepEqual(
    profiles.map((p) => [p.id, p.name, p.modsEnabled, p.uiTheme, p.uiThemeDir ?? null]),
    [
      ["vanilla", "Mine", false, CLASSIC_THEME, null],
      ["enhanced", "enhanced", true, DEFAULT_UI_THEME, null],
      ["custom", "C", true, DEFAULT_UI_THEME, null],
      ["custom-2", "C2", true, CLASSIC_THEME, null],
    ],
  );
  assert.equal(active, "vanilla", "an active id that names no profile falls back to the first");
  const without = normalizeProfiles([{ id: "x", name: "X", description: "", modsEnabled: false, accent: "teal", uiTheme: "classic", win32Parity: false }], "x");
  assert.deepEqual([without.profiles.map((p) => p.id), without.active], [["vanilla", "x"], "x"], "a Vanilla profile is always there");
});

// Behaviour: a profile id becomes a folder name one character at a time, as `config.rs` `sanitize_id` makes it:
// ASCII letters (lower-cased), digits, `-` and `_` stay, every other character is one `-`.
// Why: the preview lower-cased with Unicode rules first and replaced UTF-16 halves, so an emoji became `--`, the
// Kelvin sign `k` and a dotted capital I `i-`, folders the real launcher never creates.
test("profile ids become the folder names config.rs makes, one character at a time", () => {
  const profile = (id: string): Profile => ({ id, name: "P", description: "", modsEnabled: true, accent: "teal", uiTheme: "classic", win32Parity: false });
  const { profiles } = normalizeProfiles(["vanilla", "\u{1F600}", "K", "İx Night_1"].map(profile), "vanilla");
  assert.deepEqual(profiles.map((p) => p.id), ["vanilla", "-", "--2", "-x-night_1"]);
  // The same table as the backend's own test.
  assert.match(launcherFile("src-tauri/src/config.rs"), /\["vanilla", "-", "--2", "-x-night_1"\]/);
});

test("switching the active profile switches the folder a launch reads its mod settings from", async () => {
  const mock = createMock();
  const cfg = await mock.invoke<LauncherConfig>("get_launcher_config");
  const settingsOf = (p: LaunchPreview) => p.env.find(([k]) => k === "AVENUE_MODS_SETTINGS")?.[1];
  const enhanced = settingsOf(await mock.invoke<LaunchPreview>("preview_launch", {}));
  await mock.invoke("save_launcher_config", { cfg: { ...cfg, activeProfile: "vanilla" } });
  const vanilla = settingsOf(await mock.invoke<LaunchPreview>("preview_launch", {}));
  assert.ok(vanilla?.endsWith("/vanilla/NoMods"), `Vanilla launches with no mod settings: ${vanilla}`);
  assert.ok(enhanced && !enhanced.includes("NoMods") && enhanced !== vanilla, `${enhanced}`);
  const back = await mock.invoke<LauncherConfig>("save_launcher_config", { cfg: { ...cfg, activeProfile: "enhanced" } });
  assert.equal(back.activeProfile, "enhanced");
  assert.equal(settingsOf(await mock.invoke<LaunchPreview>("preview_launch", {})), enhanced);
});

test("the preview builds its profiles and launch flags from these functions", () => {
  const src = launcherFile("src/mock.ts");
  assert.match(src, /displayEnv\(d\)/);
  assert.match(src, /normalizeProfiles\(c\.profiles \?\? \[\], c\.activeProfile\)/);
  assert.match(src, /profiles: defaultProfiles\(\)/);
  assert.doesNotMatch(src, /\["AVENUE_MAX_FPS"/, "no second copy of the frame rate rules");
});

// Behaviour: a WASM-only profile passes `AVENUE_MODS_PROFILE=wasm-only` (the name `mods_profile.rs` gives it);
// compatibility (the default, and any value the launcher does not know) passes nothing.
// Why: the preview must show the command `launch.rs` `command_line` runs; a compatibility launch is unchanged.
test("the WASM-only mods profile reaches the preview's launch, compatibility passes nothing", () => {
  assert.match(launcherFile("src-tauri/src/mods_profile.rs"), new RegExp(`pub const PROFILE_ENV: &str = "${MODS_PROFILE_ENV}";`));
  const [, enhanced, custom] = defaultProfiles();
  assert.equal(enhanced.modsProfile, "compatibility");
  assert.deepEqual(profileEnv(enhanced), []);
  assert.deepEqual(profileEnv({ ...custom, modsProfile: "wasm-only" }), [["AVENUE_MODS_PROFILE", "wasm-only"]]);
  const { profiles } = normalizeProfiles(
    [
      { ...custom, id: "a", modsProfile: "wasm-only" },
      { ...custom, id: "b", modsProfile: "junk" as Profile["modsProfile"] },
      { ...custom, id: "c", modsProfile: undefined },
    ],
    "a",
  );
  assert.deepEqual(
    profiles.map((p) => [p.id, p.modsProfile]),
    [
      ["vanilla", "compatibility"],
      ["a", "wasm-only"],
      ["b", "compatibility"],
      ["c", "compatibility"],
    ],
  );
});

// Behaviour: a profile with Windows 32-bit parity on launches with exactly one `AVENUE_WIN32_PARITY=1`, right after
// the display flags and before the player's own variables, and the copied command shows it; with it off (the
// default, and what an older saved config without the field reads as) it is not passed. Only that profile gets it.
// Why: the preview must show the command `launch.rs` `command_line` runs; the engine reads the variable's presence.
test("Win32 parity reaches the preview's launch only for the profile that turned it on", async () => {
  assert.match(launcherFile("src-tauri/src/launch.rs"), new RegExp(`pub const WIN32_PARITY_ENV: &str = "${WIN32_PARITY_ENV}";`));
  assert.equal(WIN32_PARITY_ENV, "AVENUE_WIN32_PARITY");
  const [vanilla] = defaultProfiles();
  assert.equal(vanilla.win32Parity, false, "off by default");
  assert.deepEqual(profileEnv(vanilla), []);
  assert.deepEqual(profileEnv({ ...vanilla, win32Parity: true }), [["AVENUE_WIN32_PARITY", "1"]]);

  const mock = createMock();
  const cfg = await mock.invoke<LauncherConfig>("get_launcher_config");
  const parityOf = (p: LaunchPreview) => p.env.filter(([k]) => k === WIN32_PARITY_ENV).map(([, v]) => v);
  for (const id of ["vanilla", "enhanced", "custom"]) {
    assert.deepEqual(parityOf(await mock.invoke<LaunchPreview>("preview_launch", { profileId: id })), [], `${id}: off`);
  }
  const profiles = cfg.profiles.map((p) => (p.id === "vanilla" ? { ...p, win32Parity: true } : p));
  await mock.invoke("save_launcher_config", { cfg: { ...cfg, profiles, extraEnv: [{ key: "RUST_LOG", value: "info" }] } });
  const on = await mock.invoke<LaunchPreview>("preview_launch", { profileId: "vanilla" });
  assert.deepEqual(parityOf(on), ["1"]);
  const keys = on.env.map(([k]) => k);
  const at = keys.indexOf(WIN32_PARITY_ENV);
  assert.deepEqual([keys[at - 1], keys[at + 1]], ["AVENUE_FPS_HUD", "RUST_LOG"], keys.join(" "));
  assert.match(commandText(on.env, "/opt/avenue/avenue", on.args, false), / AVENUE_WIN32_PARITY=1 RUST_LOG=info \/opt\/avenue\/avenue /);
  assert.match(commandText(on.env, "C:\\Avenue\\avenue.exe", on.args, true), /\$env:AVENUE_WIN32_PARITY=1; \$env:RUST_LOG=info; & /);
  for (const id of ["enhanced", "custom"]) {
    assert.deepEqual(parityOf(await mock.invoke<LaunchPreview>("preview_launch", { profileId: id })), [], `${id}: only its own profile`);
  }
});

test("a saved profile without the parity field reads as off, and a stray value is not kept", () => {
  const saved = [
    { id: "vanilla", name: "V", description: "", modsEnabled: false, accent: "slate", uiTheme: "classic" },
    { id: "night", name: "N", description: "", modsEnabled: true, accent: "teal", uiTheme: "classic", win32Parity: "yes" },
    { id: "day", name: "D", description: "", modsEnabled: true, accent: "amber", uiTheme: "classic", win32Parity: true },
  ] as unknown as Profile[];
  const { profiles } = normalizeProfiles(saved, "vanilla");
  assert.deepEqual(profiles.map((p) => [p.id, p.win32Parity]), [["vanilla", false], ["night", false], ["day", true]]);
});

// Behaviour: Delete is off, with its reason, for Vanilla and Enhanced, for the profile in use, and for every profile
// while the game runs; another profile can be deleted when the game is closed. The card's menu uses this.
// Why: deleting the profile in use silently switched the launcher to Vanilla (the backend falls back to the first
// profile), also in the middle of a game started with it, and the next Play ran the original game without a word.
test("the profile in use cannot be deleted, nor any while the game runs", () => {
  const [vanilla, enhanced] = defaultProfiles();
  const night: Profile = { ...enhanced, id: "night", name: "Night" };
  assert.deepEqual(profileActions(night, { active: true, running: false }), { deleteDisabled: true, deleteReason: "data.no_delete_active" });
  assert.deepEqual(profileActions(night, { active: false, running: true }), { deleteDisabled: true, deleteReason: "data.no_delete_running" });
  assert.deepEqual(profileActions(night, { active: false, running: false }), { deleteDisabled: false, deleteReason: null });
  assert.equal(profileActions(vanilla, { active: false, running: false }).deleteReason, "data.no_delete_vanilla");
  assert.equal(profileActions(enhanced, { active: false, running: false }).deleteReason, "data.no_delete");
  assert.match(launcherFile("src/views/DataProfilesView.tsx"), /profileActions\(p, \{ active, running: game\.running \}\)/);
});

// Behaviour: the card menu's Delete, when off, still tells why on hover (its reason is the item's tooltip).
// Why: the classic menu hid every pointer event of a disabled item, so the reason `profileActions` gives was never
// seen and the player could not tell why Delete did nothing.
test("a disabled Delete still shows its reason", () => {
  assert.match(
    launcherFile("src/views/DataProfilesView.tsx"),
    /disabled: actions\.deleteDisabled,\s*hint: actions\.deleteReason \? t\(actions\.deleteReason\) : undefined,/,
  );
  const menu = /export function ActionMenu[\s\S]*?\n}\n/.exec(launcherFile("src/components/ui.tsx"))?.[0] ?? "";
  assert.match(menu, /title=\{it\.hint\}/);
  assert.doesNotMatch(menu, /disabled:pointer-events-none/, "a disabled item keeps its tooltip");
});
