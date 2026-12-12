// Behaviour: the startup update dialog starts with the plain items on (an engine release that needs no yes, the
// launcher's own release, mod updates that ask for nothing new) and the rest off; "Update now" sends exactly the
// picked items, one release after the other (0.0.1 -> 0.0.2 -> 0.0.3), and sends nothing while the game runs or
// when nothing is picked. The dialog itself goes through these functions.
// Why: an update swaps the engine folder and mod packages the running game holds open; a click that reached the
// backend mid-game failed half-way on Windows, and an item that adds permissions must never start on.

import "./setup";

import assert from "node:assert/strict";
import { afterEach, test } from "node:test";

import { clearMocks } from "@tauri-apps/api/mocks";

import { api } from "../src/api";
import type { ModUpdate, StartupUpdateSummary, UpdateSelection, UpdateSettings } from "../src/types";
import { applyBlock, applyPicked, engineDone, initialPick, pendingCount, skipShown, startupActions, toSelection, type UpdatePick } from "../src/updateFlow";
import { recordIpc } from "./ipc";
import { launcherFile } from "./source";

afterEach(() => clearMocks());

function summary(from: string | null, to: string | null, extra: Partial<StartupUpdateSummary> = {}): StartupUpdateSummary {
  return {
    currentEngineVersion: from,
    engineOffer: to ? { version: to, notes: "", size: 1, modApiLine: "1.0", minLauncherVersion: null, breakingChanges: [], requiredCapabilities: [] } : null,
    engineNeedsConfirm: false,
    engineBreakingReasons: [],
    engineBlocked: null,
    launcherOffer: null,
    modPlan: { autoEligible: [], needsConfirmation: [], skipped: [] },
    autoAppliedMods: [],
    autoAppliedEngine: null,
    autoAppliedLauncher: null,
    failures: [],
    shouldShowModal: true,
    canRollbackEngine: false,
    previousEngineVersion: null,
    engineMissing: false,
    engineAutoInstall: false,
    ...extra,
  };
}

function modUpdate(id: string, reasons: ModUpdate["reasons"]): ModUpdate {
  return { id, slug: id, name: id, summary: "", fromVersion: "1.0.0", toVersion: "1.1.0", sha256: "ab".repeat(32), sizeBytes: 1, verified: true, kind: "content", apiFrom: "1.0", apiTo: "1.0", capabilities: [], addedCapabilities: [], reasons };
}

/** The backend of `apply_selected_updates`: installs the engine release it is asked for, records every request. */
function backend(installs: string[]) {
  let next = 0;
  return recordIpc({
    apply_selected_updates: (args: unknown) => {
      const s = (args as { selection: UpdateSelection }).selection;
      return { engine: s.engine ? { version: installs[next++], removed: [] } : null, launcher: null, mods: [], failures: [], list: null };
    },
  });
}

test("0.0.1 updates to 0.0.2, then to 0.0.3, each with exactly the picked items", async () => {
  const seen = backend(["0.0.2", "0.0.3"]);
  const first = initialPick(summary("0.0.1", "0.0.2"));
  assert.deepEqual(toSelection(first), { engine: true, launcher: false, mods: [] }, "a plain engine release starts on");
  assert.equal(applyBlock(first, false), null);
  const r1 = await applyPicked(first, false, api.applySelectedUpdates);
  assert.equal(r1?.engine?.version, "0.0.2");

  const second = initialPick(summary("0.0.2", "0.0.3"));
  const r2 = await applyPicked(second, false, api.applySelectedUpdates);
  assert.equal(r2?.engine?.version, "0.0.3");
  assert.deepEqual(
    seen.map((c) => [c.cmd, (c.args as { selection: UpdateSelection }).selection]),
    [
      ["apply_selected_updates", { engine: true, launcher: false, mods: [] }],
      ["apply_selected_updates", { engine: true, launcher: false, mods: [] }],
    ],
  );
});

test("nothing is sent while the game runs, and the same pick installs once it has quit", async () => {
  const seen = backend(["0.0.2"]);
  const pick = initialPick(summary("0.0.1", "0.0.2"));
  assert.equal(applyBlock(pick, true), "gameRunning", "the button says why it is off");
  assert.equal(await applyPicked(pick, true, api.applySelectedUpdates), null);
  assert.deepEqual(seen, [], "the request never leaves the window");
  assert.equal((await applyPicked(pick, false, api.applySelectedUpdates))?.engine?.version, "0.0.2");
  assert.equal(seen.length, 1);
});

test("an empty pick sends nothing", async () => {
  const seen = backend([]);
  const none: UpdatePick = { engine: false, launcher: false, mods: new Set() };
  assert.equal(applyBlock(none, false), "nothingSelected");
  assert.equal(await applyPicked(none, false, api.applySelectedUpdates), null);
  assert.deepEqual(seen, []);
});

test("only plain items start on: no release that needs a yes, a newer launcher, or new permissions", () => {
  const plain = modUpdate("roads", [{ kind: "autoUpdateDisabled" }]);
  const asks = modUpdate("lens", [{ kind: "autoUpdateDisabled" }, { kind: "newCapabilities", capabilities: ["network"] }]);
  const native = modUpdate("fast", [{ kind: "nativeMod" }]);
  const s = summary("0.0.1", "0.0.2", {
    engineNeedsConfirm: true,
    launcherOffer: { version: "0.0.9", currentVersion: "0.0.8", notes: "" },
    modPlan: { autoEligible: [], needsConfirmation: [asks, plain, native], skipped: [] },
  });
  assert.deepEqual(toSelection(initialPick(s)), { engine: false, launcher: true, mods: ["roads"] });
  const blocked = summary("0.0.1", "0.0.2", { engineBlocked: "update the launcher first" });
  assert.equal(initialPick(blocked).engine, false);
  assert.equal(initialPick(summary("0.0.3", null)).engine, false, "no offer, nothing on");
});

test("the dialog starts from initialPick and installs only through applyPicked", () => {
  const src = launcherFile("src/components/UpdateModal.tsx");
  assert.match(src, /useState\(\(\) => initialPick\(summary\)\)/);
  assert.match(src, /applyPicked\(pick, game\.running, api\.applySelectedUpdates\)/);
  assert.match(src, /applyBlock\(pick, game\.running\)/);
  assert.doesNotMatch(src, /api\.applySelectedUpdates\(/, "no direct call that skips the guard");
});

// Behaviour: "Skip this version" (or "don't show again" and close) takes the skipped items out of the last check, so
// the update pill counts none of them and does not reopen the dialog with them; when one skip fails, the items
// skipped before it are still taken out and the preferences the backend saved for them are applied.
// Why: the dialog only saved the skips: the pill kept counting the skipped versions and a click reopened the same
// dialog; and a failure half-way left the earlier skips saved in the backend while Settings showed the old prefs.
const PREFS: UpdateSettings = { keepTwoEngines: true, autoUpdateMods: false, autoUpdateModsVerifiedOnly: true, autoUpdateEngine: false, autoUpdateLauncher: false, pinnedMods: [] };
const shown = () =>
  summary("0.1.0", "0.2.0", {
    launcherOffer: { version: "0.3.0", currentVersion: "0.2.0", notes: "" },
    modPlan: { autoEligible: [], needsConfirmation: [modUpdate("roads", [{ kind: "autoUpdateDisabled" }])], skipped: [] },
  });

test("skipping clears the pending pill", async () => {
  const seen = recordIpc({ skip_update_version: (a: unknown) => ({ ...PREFS, skippedEngineVersion: (a as { version: string }).version }) });
  const applied: UpdateSettings[] = [];
  assert.equal(pendingCount(shown()), 3);
  const r = await skipShown(shown(), api.skipUpdateVersion, (u) => applied.push(u));
  assert.equal(r.error, null);
  assert.equal(pendingCount(r.summary), 0, "nothing skipped is counted");
  assert.equal(r.summary.shouldShowModal, false);
  assert.deepEqual(seen.map((c) => (c.args as { kind: string }).kind), ["engine", "launcher", "mod"]);
  assert.equal(applied.length, 1, "the prefs the backend saved are applied once");
  assert.match(launcherFile("src/App.tsx"), /const pendingUpdates = pendingCount\(updates\);/);
});

test("a failed skip still applies the prefs saved before it", async () => {
  let calls = 0;
  recordIpc({
    skip_update_version: () => {
      calls++;
      if (calls === 2) throw "disk full";
      return { ...PREFS, skippedEngineVersion: "0.2.0" };
    },
  });
  const applied: UpdateSettings[] = [];
  const r = await skipShown(shown(), api.skipUpdateVersion, (u) => applied.push(u));
  assert.equal(r.error, "disk full");
  assert.deepEqual(applied, [{ ...PREFS, skippedEngineVersion: "0.2.0" }], "the engine's skip was saved: its prefs are applied");
  assert.equal(r.summary.engineOffer, null, "the skipped engine is no longer pending");
  assert.equal(pendingCount(r.summary), 2, "the launcher and the mod still wait");
});

// Behaviour: at start a plain engine release installs on its own (no dialog, no pill), a breaking one is asked about
// first while automatic engine updates are on, and with them off the release only shows in the pill; the update
// dialog opens on its own only for the launcher or mods. Asked by hand, an engine release that waits opens it too.
// Why: the owner found the dialog's list of checks too much for an engine update that needs nothing from them.
test("the startup check's engine release installs, asks or waits in the pill; the dialog is for the rest", () => {
  const plain = summary("0.0.1", "0.0.2", { engineAutoInstall: true });
  assert.deepEqual(startupActions(plain, true), { installEngine: true, confirmEngine: false, openDialog: false });
  assert.equal(pendingCount(plain), 0, "nothing waits for the player");
  assert.equal(initialPick(plain).engine, false, "the dialog never installs it a second time");

  const breaking = summary("0.0.1", "1.0.0", { engineNeedsConfirm: true, engineBreakingReasons: [{ kind: "breakingChange", text: "New saves" }] });
  assert.deepEqual(startupActions(breaking, true), { installEngine: false, confirmEngine: true, openDialog: false });
  assert.deepEqual(startupActions(breaking, false), { installEngine: false, confirmEngine: false, openDialog: false }, "auto off: the pill only");
  assert.equal(pendingCount(breaking), 1);

  const off = summary("0.0.1", "0.0.2");
  assert.deepEqual(startupActions(off, false), { installEngine: false, confirmEngine: false, openDialog: false });
  assert.deepEqual(startupActions(off, false, true), { installEngine: false, confirmEngine: false, openDialog: true }, "asked by hand");

  const mods = summary("0.0.1", null, { launcherOffer: { version: "0.0.2", currentVersion: "0.0.1", notes: "" } });
  assert.equal(startupActions(mods, true).openDialog, true);

  const done = engineDone(plain, "0.0.2");
  assert.equal(done.engineOffer, null);
  assert.equal(done.currentEngineVersion, "0.0.2");
  assert.equal(pendingCount(done), 0);
});
