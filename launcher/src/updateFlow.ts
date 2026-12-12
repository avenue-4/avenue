// The startup update dialog's choices, apart from its drawing: which items start on, when "Update now" may run,
// and what it sends. Items that change what the game or a mod may do start off, so the player turns each one on
// to agree to it; nothing installs while the game runs (the backend refuses too, this keeps the request unsent).

import type { AppliedUpdates, ModUpdate, StartupUpdateSummary, UpdateSelection, UpdateSettings } from "./types";

/** What the dialog will install. */
export interface UpdatePick {
  engine: boolean;
  launcher: boolean;
  mods: Set<string>;
}

/** Why "Update now" cannot run: the game is running, or nothing is picked. */
export type ApplyBlock = "gameRunning" | "nothingSelected";

/** A mod update the player only has to say yes to (no new permissions, no breaking change). */
export const plainModUpdate = (m: ModUpdate) => m.reasons.every((r) => r.kind === "autoUpdateDisabled");

/** The items on when the dialog opens: an engine release that needs no confirmation and no newer launcher, the
 *  launcher's own release, and the mod updates that ask for nothing new. */
export function initialPick(summary: StartupUpdateSummary): UpdatePick {
  return {
    engine: !!summary.engineOffer && !summary.engineAutoInstall && !summary.engineBlocked && !summary.engineNeedsConfirm,
    launcher: !!summary.launcherOffer,
    mods: new Set(summary.modPlan.needsConfirmation.filter(plainModUpdate).map((m) => m.id)),
  };
}

/** Why "Update now" is held back, or `null` when it may run. */
export function applyBlock(pick: UpdatePick, gameRunning: boolean): ApplyBlock | null {
  if (gameRunning) return "gameRunning";
  const chosen = pick.engine || pick.launcher || pick.mods.size > 0;
  return chosen ? null : "nothingSelected";
}

/** The request of "Update now", with the mods in a stable order. */
export const toSelection = (pick: UpdatePick): UpdateSelection => ({ engine: pick.engine, launcher: pick.launcher, mods: [...pick.mods].sort() });

/** Sends the pick to `apply` unless [`applyBlock`] holds it back; `null` when nothing was sent. */
export async function applyPicked(
  pick: UpdatePick,
  gameRunning: boolean,
  apply: (s: UpdateSelection) => Promise<AppliedUpdates>,
): Promise<AppliedUpdates | null> {
  if (applyBlock(pick, gameRunning)) return null;
  return apply(toSelection(pick));
}

/** How many items of the last check wait for the player: the update pill's count. An engine release that
 *  installs on its own does not wait for anyone. */
export function pendingCount(summary: StartupUpdateSummary | null): number {
  return summary ? (summary.engineOffer && !summary.engineAutoInstall ? 1 : 0) + (summary.launcherOffer ? 1 : 0) + summary.modPlan.needsConfirmation.length : 0;
}

/** What the startup check asks of the window: install the engine release now (it may install on its own), ask
 *  first (a breaking release while automatic engine updates are on), and whether the update dialog opens on its
 *  own: only for a launcher release or mod updates. An engine release otherwise only shows in the pill. A check the
 *  player asked for (`manual`) opens the dialog for an engine release too. */
export function startupActions(s: StartupUpdateSummary, autoUpdateEngine: boolean, manual = false): { installEngine: boolean; confirmEngine: boolean; openDialog: boolean } {
  const installEngine = !!s.engineOffer && s.engineAutoInstall;
  const confirmEngine = !!s.engineOffer && !installEngine && autoUpdateEngine && s.engineNeedsConfirm && !s.engineBlocked;
  const others = !!s.launcherOffer || s.modPlan.needsConfirmation.length > 0;
  const engineWaits = !!s.engineOffer && !installEngine && !confirmEngine;
  return { installEngine, confirmEngine, openDialog: others || (manual && engineWaits) };
}

/** The summary once the engine release it offered is installed: nothing of the engine waits any more. */
export const engineDone = (s: StartupUpdateSummary, version: string): StartupUpdateSummary => ({
  ...s,
  engineOffer: null,
  engineAutoInstall: false,
  engineNeedsConfirm: false,
  engineBreakingReasons: [],
  engineBlocked: null,
  currentEngineVersion: version,
});

/** `skip_update_version` as `api.skipUpdateVersion` sends it. */
export type SkipVersion = (kind: "engine" | "launcher" | "mod", version: string, id?: string) => Promise<UpdateSettings>;

/** "Skip this version" for every item `summary` shows, one `skip` call each (the engine, the launcher, then each
 *  mod). Each item skipped is taken out of the summary, so the pill stops counting it; the preferences of the last
 *  call that succeeded are applied even when a later call fails (the backend saved those skips). Returns what still
 *  waits and the first error, if any. */
export async function skipShown(
  summary: StartupUpdateSummary,
  skip: SkipVersion,
  applyPrefs: (u: UpdateSettings) => void,
): Promise<{ summary: StartupUpdateSummary; error: unknown }> {
  let rest: StartupUpdateSummary = { ...summary, modPlan: { ...summary.modPlan, needsConfirmation: [...summary.modPlan.needsConfirmation] } };
  let last: UpdateSettings | null = null;
  let error: unknown = null;
  try {
    if (rest.engineOffer && !rest.engineAutoInstall) {
      last = await skip("engine", rest.engineOffer.version);
      rest = { ...rest, engineOffer: null, engineNeedsConfirm: false, engineBreakingReasons: [], engineBlocked: null };
    }
    if (rest.launcherOffer) {
      last = await skip("launcher", rest.launcherOffer.version);
      rest = { ...rest, launcherOffer: null };
    }
    for (const m of summary.modPlan.needsConfirmation) {
      last = await skip("mod", m.toVersion, m.id);
      rest = { ...rest, modPlan: { ...rest.modPlan, needsConfirmation: rest.modPlan.needsConfirmation.filter((u) => u.id !== m.id) } };
    }
  } catch (e) {
    error = e;
  } finally {
    if (last) applyPrefs(last);
  }
  return { summary: { ...rest, shouldShowModal: pendingCount(rest) > 0 }, error };
}
