// The launcher shell (left rail + page): loads the config, environment and mods, listens to the engine's log and state events,
// owns the keyboard shortcuts (⌘1–6 pages, ⌘K search, ⌘↵ launch) and renders the current view. Until the config has
// a `language`, it shows the language picker instead, before the error reports question.

import { cx } from "@avenue/ui";
import { useCallback, useEffect, useMemo, useRef, useState } from "preact/hooks";

import { api, errText, isNative } from "./api";
import { ErrorBoundary, RenderFailed } from "./components/ErrorBoundary";
import { ErrorReportsDialog } from "./components/ErrorReports";
import { LanguagePicker } from "./components/LanguagePicker";
import { Sidebar, VIEWS } from "./components/Sidebar";
import { ConfirmDialog, useToast } from "./components/ui";
import { UpdateModal, engineBreakText } from "./components/UpdateModal";
import { IDLE_SETUP, engineMissing, loadNotice, onProgress, saveNotice, setupBusy, type EngineJob, type EngineNotice, type EngineSetup } from "./engineSetup";
import { detectLanguage, matchLanguage, useT, type Lang } from "./i18n";
import { canLaunchFromShortcut, modalOpen, oneAtATime } from "./launchGuard";
import { LauncherCtx, type Launcher } from "./state";
import { engineDone, pendingCount, startupActions } from "./updateFlow";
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
import { ConsoleView } from "./views/ConsoleView";
import { DataProfilesView } from "./views/DataProfilesView";
import { DiscoverView } from "./views/DiscoverView";
import { ModsView } from "./views/ModsView";
import { PlayView } from "./views/PlayView";
import { SettingsView } from "./views/SettingsView";

const IDLE: GameState = { running: false, pid: null, exitCode: null, profileId: null, startedAt: null, command: null };
const MAX_LOG_LINES = 5000;

/** The language a config asks for: a fixed one, the system's, or null (not chosen yet). */
const languageOf = (code: string | null | undefined): Lang | null => (code === "system" ? detectLanguage() : matchLanguage(code));

export default function App() {
  const toast = useToast();
  const i18n = useT();
  const { t, setLang } = i18n;
  // Callbacks read the language through a ref: a language change must not re-run the boot effect.
  const tr = useRef(i18n);
  tr.current = i18n;
  const [config, setConfig] = useState<LauncherConfig | null>(null);
  const [env, setEnv] = useState<Environment | null>(null);
  const [mods, setMods] = useState<ModList | null>(null);
  const [game, setGame] = useState<GameState>(IDLE);
  const [logs, setLogs] = useState<LogLine[]>([]);
  const [view, setView] = useState<ViewId>("play");
  const [installLink, setInstallLink] = useState<InstallLink | null>(null);
  const [bootError, setBootError] = useState<string | null>(null);
  const [reports, setReports] = useState<ErrorReportsStatus | null>(null);
  // Closing the consent dialog answers nothing: it stays closed for this run and comes back at the next start.
  const [consentDismissed, setConsentDismissed] = useState(false);
  const [updates, setUpdates] = useState<StartupUpdateSummary | null>(null);
  const [updateDialog, setUpdateDialog] = useState(false);
  const [engineSetup, setEngineSetup] = useState<EngineSetup>(IDLE_SETUP);
  const [engineJob, setEngineJob] = useState<EngineJob>("install");
  const [engineNotice, setEngineNotice] = useState<EngineNotice | null>(() => loadNotice());
  // A breaking engine release, asked about before it installs (automatic engine updates on).
  const [engineConfirm, setEngineConfirm] = useState<StartupUpdateSummary | null>(null);
  const engineRun = useRef<(job: EngineJob) => Promise<void>>(async () => {});
  const configRef = useRef<LauncherConfig | null>(null);
  configRef.current = config;
  // The Mods page's profile: follows the active one until the player picks another there.
  const [modsProfilePick, setModsProfilePick] = useState<string | null>(null);
  const modsProfile = config?.profiles.some((p) => p.id === modsProfilePick) ? modsProfilePick! : (config?.activeProfile ?? "");
  const modsProfileRef = useRef(modsProfile);
  modsProfileRef.current = modsProfile;

  /** Reads the environment again; also returns it (`null` when it could not be read). */
  const refreshEnv = useCallback(async (): Promise<Environment | null> => {
    try {
      const e = await api.detectEnvironment();
      setEnv(e);
      return e;
    } catch (e) {
      toast("bad", tr.current.t("app.env_failed"), errText(e));
      return null;
    }
  }, [toast]);

  const refreshMods = useCallback(async () => {
    try {
      setMods(await api.listMods(modsProfileRef.current || undefined));
    } catch (e) {
      toast("bad", tr.current.t("app.mods_failed"), errText(e));
    }
  }, [toast]);

  const refreshReports = useCallback(async () => {
    try {
      setReports(await api.errorReportsStatus());
    } catch {
      setReports(null);
    }
  }, []);

  const setReportConsent = useCallback(
    async (kind: ConsentKind | "both", granted: boolean) => {
      if (!reports) return;
      try {
        setReports(await api.setErrorReportsConsent(kind, granted, reports.noticeVersion));
        // The first-start dialog needs no toast: the dialog itself was the answer.
        if (kind !== "both") toast("info", granted ? tr.current.t("app.reports_on") : tr.current.t("app.reports_off"));
      } catch (e) {
        toast("bad", tr.current.t("app.choice_failed"), errText(e));
      }
    },
    [reports, toast],
  );

  const deleteReportData = useCallback(async () => {
    try {
      const { outcome, status } = await api.deleteErrorReportData();
      setReports(status);
      if (outcome.failedRemote > 0) toast("warn", tr.current.t("app.data_deleted_local"), tr.current.t("app.data_deleted_retry"));
      else toast("ok", tr.current.t("app.data_deleted"));
    } catch (e) {
      toast("bad", tr.current.t("app.data_delete_failed"), errText(e));
    }
  }, [toast]);

  /** The update preferences the backend holds, after a pin, a skip, a rollback or a save. */
  const applyUpdatePrefs = useCallback((u: UpdateSettings) => setConfig((c) => c && { ...c, updates: u }), []);

  const setUpdatePrefs = useCallback(
    async (mutate: (u: UpdateSettings) => void) => {
      const current = configRef.current?.updates;
      if (!current) return;
      const next = structuredClone(current);
      mutate(next);
      applyUpdatePrefs(next); // optimistic: the switch moves at once
      try {
        applyUpdatePrefs(await api.setUpdatePreferences(next));
      } catch (e) {
        applyUpdatePrefs(current);
        toast("bad", tr.current.t("app.settings_failed"), errText(e));
      }
    },
    [applyUpdatePrefs, toast],
  );

  // The update check (`check_all_updates`): at start quietly in the background, or when the player asks. An engine
  // release that may install on its own installs now, with its progress on the Play key; a breaking one is asked
  // about first; mods and the launcher open the update dialog, an engine release otherwise only shows in the pill.
  const checkUpdates = useCallback(
    async (manual = false) => {
      const { t, tn } = tr.current;
      let s: StartupUpdateSummary;
      try {
        s = await api.checkAllUpdates();
      } catch (e) {
        if (manual) toast("warn", t("app.update_check_failed"), errText(e));
        return null;
      }
      setUpdates(s);
      if (s.autoAppliedEngine) {
        void refreshEnv();
        toast("ok", t("app.engine_updated", { version: s.autoAppliedEngine }));
      }
      if (s.autoAppliedLauncher) toast("ok", t("app.launcher_updated", { version: s.autoAppliedLauncher }), t("app.launcher_updated_body"));
      if (s.autoAppliedMods.length) {
        void refreshMods();
        toast("ok", tn("app.mods_auto_updated", s.autoAppliedMods.length), s.autoAppliedMods.map((m) => `${m.name} ${m.fromVersion} → ${m.toVersion}`).join("\n"));
      }
      const next = startupActions(s, configRef.current?.updates.autoUpdateEngine ?? true, manual);
      if (next.installEngine) void engineRun.current("update");
      if (next.confirmEngine) setEngineConfirm(s);
      if (next.openDialog) setUpdateDialog(true);
      else if (manual && !next.installEngine && !next.confirmEngine) {
        if (s.failures.length) toast("warn", t("app.update_check_failed"), s.failures.map((f) => f.error).join("\n"));
        else if (!s.autoAppliedEngine && !s.autoAppliedLauncher && !s.autoAppliedMods.length) toast("ok", t("app.up_to_date"));
      }
      return s;
    },
    [refreshEnv, refreshMods, toast],
  );

  // The engine jobs, with their progress on the Play page: the first install (the bundled engine, else the newest
  // signed release online) and an update at start. A failure stays on the page with its error and a Retry; Play
  // waits for either. After an update, the Play page says what changed until the player closes the notice.
  const runEngine = useMemo(
    () =>
      oneAtATime(async (job: EngineJob) => {
        setEngineJob(job);
        setEngineSetup({ phase: "checking" });
        const off = await api.onEngineInstall((p) => setEngineSetup((s) => onProgress(s, p)));
        try {
          const done = await (job === "install" ? api.installEngine() : api.installEngineUpdate());
          await refreshEnv();
          setEngineSetup(IDLE_SETUP);
          setUpdates((s) => s && engineDone(s, done.version));
          if (job === "update") {
            const notice = { version: done.version, notes: done.notes ?? "" };
            saveNotice(notice);
            setEngineNotice(notice);
          } else toast("ok", tr.current.t("engine_setup.installed", { version: done.version }));
        } catch (e) {
          setEngineSetup({ phase: "failed", error: errText(e) });
        } finally {
          off();
        }
      }),
    [refreshEnv, toast],
  );
  engineRun.current = runEngine;
  const installEngine = useCallback(() => runEngine(engineJob), [runEngine, engineJob]);
  const dismissEngineNotice = useCallback(() => {
    saveNotice(null);
    setEngineNotice(null);
  }, []);

  // Boot: events first, so no line of an already-running engine is lost.
  useEffect(() => {
    let off: (() => void)[] = [];
    let cancelled = false;
    (async () => {
      const a = await api.onLog((l) => setLogs((xs) => (xs.length >= MAX_LOG_LINES ? [...xs.slice(-MAX_LOG_LINES + 1), l] : [...xs, l])));
      const b = await api.onState((s) => setGame(s));
      const c = await api.onReportSent((r) => {
        toast("ok", tr.current.t("app.report_sent"), r.summary);
        void refreshReports();
      });
      // The updated engine failed its first start: the launcher went back to the version that worked.
      const d = await api.onEngineRollback((r) => {
        toast("warn", tr.current.t("app.engine_rolled_back", { from: r.from, to: r.to }), tr.current.t("app.engine_rolled_back_body", { from: r.from }));
        void refreshEnv();
        void api.getUpdatePreferences().then(applyUpdatePrefs, () => {});
      });
      // A link opened while the launcher runs: Discover asks the player, as for one it was started with.
      const e = await api.onInstallLink(() => {
        void api.takePendingInstallLink().then(
          (link) => {
            if (!link) return;
            setInstallLink(link);
            setView("discover");
          },
          (err) => toast("bad", tr.current.t("discover.link_invalid"), errText(err)),
        );
      });
      off = [a, b, c, d, e];
      if (cancelled) return off.forEach((f) => f());
      try {
        const [cfg, st] = await Promise.all([api.getLauncherConfig(), api.gameState()]);
        const chosen = languageOf(cfg.language);
        if (chosen) setLang(chosen);
        setConfig(cfg);
        setGame(st);
        const [first] = await Promise.all([refreshEnv(), refreshMods(), refreshReports()]);
        // The website's "Install with launcher" link: Discover asks the player before anything is downloaded.
        const link = await api.takePendingInstallLink().catch((e) => {
          toast("bad", tr.current.t("discover.link_invalid"), errText(e));
          return null;
        });
        if (link) {
          setInstallLink(link);
          setView("discover");
        }
        // No engine yet (a fresh install): download it first, then check the rest, so the launcher's own update
        // does not hold the install turn while the engine waits.
        if (engineMissing(first)) {
          const info = await api.updatesInfo().catch(() => null);
          if (info?.engine.configured) void runEngine("install").finally(() => void checkUpdates());
          else {
            setEngineSetup({ phase: "unavailable" });
            void checkUpdates();
          }
        } else void checkUpdates();
      } catch (e) {
        setBootError(errText(e));
      }
    })();
    return () => {
      cancelled = true;
      off.forEach((f) => f());
    };
  }, [refreshEnv, refreshMods, refreshReports, toast, setLang, checkUpdates, applyUpdatePrefs, runEngine]);

  const updateConfig = useCallback(
    async (mutate: (c: LauncherConfig) => void) => {
      const current = configRef.current;
      if (!current) return;
      const next = structuredClone(current);
      mutate(next);
      setConfig(next); // optimistic: inputs stay responsive
      try {
        const saved = await api.saveLauncherConfig(next);
        setConfig(saved);
        await Promise.all([refreshEnv(), refreshMods()]);
      } catch (e) {
        setConfig(current);
        toast("bad", tr.current.t("app.settings_failed"), errText(e));
      }
    },
    [refreshEnv, refreshMods, toast],
  );

  // One launch at a time: a second Play before `launch_game` answers (a double-click, or the rail's and the Play
  // page's keys) joins the first instead of being refused as "already running".
  const launch = useMemo(
    () =>
      oneAtATime(async (profileId?: string) => {
        try {
          setGame(await api.launchGame(profileId));
          toast("ok", tr.current.t("app.starting"), tr.current.t("app.starting_body"));
        } catch (e) {
          toast("bad", tr.current.t("app.launch_failed"), errText(e));
        }
      }),
    [toast],
  );

  const stop = useCallback(async () => {
    try {
      await api.stopGame();
    } catch (e) {
      toast("bad", tr.current.t("app.stop_failed"), errText(e));
    }
  }, [toast]);

  const openFolder = useCallback(
    async (kind: FolderKind) => {
      try {
        await api.openFolder(kind);
      } catch (e) {
        toast("bad", tr.current.t("app.folder_failed"), errText(e));
      }
    },
    [toast],
  );

  // Away from the Mods page, the shared list is the active profile's again (Play and the rail read it).
  useEffect(() => {
    if (view !== "mods") setModsProfilePick(null);
  }, [view]);

  // Switching the Mods page's profile reloads its list.
  useEffect(() => {
    if (configRef.current) void refreshMods();
  }, [modsProfile, refreshMods]);

  const editModsOf = useCallback((profileId: string, open = false) => {
    setModsProfilePick(profileId);
    if (open) setView("mods");
  }, []);

  /** The language picker's, the rail switcher's and Settings' choice: shown at once, saved in the config. */
  const chooseLanguage = useCallback(
    (lang: Lang | "system") => {
      setLang(lang === "system" ? detectLanguage() : lang);
      void updateConfig((c) => {
        c.language = lang;
      });
    },
    [setLang, updateConfig],
  );

  // Shortcuts.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.metaKey || e.ctrlKey) || e.altKey) return;
      const hit = VIEWS.find((v) => v.key === e.key);
      if (hit) {
        e.preventDefault();
        setView(hit.id);
      } else if (e.key === "k" || e.key === "f") {
        const search = document.querySelector<HTMLInputElement>("[data-search]");
        if (search) {
          e.preventDefault();
          search.focus();
          search.select();
        }
      } else if (e.key === "Enter" && canLaunchFromShortcut({ running: game.running, env, modalOpen: modalOpen(), engineBusy: setupBusy(engineSetup) })) {
        e.preventDefault();
        void launch();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [game.running, env, launch, engineSetup]);

  const ctx = useMemo<Launcher | null>(
    () =>
      config && {
        env,
        config,
        mods,
        modsProfile,
        editModsOf,
        game,
        logs,
        view,
        navigate: setView,
        updateConfig,
        setMods,
        refreshMods,
        refreshEnv,
        launch,
        stop,
        openFolder,
        clearLogs: () => setLogs([]),
        reports,
        setReportConsent,
        deleteReportData,
        chooseLanguage,
        installLink,
        clearInstallLink: () => setInstallLink(null),
        updates,
        checkUpdates,
        setUpdatePrefs,
        applyUpdatePrefs,
        engineSetup,
        engineJob,
        installEngine,
        engineNotice,
        dismissEngineNotice,
      },
    [
      installLink,
      env,
      config,
      mods,
      modsProfile,
      editModsOf,
      game,
      logs,
      view,
      updateConfig,
      refreshMods,
      refreshEnv,
      launch,
      stop,
      openFolder,
      reports,
      setReportConsent,
      deleteReportData,
      chooseLanguage,
      updates,
      checkUpdates,
      setUpdatePrefs,
      applyUpdatePrefs,
      engineSetup,
      engineJob,
      installEngine,
      engineNotice,
      dismissEngineNotice,
    ],
  );

  if (bootError) {
    return (
      <div className="flex h-full items-center justify-center p-10">
        <div className="max-w-xl">
          <h1 className="text-[15px] font-semibold text-ink">{t("app.backend_down")}</h1>
          <pre className="mt-3 font-mono text-xs whitespace-pre-wrap text-bad" data-selectable>
            {bootError}
          </pre>
        </div>
      </div>
    );
  }
  if (!ctx) return <div className="h-full" data-tauri-drag-region />;
  // First open: the language comes first, before the shell and before the error reports question.
  if (!languageOf(config?.language)) return <LanguagePicker onChoose={chooseLanguage} />;

  // The error reports question comes first; the update dialog waits until it is answered or closed.
  const consentAsked = reports?.crash.state === "unanswered" && reports.launcher.state === "unanswered" && !consentDismissed;
  const Page = { play: PlayView, mods: ModsView, discover: DiscoverView, data: DataProfilesView, settings: SettingsView, console: ConsoleView }[view];
  const pendingUpdates = pendingCount(updates);

  return (
    <LauncherCtx.Provider value={ctx}>
      <div className="flex h-full">
        <div className="fixed inset-x-0 top-0 z-40 h-[38px]" data-tauri-drag-region />
        <Sidebar />
        <main className="relative min-w-0 flex-1 overflow-y-auto">
          {/* The website's city band (avenue-ui.css .page-band), edge to edge behind the page header, fading out. */}
          {view !== "console" && <div className="page-band tile-grid" aria-hidden />}
          <div key={view} className={cx("relative mx-auto animate-fade-in px-10 pb-14", view === "discover" ? "max-w-[1272px]" : "max-w-[940px]", view === "console" ? "pt-12" : "pt-14")}>
            <ErrorBoundary resetKey={view} fallback={(error, retry) => <RenderFailed error={error} retry={retry} />}>
              <Page />
            </ErrorBoundary>
          </div>
        </main>
      </div>
      {consentAsked ? (
        <ErrorReportsDialog example={reports!.example} onAnswer={(granted) => void setReportConsent("both", granted)} onDismiss={() => setConsentDismissed(true)} />
      ) : (
        updateDialog && updates && <UpdateModal summary={updates} onClose={() => setUpdateDialog(false)} onSkipped={setUpdates} />
      )}
      <ConfirmDialog
        open={!!engineConfirm?.engineOffer && !consentAsked}
        title={t("updates.breaking_title", { version: engineConfirm?.engineOffer?.version ?? "" })}
        body={
          <>
            <ul className="list-inside list-disc space-y-1 text-warn">
              {engineConfirm?.engineBreakingReasons.map((r, i) => (
                <li key={i}>{engineBreakText(r, i18n)}</li>
              ))}
            </ul>
            {engineConfirm?.engineOffer?.notes && <p className="mt-3 text-xs whitespace-pre-line text-ink-3" data-selectable>{engineConfirm.engineOffer.notes}</p>}
          </>
        }
        confirm={t("updates.breaking_confirm")}
        caution
        wide
        onClose={() => setEngineConfirm(null)}
        onConfirm={() => void runEngine("update")}
      />
      <div className="fixed right-4 bottom-3 z-50 flex flex-col items-end gap-2">
        {pendingUpdates > 0 && (
          <button
            onClick={() => setUpdateDialog(true)}
            className="flex items-center gap-1.5 rounded-full border border-warn/40 bg-warn/10 px-2.5 py-1 text-[11px] font-medium text-warn transition-colors hover:bg-warn/20 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-warn/50"
          >
            <span className="size-1.5 rounded-full bg-warn" aria-hidden />
            {t("upd.new_version_available")}
            <span className="ml-0.5 rounded-sm bg-warn/25 px-1.5 py-0.5 text-[9px] font-semibold tabular-nums">
              {pendingUpdates}
            </span>
          </button>
        )}
        {!isNative && (
          <div
            className="rounded-md border border-line bg-bg/90 px-2 py-1 text-[11px] text-ink-3"
            title={t("app.preview_title")}
          >
            {t("app.preview")}
          </div>
        )}
      </div>
    </LauncherCtx.Provider>
  );
}
