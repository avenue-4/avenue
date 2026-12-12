// The first-run engine install, apart from its drawing: a launcher with no engine downloads one at start
// (`install_engine`), shows how far it is, and on a failure says why with a Retry; Play stays off until it is there.

import type { EngineInstallProgress, Environment } from "./types";

/** Where the first-run install is. `idle`: nothing to do (an engine is there, or the install has not started). */
export type EngineSetup =
  | { phase: "idle" }
  /** Asking for the newest release before the download starts. */
  | { phase: "checking" }
  | { phase: "downloading"; received: number; total: number }
  /** Checking the archive's signature and putting it in place. */
  | { phase: "installing" }
  | { phase: "failed"; error: string }
  /** No engine, and this build cannot download one (updates are not set up): only a path in Settings helps. */
  | { phase: "unavailable" };

export const IDLE_SETUP: EngineSetup = { phase: "idle" };

/** No engine program was found (none installed, configured, bundled or built). `null` env: not read yet. */
export const engineMissing = (env: Pick<Environment, "binary"> | null): boolean => env !== null && !env.binary.path;

/** The state after an `avenue://engine-install` event. An event that arrives after the install ended (failed, or
 *  done and back to idle) changes nothing, and the download bar never goes back. (The bundled engine is copied
 *  first, `installing`; a download may follow when the bundle has none.) */
export function onProgress(s: EngineSetup, p: EngineInstallProgress): EngineSetup {
  if (!setupBusy(s)) return s;
  if (p.phase === "installing") return { phase: "installing" };
  const total = Math.max(0, p.total ?? 0);
  const received = Math.min(Math.max(0, p.received ?? 0), total || Infinity);
  if (s.phase === "downloading" && received < s.received) return s;
  return { phase: "downloading", received, total };
}

/** How far the install is, 0 to 1, or `null` when it cannot be told (the bar then pulses). */
export function setupProgress(s: EngineSetup): number | null {
  if (s.phase === "downloading") return s.total > 0 ? Math.min(1, s.received / s.total) : null;
  if (s.phase === "installing") return 1;
  return null;
}

/** The install is running (Retry and a second start are off). */
export const setupBusy = (s: EngineSetup): boolean => s.phase === "checking" || s.phase === "downloading" || s.phase === "installing";

/** Which engine job the setup state is about: the first install (no engine found) or an update of the engine
 *  there (Play waits for it; a failure leaves the old engine playable). */
export type EngineJob = "install" | "update";

/** Why Play is off: the engine being installed or updated, the game data, then a missing engine; `null` when it
 *  may start. */
export type PlayBlock = "noGameData" | "engineInstalling" | "engineUpdating" | "engineFailed" | "noEngine";

export function playBlockReason(env: Pick<Environment, "binary" | "gameData"> | null, setup: EngineSetup): PlayBlock | null {
  if (setupBusy(setup)) return engineMissing(env) ? "engineInstalling" : "engineUpdating";
  if (engineMissing(env)) return setup.phase === "failed" ? "engineFailed" : "noEngine";
  if (!(env?.gameData.valid ?? false)) return "noGameData";
  return env?.binary.path ? null : "noEngine";
}

/** The "the engine was updated" notice: the version and its release notes, kept until the player closes it. */
export interface EngineNotice {
  version: string;
  notes: string;
}

const NOTICE_KEY = "avenue-engine-updated";

/** The notice waiting from an earlier update (this run's or a run before), if any. */
export function loadNotice(store: Pick<Storage, "getItem"> | null = globalThis.localStorage ?? null): EngineNotice | null {
  try {
    const v = JSON.parse(store?.getItem(NOTICE_KEY) ?? "null") as EngineNotice | null;
    return v && typeof v.version === "string" ? { version: v.version, notes: typeof v.notes === "string" ? v.notes : "" } : null;
  } catch {
    return null;
  }
}

/** Keeps `notice` for the next time the Play page shows, or forgets it (`null`, the player closed it). */
export function saveNotice(notice: EngineNotice | null, store: Pick<Storage, "setItem" | "removeItem"> | null = globalThis.localStorage ?? null): void {
  try {
    if (notice) store?.setItem(NOTICE_KEY, JSON.stringify(notice));
    else store?.removeItem(NOTICE_KEY);
  } catch {
    /* a full or missing storage only loses the notice */
  }
}

/** The i18n key for where the engine was found (`launch::binary_candidates`); `null` for an origin this window
 *  does not know (it is then shown as the backend wrote it). */
export function engineSourceKey(source: string | null | undefined) {
  switch (source) {
    case "configured":
      return "engine_source.configured" as const;
    case "updated":
      return "engine_source.updated" as const;
    case "bundled":
      return "engine_source.bundled" as const;
    case "release build":
      return "engine_source.release_build" as const;
    case "debug build":
      return "engine_source.debug_build" as const;
    default:
      return null;
  }
}
