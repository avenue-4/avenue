// The launcher's shared state and actions, provided by App.tsx to every view.

import { createContext } from "preact";
import { useContext } from "preact/hooks";

import type { EngineJob, EngineNotice, EngineSetup } from "./engineSetup";
import type { Lang } from "./i18n";
import type {
  ConsentKind,
  Environment,
  ErrorReportsStatus,
  FolderKind,
  GameState,
  InstallLink,
  LauncherConfig,
  LogLine,
  ModList,
  StartupUpdateSummary,
  UpdateSettings,
  ViewId,
} from "./types";

export interface Launcher {
  env: Environment | null;
  config: LauncherConfig;
  /** The mods of `modsProfile` (the Mods page's "Mods for" menu). */
  mods: ModList | null;
  /** The profile whose mods the Mods page shows and changes; the active one until the player picks another. */
  modsProfile: string;
  /** Shows that profile's mods, and opens the Mods page when `open` is set. */
  editModsOf: (profileId: string, open?: boolean) => void;
  game: GameState;
  logs: LogLine[];
  view: ViewId;
  navigate: (v: ViewId) => void;
  /** Applies `mutate` to a copy of the config, saves it and refreshes what depends on it. */
  updateConfig: (mutate: (c: LauncherConfig) => void) => Promise<void>;
  setMods: (list: ModList) => void;
  refreshMods: () => Promise<void>;
  /** Reads the environment again and returns it (`null` when it could not be read). */
  refreshEnv: () => Promise<Environment | null>;
  launch: (profileId?: string) => Promise<void>;
  stop: () => Promise<void>;
  openFolder: (kind: FolderKind) => Promise<void>;
  clearLogs: () => void;
  /** The two error report consents and the reports sent so far (`error_reports_status`). */
  reports: ErrorReportsStatus | null;
  /** The player's explicit choice; the only way a consent changes. */
  setReportConsent: (kind: ConsentKind | "both", granted: boolean) => Promise<void>;
  /** "Delete my data". */
  deleteReportData: () => Promise<void>;
  /** Switches the window's language (or follows the system's) and saves it in the config (`language`). */
  chooseLanguage: (lang: Lang | "system") => void;
  /** An `avenue://install/<slug>/<version>` link the launcher was started with, until Discover has asked about it. */
  installLink: InstallLink | null;
  clearInstallLink: () => void;
  /** The last update check (at start or "Check for updates now"); null until one answered. */
  updates: StartupUpdateSummary | null;
  /** Checks the engine, the launcher and the mods; opens the update dialog when something waits for the player.
   *  `manual`: the player asked, so "up to date" and a failed check are said out loud. */
  checkUpdates: (manual?: boolean) => Promise<StartupUpdateSummary | null>;
  /** Saves the update preferences (`set_update_preferences`); the window's config follows. */
  setUpdatePrefs: (mutate: (u: UpdateSettings) => void) => Promise<void>;
  /** The update preferences a pin, a skip or a rollback returned. */
  applyUpdatePrefs: (u: UpdateSettings) => void;
  /** The engine install or update running now (or how the last one failed): the first install when no engine is
   *  found, an automatic update at start. Shown on the Play page; Play waits for it. */
  engineSetup: EngineSetup;
  /** What `engineSetup` is about. */
  engineJob: EngineJob;
  /** Retries the last engine job (the first install, or the update); a second call while one runs joins it. */
  installEngine: () => Promise<void>;
  /** "The engine was updated to vX": shown on the Play page until the player closes it. */
  engineNotice: EngineNotice | null;
  dismissEngineNotice: () => void;
}

export const LauncherCtx = createContext<Launcher | null>(null);

export function useLauncher(): Launcher {
  const l = useContext(LauncherCtx);
  if (!l) throw new Error("useLauncher outside <App>");
  return l;
}

export function uptime(startedAt: number | null, now: number): string {
  if (!startedAt) return "–";
  const s = Math.max(0, Math.floor((now - startedAt) / 1000));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const sec = s % 60;
  return h ? `${h}:${String(m).padStart(2, "0")}:${String(sec).padStart(2, "0")}` : `${m}:${String(sec).padStart(2, "0")}`;
}

export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`;
  return `${(n / 1024 / 1024).toFixed(1)} MB`;
}

export function formatCount(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
  if (n >= 10_000) return `${Math.round(n / 1000)}k`;
  if (n >= 1000) return `${(n / 1000).toFixed(1)}k`;
  return String(n);
}
