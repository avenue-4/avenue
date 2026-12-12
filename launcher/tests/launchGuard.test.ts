// Behaviour: Play pressed again before the first `launch_game` has answered starts the game once: the second press
// joins the first call and gets its answer. Once that call has settled, started or refused, the next Play invokes the
// command again. App's `launch`, which the Play page and the rail's Play key both call, goes through this guard.
// Why: the rail's Play key had no busy state, so a double-click invoked `launch_game` twice and the second answer,
// "Avenue is already running", showed "Could not launch Avenue" over a game that was starting.

import "./setup";

import assert from "node:assert/strict";
import { afterEach, test } from "node:test";

import { clearMocks } from "@tauri-apps/api/mocks";

import { api } from "../src/api";
import { canLaunchFromShortcut, oneAtATime, playBlocked } from "../src/launchGuard";
import type { GameState } from "../src/types";
import { recordIpc } from "./ipc";
import { launcherFile } from "./source";

afterEach(() => clearMocks());

const RUNNING: GameState = { running: true, pid: 42, exitCode: null, profileId: "enhanced", startedAt: 1, command: "avenue" };

test("a double-click on Play invokes launch_game once and both clicks get its answer", async () => {
  let answer!: () => void;
  const answered = new Promise<void>((r) => (answer = r));
  const seen = recordIpc({ launch_game: async () => (await answered, RUNNING) });
  const launch = oneAtATime((profileId?: string) => api.launchGame(profileId));
  const clicks = [launch("enhanced"), launch("enhanced"), launch()];
  answer();
  assert.deepEqual(await Promise.all(clicks), [RUNNING, RUNNING, RUNNING]);
  assert.deepEqual(seen, [{ cmd: "launch_game", args: { profileId: "enhanced" } }]);
});

test("after an answer, a start or a refusal, the next Play invokes launch_game again", async () => {
  let refuse = true;
  const seen = recordIpc({
    launch_game: () => {
      if (refuse) throw "No Avenue engine found.";
      return RUNNING;
    },
  });
  const launch = oneAtATime((profileId?: string) => api.launchGame(profileId));
  await assert.rejects(launch(), (e) => e === "No Avenue engine found.");
  refuse = false;
  assert.deepEqual(await launch(), RUNNING);
  assert.deepEqual(await launch(), RUNNING);
  assert.equal(seen.length, 3, "each settled call frees the guard");
});

test("a launch that throws before it awaits anything is a refusal and frees the guard", async () => {
  let calls = 0;
  const launch = oneAtATime((): Promise<number> => {
    calls++;
    if (calls === 1) throw new Error("no config yet");
    return Promise.resolve(calls);
  });
  await assert.rejects(launch(), /no config yet/);
  assert.equal(await launch(), 2);
});

test("App's launch, used by every Play key, goes through the guard", () => {
  const app = launcherFile("src/App.tsx");
  assert.match(app, /const launch = useMemo\(\s*\(\)\s*=>\s*oneAtATime\(/);
  assert.equal(app.match(/api\.launchGame\(/g)?.length, 1, "launch_game is invoked from one place");
});

// Behaviour: ⌘/Ctrl+Enter launches only when the Play key would: not while the game runs, not while the game data or
// the engine is missing (the Play page's "fix first"), and not while a modal dialog or drawer is open. App's
// shortcut and the Play page use the same rule.
// Why: the shortcut checked only that the game was not running, so with a broken game-data folder it showed
// "Could not launch Avenue" instead of the guided fix, and with a confirmation open (delete a profile, a
// permission dialog) it started the game behind the dialog.
const READY = { gameData: { valid: true }, binary: { path: "/bin/avenue" } };

test("the shortcut does not launch what the Play button would not", () => {
  assert.equal(canLaunchFromShortcut({ running: false, env: READY, modalOpen: false }), true);
  assert.equal(canLaunchFromShortcut({ running: true, env: READY, modalOpen: false }), false);
  assert.equal(canLaunchFromShortcut({ running: false, env: { gameData: { valid: false }, binary: { path: null } }, modalOpen: false }), false);
  assert.equal(canLaunchFromShortcut({ running: false, env: { ...READY, binary: { path: null } }, modalOpen: false }), false);
  assert.equal(canLaunchFromShortcut({ running: false, env: null, modalOpen: false }), false, "no environment read yet");
  assert.equal(canLaunchFromShortcut({ running: false, env: READY, modalOpen: true }), false, "a dialog is open");
  assert.equal(playBlocked(READY), false);
  assert.equal(playBlocked({ ...READY, gameData: { valid: false } }), true);
  assert.equal(canLaunchFromShortcut({ running: false, env: READY, modalOpen: false, engineBusy: true }), false, "the engine is updating");
  assert.match(launcherFile("src/App.tsx"), /canLaunchFromShortcut\(\{ running: game\.running, env, modalOpen: modalOpen\(\), engineBusy: setupBusy\(engineSetup\) \}\)/);
  assert.match(launcherFile("src/views/PlayView.tsx"), /const blocked = playBlocked\(env\) \|\| setupBusy\(engineSetup\);/);
});
