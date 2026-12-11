// Behaviour: classic plugins placed by hand are listed under the All and Legacy pills (searched by name in any
// case), each row carries the "Legacy Plugin" badge, and its switch moves the plugin through
// `set_legacy_plugin_enabled` with the profile shown. While the game runs, or while a move of that plugin is under
// way, the switch is off and nothing is sent.
// Why: the game reads `Plugins/` while it plays; a move then failed half-way on Windows, and two clicks raced two
// moves of the same folder.

import "./setup";

import assert from "node:assert/strict";
import { afterEach, test } from "node:test";

import { clearMocks } from "@tauri-apps/api/mocks";
import { h } from "preact";
import { render } from "preact-render-to-string";

import { api } from "../src/api";
import { legacyToggleBlock, toggleLegacy, visibleLegacy } from "../src/legacyPlugins";
import type { LegacyPlugin } from "../src/types";
import { LegacyRow } from "../src/views/ModsView";
import { recordIpc } from "./ipc";
import { launcherFile } from "./source";

afterEach(() => clearMocks());

const plugin = (name: string, enabled = true, isDir = false): LegacyPlugin => ({ name, path: `/Plugins/${name}`, isDir, files: isDir ? 3 : 1, size: 2048, enabled });
const PLUGINS = [plugin("NAM", true, true), plugin("network.dat"), plugin("Old Props.dat", false)];
const names = (ps: LegacyPlugin[]) => ps.map((p) => p.name);

test("only the All and Legacy pills list legacy plugins, searched by name in any case", () => {
  assert.deepEqual(names(visibleLegacy(PLUGINS, "all", "")), ["NAM", "network.dat", "Old Props.dat"]);
  assert.deepEqual(names(visibleLegacy(PLUGINS, "legacy", "  props ")), ["Old Props.dat"]);
  assert.deepEqual(names(visibleLegacy(PLUGINS, "legacy", "nam")), ["NAM"]);
  for (const filter of ["enabled", "attention", "native", "wasm", "content"] as const) {
    assert.deepEqual(visibleLegacy(PLUGINS, filter, ""), [], filter);
  }
});

test("a switch moves the plugin with the profile shown, and nothing is sent while the game runs or a move is under way", async () => {
  const seen = recordIpc({ set_legacy_plugin_enabled: { mods: [], legacyPlugins: [] } });
  const move = (name: string, on: boolean) => api.setLegacyPluginEnabled(name, on, "enhanced");
  assert.equal(legacyToggleBlock(true, false), "gameRunning");
  assert.equal(legacyToggleBlock(false, true), "busy");
  assert.equal(legacyToggleBlock(false, false), null);
  assert.equal(await toggleLegacy(PLUGINS[1], false, { gameRunning: true, busy: false }, move), null);
  assert.equal(await toggleLegacy(PLUGINS[1], false, { gameRunning: false, busy: true }, move), null);
  assert.deepEqual(seen, [], "nothing reaches the backend");
  assert.deepEqual(await toggleLegacy(PLUGINS[2], true, { gameRunning: false, busy: false }, move), { mods: [], legacyPlugins: [] }, "the backend's new list comes back");
  assert.deepEqual(seen, [{ cmd: "set_legacy_plugin_enabled", args: { name: "Old Props.dat", enabled: true, profile: "enhanced" } }]);
});

const row = (p: LegacyPlugin, gameRunning: boolean, busy = false) =>
  render(h(LegacyRow, { plugin: p, busy, gameRunning, onEnabled: () => {}, onReveal: () => {} }));

/** The switch is disabled: a bare `disabled` (Preact) or `disabled=""`. */
const DISABLED = /role="switch"[^>]*\sdisabled(?:="")?[\s>]/;

test("each row carries the Legacy Plugin badge, and its switch is off while the game runs", () => {
  const idle = row(PLUGINS[0], false);
  assert.match(idle, /data-legacy-badge[^>]*>Legacy Plugin</);
  assert.match(idle, /role="switch" aria-checked="true"/);
  assert.doesNotMatch(idle, DISABLED, "a stopped game leaves the switch on");
  const playing = row(PLUGINS[0], true);
  assert.match(playing, DISABLED);
  assert.match(playing, /title="Quit the game first"/, "the row says why");
  assert.match(row(PLUGINS[1], false, true), DISABLED, "busy while its move runs");
  assert.match(row(PLUGINS[2], false), /Off, kept in PluginsDisabled/);
});

test("the Mods page lists and moves legacy plugins through these functions", () => {
  const src = launcherFile("src/views/ModsView.tsx");
  assert.match(src, /visibleLegacy\(mods\?\.legacyPlugins \?\? \[\], filter, q\)/);
  assert.match(src, /toggleLegacy\(p, on, \{ gameRunning: game\.running, busy: pending !== null \}/);
  assert.match(src, /gameRunning=\{game\.running\}/);
});
