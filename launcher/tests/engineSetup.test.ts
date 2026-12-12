// Behaviour: a launcher with no engine installs one at start and shows it on the Play page: the progress of the
// download (from the `avenue://engine-install` events, never going back), then the install; a failure shows its
// error with a Retry, and Play stays off with the reason next to it. With an engine found, nothing of this shows
// and Play only waits for the game data. A new config plays full screen at the display's size.
// Why: the first v0.0.1 install showed no engine screen at all: the only trace of the missing engine was a line in
// the update dialog, and Play gave no reason.

import "./setup";

import assert from "node:assert/strict";
import { afterEach, test } from "node:test";

import { clearMocks } from "@tauri-apps/api/mocks";
import { h } from "preact";
import { render } from "preact-render-to-string";

import { api } from "../src/api";
import { IDLE_SETUP, engineMissing, engineSourceKey, loadNotice, onProgress, playBlockReason, saveNotice, setupBusy, setupProgress, type EngineSetup } from "../src/engineSetup";
import { playBlocked } from "../src/launchGuard";
import { LauncherCtx, type Launcher } from "../src/state";
import { EngineNoticePanel, EngineSetupPanel } from "../src/views/PlayView";
import { recordIpc } from "./ipc";
import { launcherFile } from "./source";
import { makeI18n } from "../src/i18n/index";

afterEach(() => clearMocks());

const noEngine = { binary: { path: null }, gameData: { valid: true } } as never;
const withEngine = { binary: { path: "/x/Engine/0.0.2/avenue" }, gameData: { valid: true } } as never;

test("the progress events move the bar forward only, then to the install", () => {
  let s: EngineSetup = { phase: "checking" };
  s = onProgress(s, { phase: "downloading", received: 0, total: 1000 });
  assert.deepEqual(s, { phase: "downloading", received: 0, total: 1000 });
  s = onProgress(s, { phase: "downloading", received: 600, total: 1000 });
  assert.equal(setupProgress(s), 0.6);
  assert.deepEqual(onProgress(s, { phase: "downloading", received: 300, total: 1000 }), s, "never goes back");
  assert.equal(setupProgress(onProgress(s, { phase: "downloading", received: 5000, total: 1000 })), 1, "clamped");
  s = onProgress(s, { phase: "installing" });
  assert.deepEqual(s, { phase: "installing" });
  assert.ok(setupBusy(s));
  // The bundled copy failed and a download follows: the bar starts again.
  assert.equal(onProgress(s, { phase: "downloading", received: 1, total: 4 }).phase, "downloading");
  // After the end, late events change nothing.
  const failed: EngineSetup = { phase: "failed", error: "404" };
  assert.equal(onProgress(failed, { phase: "downloading", received: 1, total: 2 }), failed);
  assert.equal(onProgress(IDLE_SETUP, { phase: "installing" }), IDLE_SETUP);
});

test("Play is off with the engine's reason while no engine is found, and only then", () => {
  assert.equal(engineMissing(null), false, "not read yet is not missing");
  assert.ok(engineMissing(noEngine));
  assert.equal(playBlockReason(noEngine, { phase: "checking" }), "engineInstalling");
  assert.equal(playBlockReason(noEngine, { phase: "downloading", received: 1, total: 2 }), "engineInstalling");
  assert.equal(playBlockReason(noEngine, { phase: "failed", error: "x" }), "engineFailed");
  assert.equal(playBlockReason(noEngine, IDLE_SETUP), "noEngine");
  assert.equal(playBlockReason(withEngine, { phase: "failed", error: "x" }), null, "an engine found: Play");
  assert.equal(playBlockReason({ ...(withEngine as object), gameData: { valid: false } } as never, IDLE_SETUP), "noGameData");
  assert.equal(playBlockReason(null, IDLE_SETUP), "noGameData");
  // An update in progress holds Play with an engine there; a failed update leaves the old engine playable.
  assert.equal(playBlockReason(withEngine, { phase: "downloading", received: 1, total: 2 }), "engineUpdating");
  assert.equal(playBlockReason(withEngine, { phase: "installing" }), "engineUpdating");
  // The same cases as the Play key and the shortcut: `playBlocked`, or an engine job running.
  const setups: EngineSetup[] = [IDLE_SETUP, { phase: "checking" }, { phase: "failed", error: "x" }, { phase: "installing" }];
  for (const env of [noEngine, withEngine, null, { binary: { path: null }, gameData: { valid: false } } as never])
    for (const s of setups) assert.equal(playBlockReason(env, s) !== null, playBlocked(env) || setupBusy(s));
});

test("the 'engine was updated' notice is kept until the player closes it", () => {
  const box = new Map<string, string>();
  const store = { getItem: (k: string) => box.get(k) ?? null, setItem: (k: string, v: string) => void box.set(k, v), removeItem: (k: string) => void box.delete(k) };
  assert.equal(loadNotice(store), null);
  saveNotice({ version: "0.0.3", notes: "Faster roads." }, store);
  assert.deepEqual(loadNotice(store), { version: "0.0.3", notes: "Faster roads." }, "it survives a restart");
  saveNotice(null, store);
  assert.equal(loadNotice(store), null);
  box.set("avenue-engine-updated", "{not json");
  assert.equal(loadNotice(store), null, "a damaged entry is no notice");
});

const panel = (engineSetup: EngineSetup, engineJob = "install") =>
  render(h(LauncherCtx.Provider, { value: { engineSetup, engineJob, installEngine: async () => {}, navigate: () => {} } as unknown as Launcher }, h(EngineSetupPanel, {})));

test("the panel shows the download's progress, and a failure with its error and Retry", () => {
  const busy = panel({ phase: "downloading", received: 12 * 1024 * 1024, total: 48 * 1024 * 1024 });
  assert.match(busy, /Installing the Avenue engine/);
  assert.match(busy, /role="progressbar"[^>]*aria-valuenow="25"/);
  assert.match(busy, /12\.0 MB of 48\.0 MB/);
  assert.doesNotMatch(busy, /Retry/);

  const url = "https://github.com/avenue-4/avenue/releases/download/v0.0.1/avenue-0.0.1-macos-aarch64.zip: 404 Not Found";
  const failed = panel({ phase: "failed", error: url });
  assert.match(failed, /The engine could not be installed/);
  assert.ok(failed.includes(url), "the error itself is shown");
  assert.match(failed, /Retry/);
  assert.doesNotMatch(failed, /role="progressbar"/);

  const unavailable = panel({ phase: "unavailable" });
  assert.match(unavailable, /Open Settings/);

  const update = panel({ phase: "failed", error: "the update's signature does not match the Avenue release key" }, "update");
  assert.match(update, /The engine update failed/);
  assert.match(update, /keep playing on the current engine/);
  assert.match(update, /signature does not match/);
  assert.match(update, /Retry/);
});

test("after an update the Play page says what changed", () => {
  const notice = (n: { version: string; notes: string }) =>
    render(h(LauncherCtx.Provider, { value: { engineNotice: n, dismissEngineNotice: () => {} } as unknown as Launcher }, h(EngineNoticePanel, {})));
  const html = notice({ version: "0.0.3", notes: "Faster loading.\nRoads under bridges no longer flicker." });
  assert.match(html, /Faster loading\.\nRoads under/, "one note per line");
  assert.match(html, /The engine was updated to 0\.0\.3/);
  assert.match(html, /What changed\?/);
  assert.match(html, /Roads under bridges no longer flicker\./);
  assert.match(html, /Got it/);
  assert.match(notice({ version: "0.0.3", notes: " " }), /This release has no notes\./);
});

test("the first-run install is the install_engine command, and App starts it when no engine is found", async () => {
  const seen = recordIpc({ install_engine: () => ({ version: "0.0.2", removed: [] }) });
  assert.deepEqual(await api.installEngine(), { version: "0.0.2", removed: [] });
  assert.deepEqual(seen, [{ cmd: "install_engine", args: {} }]);
  const app = launcherFile("src/App.tsx");
  assert.match(app, /if \(engineMissing\(first\)\)/);
  assert.match(app, /runEngine\("install"\)\.finally\(\(\) => void checkUpdates\(\)\)/, "the update check waits for the engine");
});

test("a new config plays full screen at the display's size", () => {
  const rust = launcherFile("src-tauri/src/config.rs");
  assert.match(rust, /window_mode: WindowMode::Fullscreen,\n\s*resolution: Some\(Resolution::Auto\)/);
  assert.match(launcherFile("src/mock.ts"), /display: \{ windowMode: "fullscreen", resolution: "auto"/);
});

// Behaviour: where the engine was found reads in the player's language ("0.0.2, instalado"), for every origin the
// backend names; an unknown origin is shown as it came. Why: the Engine line said "0.0.2, updated" in Portuguese.
test("every engine origin of launch::binary_candidates has a translated word", () => {
  const rust = launcherFile("src-tauri/src/launch.rs");
  const origins = [...rust.matchAll(/out\.push\(\(.*, "([a-z ]+)"\)\);/g)].map((m) => m[1]);
  assert.deepEqual(origins.sort(), ["bundled", "configured", "debug build", "release build", "updated"]);
  const pt = makeI18n("pt-BR", () => {});
  for (const o of origins) assert.ok(engineSourceKey(o), o);
  assert.equal(pt.t(engineSourceKey("updated")!), "instalado");
  assert.equal(engineSourceKey("somewhere else"), null);
  assert.match(launcherFile("src/views/PlayView.tsx"), /engineSourceKey\(env\?\.binary\.source\)/);
});

// Behaviour: while the engine installs or updates, the Play key's face fills with the progress under its label;
// without a percentage it shows an even full-width fill. Reduced motion drops the fill's transition.
test("the Play key fills with the engine job's progress", () => {
  const view = launcherFile("src/views/PlayView.tsx");
  assert.match(view, /updating && "key-fill"/);
  assert.match(view, /"--fill": `\$\{percentText\}%`/);
  assert.match(view, /data-indeterminate=\{updating && percentText === null/);
  const css = launcherFile("src/index.css");
  assert.match(css, /\.key-fill > \.key-face \{[^}]*background-size: var\(--fill, 0%\) 100%/);
  assert.match(css, /prefers-reduced-motion: reduce\) \{\s*\.key-fill > \.key-face \{\s*transition: none/);
});
