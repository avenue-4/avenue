// Settings: one category at a time, picked in the rail (general, updates, engine, data & privacy, about; then the
// game's display and audio), and under the game's categories the command line the active profile launches with, so every switch shows
// what it changes. The registry URL is fixed at build time (registry::BUILD_REGISTRY_URL), so it has no setting.

import { commandText } from "../platform";
import type { ComponentChildren } from "preact";
import { useCallback, useEffect, useState } from "preact/hooks";
import { ChevronRight, Minus, Monitor } from "../components/lucide";

import { api, errText, isNative } from "../api";
import { ReportContents, ReportExample } from "../components/ErrorReports";
import { Flag } from "../components/Flag";
import { engineBreakText } from "../components/UpdateModal";
import { Button, ConfirmDialog, FilterRail, IconButton, PageHeader, Row, Section, Segmented, Select, Status, Toggle, cx, railGroup, useToast } from "../components/ui";
import { LANGUAGES, detectLanguage, useT, type I18n, type Lang } from "../i18n";
import { engineSourceKey } from "../engineSetup";
import { useLauncher } from "../state";
import type { ConsentKind, ConsentStatus, EngineStatus, FpsHudMode, LaunchPreview, UpdateOffer, UpdatesInfo, WhilePlaying } from "../types";

const RESOLUTIONS: [number, number][] = [
  [1280, 800],
  [1440, 900],
  [1600, 900],
  [1920, 1080],
  [2560, 1440],
  [3840, 2160],
];
const FPS_CAPS = [0, 30, 60, 120, 144, 240];

const CATEGORIES = ["general", "display", "audio", "updates", "engine", "privacy", "about"] as const;
type Category = (typeof CATEGORIES)[number];
const CATEGORY_KEY = "avenue-settings-category";

function savedCategory(): Category {
  try {
    const c = localStorage.getItem(CATEGORY_KEY);
    return (CATEGORIES as readonly string[]).includes(c ?? "") ? (c as Category) : "general";
  } catch {
    return "general";
  }
}

export function SettingsView() {
  const { env } = useLauncher();
  const { t } = useT();
  const [cat, setCat] = useState<Category>(savedCategory);
  const pick = (c: Category) => {
    try {
      localStorage.setItem(CATEGORY_KEY, c);
    } catch {
      /* the choice lasts until the window closes */
    }
    setCat(c);
  };

  return (
    <>
      <PageHeader title={t("nav.settings")} subtitle={env?.configPath ? <span className="font-mono text-[11px] text-ink-3">{env.configPath}</span> : undefined} />
      <div className="flex gap-8">
        <FilterRail
          groups={[
            railGroup<Category>({
              title: t("settings.launcher"),
              value: cat,
              onChange: pick,
              items: [
                { value: "general", label: t("settings.general") },
                { value: "updates", label: t("settings.updates") },
                { value: "engine", label: t("settings.engine") },
                { value: "privacy", label: t("settings.privacy") },
                { value: "about", label: t("settings.about") },
              ],
            }),
            railGroup<Category>({
              title: t("settings.game"),
              value: cat,
              onChange: pick,
              items: [
                { value: "display", label: t("settings.display") },
                { value: "audio", label: t("settings.audio") },
              ],
            }),
          ]}
        />
        <div className="flex min-w-0 flex-1 flex-col gap-5">
          {cat === "general" && <GeneralSection />}
          {cat === "display" && <DisplaySection />}
          {cat === "audio" && <AudioSection />}
          {cat === "updates" && <UpdatesSection />}
          {cat === "engine" && <EngineSection />}
          {cat === "privacy" && <PrivacySection />}
          {cat === "about" && <AboutSection />}
          {(cat === "display" || cat === "audio" || cat === "engine") && <CommandPreview />}
        </div>
      </div>
    </>
  );
}

/** The profile's interface: the game's own panels by default, or an installed HUD theme. */
function InterfaceRow() {
  const { config, updateConfig, mods } = useLauncher();
  const { t } = useT();
  const profile = config.profiles.find((x) => x.id === config.activeProfile) ?? config.profiles[0];
  const themes = mods?.uiThemes ?? [];
  const known = profile.uiTheme === "classic" || themes.some((x) => x.id === profile.uiTheme);
  const options = [
    { value: "classic", label: t("settings.ui_classic") },
    ...themes.map((x) => ({ value: x.id, label: x.id === "default" ? t("settings.ui_default") : x.name })),
    ...(known ? [] : [{ value: profile.uiTheme, label: profile.uiTheme }]),
  ];
  return (
    <Row label={t("settings.ui")} flag="--ui-theme" hint={profile.modsEnabled ? t("settings.ui_hint") : t("settings.ui_vanilla")}>
      <Select
        className="w-56"
        value={profile.uiTheme || "classic"}
        disabled={!profile.modsEnabled}
        onChange={(v) =>
          updateConfig((c) => {
            const p = c.profiles.find((x) => x.id === c.activeProfile);
            if (p) p.uiTheme = v;
          })
        }
        options={options}
      />
    </Row>
  );
}

function DisplaySection() {
  const { config, updateConfig } = useLauncher();
  const { t } = useT();
  const d = config.display;
  const size = d.width && d.height ? `${d.width}x${d.height}` : null;
  const preset = !!size && RESOLUTIONS.some(([w, h]) => `${w}x${h}` === size);
  const [custom, setCustom] = useState(d.resolution === "custom" && !preset);
  const choice = d.resolution === "custom" ? (custom || !size ? "custom" : size) : d.resolution;
  const showBoxes = d.resolution === "custom" && (custom || !preset);
  const resHint =
    d.resolution === "auto"
      ? t("settings.res_auto_hint")
      : d.resolution === "saved"
        ? t("settings.res_saved_hint")
        : showBoxes
          ? t("settings.res_custom_hint")
          : t("settings.res_fixed_hint");

  return (
    <Section title={t("settings.display")} description={t("settings.display_desc")}>
      <Row label={t("settings.window_mode")} hint={t("settings.window_hint")}>
        <Segmented
          value={d.windowMode}
          onChange={(v) => updateConfig((c) => (c.display.windowMode = v))}
          options={[
            { value: "windowed", label: t("settings.windowed") },
            { value: "fullscreen", label: t("settings.fullscreen") },
          ]}
        />
      </Row>
      <Row label={t("settings.resolution")} flag="-r<W>x<H>x32" hint={resHint}>
        {showBoxes && (
          <>
            <NumberBox value={d.width} placeholder={t("settings.width")} onCommit={(w) => updateConfig((c) => (c.display.width = w))} />
            <span className="text-ink-3">×</span>
            <NumberBox value={d.height} placeholder={t("settings.height")} onCommit={(h) => updateConfig((c) => (c.display.height = h))} />
          </>
        )}
        <Select
          className="w-44"
          value={choice}
          onChange={(v) => {
            setCustom(v === "custom");
            updateConfig((c) => {
              if (v === "auto" || v === "saved") {
                c.display.resolution = v;
              } else if (v === "custom") {
                c.display.resolution = "custom";
              } else {
                const [w, h] = v.split("x").map(Number);
                c.display.resolution = "custom";
                c.display.width = w;
                c.display.height = h;
              }
            });
          }}
          options={[
            { value: "auto", label: t("settings.res_auto") },
            { value: "saved", label: t("settings.res_saved") },
            ...RESOLUTIONS.map(([w, h]) => ({ value: `${w}x${h}`, label: `${w} × ${h}` })),
            { value: "custom", label: t("settings.res_custom") },
          ]}
        />
      </Row>
      <Row
        label={t("settings.any_size")}
        flag="-CustomResolution:enabled"
        hint={d.resolution === "auto" ? t("settings.any_size_auto") : t("settings.any_size_hint")}
      >
        <Toggle checked={d.resolution === "auto" || d.customResolution} disabled={d.resolution === "auto"} onChange={(v) => updateConfig((c) => (c.display.customResolution = v))} />
      </Row>
      <InterfaceRow />
      <Row label={t("settings.vsync")} flag="AVENUE_VSYNC=1" hint={t("settings.vsync_hint")}>
        <Toggle checked={d.vsync} onChange={(v) => updateConfig((c) => (c.display.vsync = v))} />
      </Row>
      <Row label={t("settings.fps_cap")} flag="AVENUE_MAX_FPS" hint={t("settings.fps_hint")}>
        <Segmented
          value={String(FPS_CAPS.includes(d.maxFps) ? d.maxFps : 0)}
          onChange={(v) => updateConfig((c) => (c.display.maxFps = Number(v)))}
          options={FPS_CAPS.map((f) => ({ value: String(f), label: f === 0 ? t("common.off") : String(f) }))}
        />
      </Row>
      <Row label={t("settings.pacing")} flag="AVENUE_ORIGINAL_FPS_CAP=1" hint={t("settings.pacing_hint")}>
        <Toggle checked={d.originalFpsCap} onChange={(v) => updateConfig((c) => (c.display.originalFpsCap = v))} />
      </Row>
      <Row label={t("settings.fps_hud")} flag="AVENUE_FPS_HUD" hint={t("settings.fps_hud_hint")}>
        <Segmented<FpsHudMode>
          label={t("settings.fps_hud")}
          value={d.fpsHud ?? "off"}
          onChange={(v) => updateConfig((c) => (c.display.fpsHud = v))}
          options={[
            { value: "off", label: t("common.off") },
            { value: "fps", label: t("settings.fps_hud_fps") },
            { value: "fps_time", label: t("settings.fps_hud_time") },
            { value: "advanced", label: t("settings.fps_hud_advanced") },
          ]}
        />
      </Row>
    </Section>
  );
}

function AudioSection() {
  const { config, updateConfig } = useLauncher();
  const { t } = useT();
  const d = config.display;
  return (
    <Section title={t("settings.audio")}>
      <Row label={t("settings.mute")} flag="AVENUE_MUTE=1" hint={t("settings.mute_hint")}>
        <Toggle checked={d.mute} onChange={(v) => updateConfig((c) => (c.display.mute = v))} />
      </Row>
      <Row label={t("settings.skip_intro")} flag="-intro:off" hint={t("settings.skip_intro_hint")}>
        <Toggle checked={d.skipIntro} onChange={(v) => updateConfig((c) => (c.display.skipIntro = v))} />
      </Row>
    </Section>
  );
}

/** Language (System follows the computer, in sync with the rail's switcher) and what the launcher does while the
 *  game runs (it comes back when the game exits). */
function GeneralSection() {
  const { config, updateConfig, chooseLanguage } = useLauncher();
  const { t } = useT();
  const system = LANGUAGES.find((l) => l.code === detectLanguage()) ?? LANGUAGES[0];
  return (
    <Section title={t("settings.general")}>
      <Row label={t("lang.label")} hint={t("settings.language_hint")}>
        <Select<Lang | "system">
          className="w-60"
          value={(config.language as Lang | "system" | null) ?? "system"}
          ariaLabel={t("lang.label")}
          align="right"
          onChange={chooseLanguage}
          options={[
            {
              value: "system",
              label: (
                <>
                  <Monitor className="size-3.5 shrink-0 text-ink-3" />
                  <span>{t("settings.language_system")}</span>
                  <span className="truncate text-[11px] font-normal text-ink-3">{system.name}</span>
                </>
              ),
            },
            ...LANGUAGES.map((l) => ({
              value: l.code,
              label: (
                <>
                  <Flag code={l.flag} width={18} />
                  <span lang={l.code}>{l.name}</span>
                </>
              ),
            })),
          ]}
        />
      </Row>
      <Row label={t("settings.while_playing")} hint={t("settings.while_playing_hint")}>
        <Segmented<WhilePlaying>
          value={config.whilePlaying}
          label={t("settings.while_playing")}
          onChange={(v) => updateConfig((c) => (c.whilePlaying = v))}
          options={[
            { value: "keep", label: t("settings.keep_open") },
            { value: "minimize", label: t("settings.minimize") },
            { value: "hide", label: t("settings.hide") },
          ]}
        />
      </Row>
    </Section>
  );
}

type UpdateState =
  | { s: "idle" }
  | { s: "checking" }
  | { s: "current" }
  | { s: "available"; offer: UpdateOffer }
  | { s: "installing"; offer: UpdateOffer }
  | { s: "installed"; version: string }
  | { s: "failed"; error: string; offer?: UpdateOffer };

/** One updater (engine or launcher): check, then install the signed update the check found. */
function useUpdater(check: () => Promise<UpdateOffer | null>, install: (offer: UpdateOffer) => Promise<string>) {
  const [st, setSt] = useState<UpdateState>({ s: "idle" });
  const runCheck = useCallback(async () => {
    setSt({ s: "checking" });
    try {
      const offer = await check();
      setSt(offer ? { s: "available", offer } : { s: "current" });
    } catch (e) {
      setSt({ s: "failed", error: errText(e) });
    }
  }, [check]);
  const runInstall = async (offer: UpdateOffer) => {
    setSt({ s: "installing", offer });
    try {
      setSt({ s: "installed", version: await install(offer) });
    } catch (e) {
      setSt({ s: "failed", error: errText(e), offer });
    }
  };
  return { st, runCheck, runInstall };
}

const checkEngine = () => api.checkEngineUpdate();
const checkLauncher = () => api.checkLauncherUpdate();

/** Engine, launcher and mod updates. The engine and the launcher only install what their build's public key
 *  signed (the engine from a signed manifest, SHA-256 + ed25519, into a new versioned folder; the launcher through
 *  tauri-plugin-updater); mod updates only after the registry's SHA-256 checks. The switches are the update
 *  preferences (`set_update_preferences`), not part of the settings file the window saves. */
function UpdatesSection() {
  const { config, game, refreshEnv, setUpdatePrefs, applyUpdatePrefs, checkUpdates } = useLauncher();
  const i18n = useT();
  const { t } = i18n;
  const toast = useToast();
  const [info, setInfo] = useState<UpdatesInfo | null>(null);
  const [status, setStatus] = useState<EngineStatus | null>(null);
  const [checkingAll, setCheckingAll] = useState(false);
  const [confirmEngine, setConfirmEngine] = useState<UpdateOffer | null>(null);
  const [confirmRollback, setConfirmRollback] = useState(false);
  const refreshStatus = useCallback(() => void api.engineStatus().then(setStatus, () => setStatus(null)), []);
  const engine = useUpdater(checkEngine, async () => {
    const r = await api.installEngineUpdate();
    await refreshEnv();
    void api.updatesInfo().then(setInfo);
    refreshStatus();
    return r.version;
  });
  const launcher = useUpdater(checkLauncher, async (offer) => {
    await api.installLauncherUpdate(true);
    return offer.version;
  });
  const u = config.updates;
  const running = game.running ? t("updates.game_running") : null;

  useEffect(() => {
    refreshStatus();
    void api.updatesInfo().then((i) => {
      setInfo(i);
      if (i.engine.configured) void engine.runCheck();
      if (i.launcher.configured) void launcher.runCheck();
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const checkAll = async () => {
    setCheckingAll(true);
    try {
      await checkUpdates(true);
      refreshStatus();
    } finally {
      setCheckingAll(false);
    }
  };

  const rollback = async () => {
    try {
      const st = await api.rollbackEngineVersion();
      setStatus(st);
      await refreshEnv();
      void api.updatesInfo().then(setInfo);
      void api.getUpdatePreferences().then(applyUpdatePrefs, () => {});
      toast("ok", t("updates.rolled_back", { version: st.currentVersion ?? "" }));
    } catch (e) {
      toast("bad", t("updates.rollback_failed"), errText(e));
    }
  };

  return (
    <>
      <Section
        title={t("settings.updates")}
        description={t("updates.desc")}
        actions={
          <Button size="sm" variant="secondary" disabled={checkingAll} onClick={() => void checkAll()}>
            {checkingAll ? t("updates.checking") : t("updates.check_all")}
          </Button>
        }
      >
        <div className="grid grid-cols-2 gap-3 pt-1 pb-3">
          <UpdateCard
            title={t("updates.engine")}
            current={info?.engine.current ?? null}
            configured={info?.engine.configured ?? false}
            state={engine.st}
            onCheck={engine.runCheck}
            action={t("updates.update")}
            blocked={running}
            // A release with breaking changes is installed only after the player read them.
            onInstall={(o) => (o.breaking.length ? setConfirmEngine(o) : engine.runInstall(o))}
            footer={
              status?.canRollback && status.previousVersion ? (
                <div className="mt-2 flex items-center justify-between gap-2 text-xs text-ink-3">
                  <span>{t("updates.previous", { version: status.previousVersion })}</span>
                  <Button size="sm" variant="ghost" disabled={!!running} title={running ?? undefined} onClick={() => setConfirmRollback(true)}>
                    {t("updates.rollback", { version: status.previousVersion })}
                  </Button>
                </div>
              ) : null
            }
          />
          <UpdateCard
            title={t("updates.launcher")}
            current={info?.launcher.current ?? null}
            configured={info?.launcher.configured ?? false}
            state={launcher.st}
            onCheck={launcher.runCheck}
            action={t("updates.update_restart")}
            blocked={running}
            onInstall={(o) => launcher.runInstall(o)}
          />
        </div>
        <Row label={t("updates.auto_mods")} hint={t("updates.auto_mods_hint")}>
          <Toggle checked={u.autoUpdateMods} label={t("updates.auto_mods")} onChange={(v) => void setUpdatePrefs((p) => (p.autoUpdateMods = v))} />
        </Row>
        <Row label={t("updates.verified_only")} hint={t("updates.verified_only_hint")}>
          <Toggle
            checked={u.autoUpdateModsVerifiedOnly}
            disabled={!u.autoUpdateMods}
            label={t("updates.verified_only")}
            onChange={(v) => void setUpdatePrefs((p) => (p.autoUpdateModsVerifiedOnly = v))}
          />
        </Row>
        <Row label={t("updates.auto_engine")} hint={t("updates.auto_engine_hint")}>
          <Toggle checked={u.autoUpdateEngine} label={t("updates.auto_engine")} onChange={(v) => void setUpdatePrefs((p) => (p.autoUpdateEngine = v))} />
        </Row>
        <Row label={t("updates.auto_launcher")} hint={t("updates.auto_launcher_hint")}>
          <Toggle checked={u.autoUpdateLauncher} label={t("updates.auto_launcher")} onChange={(v) => void setUpdatePrefs((p) => (p.autoUpdateLauncher = v))} />
        </Row>
        <Row label={t("updates.keep_two")} hint={t("updates.keep_two_hint")}>
          <Toggle checked={u.keepTwoEngines} label={t("updates.keep_two")} onChange={(v) => void setUpdatePrefs((p) => (p.keepTwoEngines = v))} />
        </Row>
      </Section>
      <ConfirmDialog
        open={!!confirmEngine}
        title={t("updates.breaking_title", { version: confirmEngine?.version ?? "" })}
        body={
          <ul className="list-inside list-disc space-y-1 text-warn">
            {confirmEngine?.breaking.map((r, i) => (
              <li key={i}>{engineBreakText(r, i18n)}</li>
            ))}
          </ul>
        }
        confirm={t("updates.breaking_confirm")}
        caution
        wide
        onClose={() => setConfirmEngine(null)}
        onConfirm={() => confirmEngine && void engine.runInstall(confirmEngine)}
      />
      <ConfirmDialog
        open={confirmRollback}
        title={t("updates.rollback_title", { version: status?.previousVersion ?? "" })}
        body={t("updates.rollback_body", { version: status?.previousVersion ?? "", current: status?.currentVersion ?? "" })}
        confirm={t("updates.rollback", { version: status?.previousVersion ?? "" })}
        caution
        onClose={() => setConfirmRollback(false)}
        onConfirm={() => void rollback()}
      />
    </>
  );
}

function UpdateCard({
  title,
  current,
  configured,
  state: st,
  onCheck,
  onInstall,
  action,
  blocked,
  footer,
}: {
  title: string;
  current: string | null;
  configured: boolean;
  state: UpdateState;
  onCheck: () => void;
  onInstall: (offer: UpdateOffer) => void;
  action: string;
  blocked: string | null;
  footer?: ComponentChildren;
}) {
  const i18n = useT();
  const { t } = i18n;
  const offer = st.s === "available" || st.s === "installing" || (st.s === "failed" && st.offer) ? (st as { offer: UpdateOffer }).offer : null;
  const status = !configured ? (
    <Status tone="muted">{t("updates.not_set_up")}</Status>
  ) : st.s === "checking" ? (
    <Status tone="muted">{t("updates.checking")}</Status>
  ) : st.s === "current" ? (
    <Status tone="ok" dot>
      {t("updates.up_to_date")}
    </Status>
  ) : st.s === "available" ? (
    <Status tone="warn" dot>
      {t("updates.available", { version: st.offer.version })}
    </Status>
  ) : st.s === "installing" ? (
    <Status tone="muted">{t("updates.downloading")}</Status>
  ) : st.s === "installed" ? (
    <Status tone="ok" dot>
      {t("updates.installed", { version: st.version })}
    </Status>
  ) : st.s === "failed" ? (
    <Status tone="bad" title={st.error}>
      {t("updates.failed")}
    </Status>
  ) : (
    <Status tone="muted">{t("updates.not_checked")}</Status>
  );
  return (
    <div className="flex min-h-[148px] flex-col rounded-md border border-line bg-raised-2/40 p-4 transition-colors hover:border-line-2">
      <div className="flex items-baseline justify-between gap-2">
        <h3 className="text-[14px] font-semibold text-ink">{title}</h3>
        <span className="font-mono text-xs text-ink-2" data-selectable>
          {current ?? "–"}
        </span>
      </div>
      <div className="mt-1 text-xs">{status}</div>
      {offer?.notes && <p className="mt-2 line-clamp-2 text-xs text-ink-3">{offer.notes}</p>}
      {offer?.blocked && <p className="mt-2 text-xs font-medium text-bad">{offer.blocked}</p>}
      {offer && offer.breaking.length > 0 && (
        <ul className="mt-2 list-inside list-disc text-xs text-warn">
          {offer.breaking.map((r, i) => (
            <li key={i}>{engineBreakText(r, i18n)}</li>
          ))}
        </ul>
      )}
      {st.s === "failed" && (
        <p className="mt-2 line-clamp-2 text-xs break-words text-bad" data-selectable>
          {st.error}
        </p>
      )}
      <div className="mt-auto flex items-center gap-2 pt-4">
        <Button size="sm" variant="secondary" disabled={!configured || st.s === "checking" || st.s === "installing"} onClick={onCheck}>
          {t("updates.check")}
        </Button>
        {offer && (
          <Button size="sm" variant="primary" disabled={st.s === "installing" || !!blocked || !!offer.blocked} title={blocked ?? offer.blocked ?? undefined} onClick={() => onInstall(offer)}>
            {action}
          </Button>
        )}
      </div>
      {footer}
    </div>
  );
}

/** The active profile's Windows 32-bit parity mode: `AVENUE_WIN32_PARITY=1` at its launch, a switch of each profile. */
function Win32ParityRow() {
  const { config, updateConfig } = useLauncher();
  const { t } = useT();
  const profile = config.profiles.find((x) => x.id === config.activeProfile) ?? config.profiles[0];
  return (
    <Row label={t("settings.win32_parity")} flag="AVENUE_WIN32_PARITY=1" hint={t("settings.win32_parity_hint", { profile: profile.name })}>
      <Toggle
        label={t("settings.win32_parity")}
        checked={profile.win32Parity === true}
        onChange={(v) =>
          updateConfig((c) => {
            const p = c.profiles.find((x) => x.id === c.activeProfile) ?? c.profiles[0];
            p.win32Parity = v;
          })
        }
      />
    </Row>
  );
}

/** The active profile's mods profile: WASM-only never builds or loads native code (`AVENUE_MODS_PROFILE=wasm-only`
 *  at its launch); off is the compatibility profile. Only for a profile with mods. */
function WasmOnlyRow() {
  const { config, updateConfig } = useLauncher();
  const { t } = useT();
  const profile = config.profiles.find((x) => x.id === config.activeProfile) ?? config.profiles[0];
  if (!profile.modsEnabled) return null;
  return (
    <Row label={t("settings.wasm_only")} flag="AVENUE_MODS_PROFILE=wasm-only" hint={t("settings.wasm_only_hint", { profile: profile.name })}>
      <Toggle
        label={t("settings.wasm_only")}
        checked={profile.modsProfile === "wasm-only"}
        onChange={(v) =>
          updateConfig((c) => {
            const p = c.profiles.find((x) => x.id === c.activeProfile) ?? c.profiles[0];
            p.modsProfile = v ? "wasm-only" : "compatibility";
          })
        }
      />
    </Row>
  );
}

function EngineSection() {
  const { config, updateConfig, env } = useLauncher();
  const { t } = useT();
  return (
    <Section title={t("settings.engine")} description={t("settings.engine_desc")}>
      <PathSetting
        label={t("settings.binary")}
        hint={env?.binary.path ? t("settings.binary_found", { path: env.binary.path, source: engineSourceKey(env.binary.source) ? t(engineSourceKey(env.binary.source)!) : (env.binary.source ?? "") }) : t("settings.binary_missing")}
        value={config.binaryPath}
        placeholder={env?.binary.path ?? "target/release/avenue"}
        onCommit={(v) => updateConfig((c) => (c.binaryPath = v))}
        onBrowse={async () => {
          const p = await api.pickFile(t("settings.binary_pick"));
          if (p) await updateConfig((c) => (c.binaryPath = p));
        }}
      />
      <PathSetting
        label={t("settings.mods_dir")}
        flag="AVENUE_MODS"
        hint={t("settings.mods_dir_hint")}
        value={config.modsDir}
        placeholder={env?.modsDir}
        onCommit={(v) => updateConfig((c) => (c.modsDir = v))}
        onBrowse={async () => {
          const p = await api.pickFolder(t("settings.mods_dir_pick"));
          if (p) await updateConfig((c) => (c.modsDir = p));
        }}
      />
      <Win32ParityRow />
      <WasmOnlyRow />
      <Field label={t("settings.extra_args")} hint={t("settings.extra_args_hint")}>
        <CommitInput value={config.extraArgs} placeholder='-CPUCount:1 "-UserDir:/path with spaces"' onCommit={(v) => updateConfig((c) => (c.extraArgs = v))} mono />
      </Field>
      <div className="py-3.5">
        <div className="mb-2 flex items-center justify-between">
          <span className="text-[13px] text-ink">{t("settings.env_vars")}</span>
          <Button size="sm" variant="ghost" onClick={() => updateConfig((c) => c.extraEnv.push({ key: "", value: "" }))}>
            {t("common.add")}
          </Button>
        </div>
        {config.extraEnv.length === 0 && <div className="text-xs text-ink-3">{t("settings.env_none")}</div>}
        <div className="flex flex-col gap-2">
          {config.extraEnv.map((v, i) => (
            <div key={i} className="flex gap-2">
              <CommitInput value={v.key} placeholder="NAME" onCommit={(k) => updateConfig((c) => (c.extraEnv[i].key = k))} mono className="w-56" />
              <CommitInput value={v.value} placeholder={t("settings.env_value")} onCommit={(val) => updateConfig((c) => (c.extraEnv[i].value = val))} mono />
              <IconButton label={t("common.remove")} onClick={() => updateConfig((c) => c.extraEnv.splice(i, 1))}>
                <Minus />
              </IconButton>
            </div>
          ))}
        </div>
      </div>
    </Section>
  );
}

/** Two separate consents (crash reports from the engine, error reports from the launcher), what each sends, and
 *  the player's data: what this computer holds, the JSON a report would carry, and Delete my data. */
function PrivacySection() {
  const { reports, setReportConsent, deleteReportData } = useLauncher();
  const toast = useToast();
  const i18n = useT();
  const { t, tn } = i18n;
  const [showExample, setShowExample] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [busy, setBusy] = useState(false);
  if (!reports) return <Section title={t("settings.privacy")}>{null}</Section>;
  const anyOn = reports.crash.state === "granted" || reports.launcher.state === "granted";
  const collected = !!reports.installId || reports.queued > 0 || reports.sent.length > 0;

  return (
    <>
      <Section title={t("settings.privacy")} description={t("settings.privacy_desc")}>
        <ConsentRow kind="crash" status={reports.crash} label={t("privacy.crash")} hint={t("privacy.crash_hint")} onChange={(v) => void setReportConsent("crash", v)} />
        <ConsentRow kind="launcher" status={reports.launcher} label={t("privacy.launcher")} hint={t("privacy.launcher_hint")} onChange={(v) => void setReportConsent("launcher", v)} />
        <p className="py-3.5 text-xs leading-relaxed text-ink-3">{t("privacy.never")}</p>
      </Section>

      <Section title={t("privacy.your_data")}>
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 pt-1 text-[13px] text-ink-2">
          {reports.installId ? (
            <span>
              {t("privacy.install_id")}{" "}
              <code className="font-mono text-[11.5px] text-ink" data-selectable>
                {reports.installId}
              </code>
            </span>
          ) : (
            <span>{t("privacy.nothing")}</span>
          )}
          <span className="text-ink-3">{t("privacy.counts", { queued: reports.queued, sent: reports.sent.length })}</span>
        </div>
        {reports.pendingDeletes > 0 && <p className="mt-1.5 text-xs text-warn">{tn("privacy.pending_deletes", reports.pendingDeletes)}</p>}
        <p className="mt-1.5 text-xs text-ink-3">
          {t("privacy.sent_to")}{" "}
          <code className="font-mono text-[11px] text-ink-2" data-selectable>
            {reports.endpoint}
          </code>
        </p>
        <div className="flex flex-wrap items-center gap-2 py-4">
          <Button size="sm" variant="secondary" aria-expanded={showExample} onClick={() => setShowExample((v) => !v)}>
            {t("privacy.see_example")}
          </Button>
          <Button size="sm" variant="danger" disabled={busy || (!collected && reports.pendingDeletes === 0)} onClick={() => setDeleting(true)}>
            {busy ? t("privacy.deleting") : t("privacy.delete")}
          </Button>
        </div>
        {showExample && (
          <div className="pb-4">
            <ReportExample report={reports.example} open />
          </div>
        )}
        {reports.sent.length > 0 && (
          <div className="border-t border-line pt-3 pb-2">
            <div className="mb-1 text-xs font-medium text-ink-3">{t("settings.sent_reports")}</div>
            <ul>
              {[...reports.sent].reverse().map((r) => (
                <li key={r.reportId} className="flex items-baseline gap-4 border-b border-line py-2.5 text-[13px] last:border-0">
                  <span className="w-36 shrink-0 font-mono text-[11px] text-ink-3">{formatDateTime(r.sentAt, i18n)}</span>
                  <span className="min-w-0 flex-1 truncate text-ink-2" title={r.summary} data-selectable>
                    {r.summary}
                  </span>
                </li>
              ))}
            </ul>
          </div>
        )}
      </Section>

      {!isNative && (
        <Section title={t("settings.preview")}>
          <Row label={t("settings.crash")} hint={t("settings.crash_hint")}>
            <Button
              size="sm"
              onClick={() => {
                api.simulateCrash();
                toast("info", t("settings.crash_toast"), reports.crash.state === "granted" ? t("settings.crash_on") : t("settings.crash_off"));
              }}
            >
              {t("settings.crash_button")}
            </Button>
          </Row>
        </Section>
      )}

      <ConfirmDialog
        open={deleting}
        danger
        caution
        title={t("privacy.delete_title")}
        body={anyOn ? t("privacy.delete_body_on") : t("privacy.delete_body")}
        confirm={t("privacy.delete")}
        onClose={() => setDeleting(false)}
        onConfirm={async () => {
          setBusy(true);
          try {
            await deleteReportData();
          } finally {
            setBusy(false);
          }
        }}
      />
    </>
  );
}

/** One consent: its switch and state, and a "What's sent?" expander listing that kind's fields. */
function ConsentRow({ kind, status, label, hint, onChange }: { kind: ConsentKind; status: ConsentStatus; label: string; hint: string; onChange: (v: boolean) => void }) {
  const i18n = useT();
  const { t } = i18n;
  const [open, setOpen] = useState(false);
  const when = status.answeredAt ? i18n.date(status.answeredAt) : null;
  const state =
    status.state === "granted" ? (
      <Status tone="ok" dot>
        {t("settings.on_since", { date: when ?? "" })}
      </Status>
    ) : status.state === "denied" ? (
      <Status tone="muted" dot>
        {when ? t("settings.off_on", { date: when }) : t("settings.off")}
      </Status>
    ) : (
      <Status tone="muted" dot>
        {t("settings.not_chosen")}
      </Status>
    );
  return (
    <div className="border-b border-line py-3.5">
      <div className="flex items-start gap-6">
        <div className="min-w-0 flex-1">
          <div className="text-[13px] text-ink">{label}</div>
          <div className="mt-0.5 text-xs text-ink-3">{hint}</div>
          <div className="mt-1 flex items-center gap-3 text-xs">
            {state}
            <button
              type="button"
              aria-expanded={open}
              onClick={() => setOpen((o) => !o)}
              className="inline-flex items-center gap-1 text-ink-2 hover:text-ink"
            >
              <ChevronRight className={cx("size-3.5 text-ink-3 transition-transform duration-150", open && "rotate-90")} />
              {t("privacy.whats_sent")}
            </button>
          </div>
        </div>
        <Toggle checked={status.state === "granted"} label={label} onChange={onChange} />
      </div>
      {open && (
        <div className="mt-3 rounded-md bg-black/20 px-4 py-3">
          <ReportContents kind={kind} />
        </div>
      )}
    </div>
  );
}

/** A sent report's time, in the launcher's language. */
const formatDateTime = (iso: string, { lang }: I18n) => new Date(iso).toLocaleString(lang, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });

function AboutSection() {
  const { env } = useLauncher();
  const toast = useToast();
  const [resetOpen, setResetOpen] = useState(false);
  const { t } = useT();
  const facts: [string, string | undefined | null][] = [
    [t("settings.fact_launcher"), env?.launcherVersion],
    [t("settings.fact_engine"), env?.engineVersion ?? t("settings.unknown")],
    [t("settings.fact_system"), env ? `${env.os} / ${env.arch}` : undefined],
    [t("settings.fact_file"), env?.configPath],
  ];
  return (
    <>
      <Section title={t("settings.about")}>
        <dl className="grid grid-cols-[140px_1fr] pb-2 text-[13px]">
          {facts.map(([k, v]) => (
            <div key={k} className="contents">
              <dt className="border-b border-line py-3 text-ink-3 [&:nth-last-child(2)]:border-0">{k}</dt>
              <dd className="truncate border-b border-line py-3 font-mono text-xs leading-5 text-ink-2 last:border-0" data-selectable title={v ?? undefined}>
                {v ?? "–"}
              </dd>
            </div>
          ))}
        </dl>
      </Section>
      {!isNative && (
        <Section title={t("settings.preview")}>
          <Row label={t("settings.reset_preview")} hint={t("settings.reset_preview_hint")}>
            <Button variant="danger" size="sm" onClick={() => setResetOpen(true)}>
              {t("common.reset")}
            </Button>
          </Row>
        </Section>
      )}
      <ConfirmDialog
        open={resetOpen}
        title={t("settings.reset_title")}
        body={t("settings.reset_body")}
        confirm={t("common.reset")}
        danger
        onClose={() => setResetOpen(false)}
        onConfirm={() => {
          api.resetPreview();
          toast("info", t("settings.reset_done"));
          location.reload();
        }}
      />
    </>
  );
}

/** The command the active profile launches with, rebuilt by the backend (`preview_launch`) on every change. */
function CommandPreview() {
  const { config } = useLauncher();
  const toast = useToast();
  const { t } = useT();
  const [p, setP] = useState<LaunchPreview | null>(null);
  const profile = config.profiles.find((x) => x.id === config.activeProfile) ?? config.profiles[0];

  useEffect(() => {
    let live = true;
    api
      .previewLaunch(profile.id)
      .then((r) => live && setP(r))
      .catch(() => live && setP(null));
    return () => {
      live = false;
    };
  }, [config, profile.id]);

  if (!p) return null;
  const bin = p.binary ? p.binary.split(/[\\/]/).pop() : "avenue";
  const text = commandText(p.env, p.binary ?? "avenue", p.args);

  return (
    <section>
      <div className="mb-2 flex items-center justify-between">
        <h2 className="text-[13px] font-semibold text-ink">
          {t("settings.command")} <span className="font-normal text-ink-3">· {profile.name}</span>
        </h2>
        <Button size="sm" variant="ghost" onClick={() => navigator.clipboard.writeText(text).then(() => toast("ok", t("play.copied")))}>
          {t("common.copy")}
        </Button>
      </div>
      <div className="rounded-md bg-[#0f0a08] px-4 py-3 font-mono text-[11.5px] leading-[1.8] shadow-[inset_0_1px_3px_rgb(0_0_0/0.6)]" data-selectable title={text}>
        {p.env.map(([k, v]) => (
          <div key={k} className="truncate">
            <span className="text-ink-3">{k}=</span>
            <span className="text-ink-2">{v}</span>
          </div>
        ))}
        <div className="flex flex-wrap gap-x-2">
          <span className="text-orange">{bin}</span>
          {p.args.length ? (
            p.args.map((a, i) => (
              <span key={i} className={p.auto?.size && a.startsWith("-r") ? "text-orange-hi" : "text-ink"}>
                {a}
              </span>
            ))
          ) : (
            <span className="text-ink-3">{t("settings.no_switches")}</span>
          )}
        </div>
      </div>
      {p.auto && (
        <p className="mt-1.5 text-xs text-ink-3">
          {p.auto.size
            ? t("settings.auto_size", { w: String(p.auto.size[0]), h: String(p.auto.size[1]) })
            : t("settings.auto_none")}
        </p>
      )}
    </section>
  );
}

/** A full-width setting: label, the control row under it, the hint below. */
function Field({ label, flag, hint, last, children }: { label: string; flag?: string; hint?: string; last?: boolean; children: ComponentChildren }) {
  return (
    <div className={last ? "py-3.5" : "border-b border-line py-3.5"}>
      <div className="mb-2 flex items-center gap-2 text-[13px] text-ink">
        {label}
        {flag && <code className="rounded-[3px] bg-white/[0.05] px-1.5 py-px font-mono text-[10.5px] text-ink-3">{flag}</code>}
      </div>
      <div className="flex gap-2">{children}</div>
      {hint && <div className="mt-1.5 truncate text-xs text-ink-3">{hint}</div>}
    </div>
  );
}

function PathSetting({ label, flag, hint, value, placeholder, onCommit, onBrowse }: { label: string; flag?: string; hint: string; value: string | null; placeholder?: string; onCommit: (v: string | null) => void; onBrowse: () => void }) {
  const { t } = useT();
  return (
    <Field label={label} flag={flag} hint={hint}>
      <CommitInput value={value ?? ""} placeholder={placeholder} onCommit={(v) => onCommit(v || null)} mono />
      <Button onClick={onBrowse}>{t("common.browse")}</Button>
      {value && (
        <Button variant="ghost" onClick={() => onCommit(null)} title={t("settings.use_detected")}>
          {t("common.reset")}
        </Button>
      )}
    </Field>
  );
}

/** A text input that saves on blur / Enter, so typing does not write the config on every key. */
function CommitInput({ value, onCommit, placeholder, mono, className }: { value: string; onCommit: (v: string) => void; placeholder?: string; mono?: boolean; className?: string }) {
  const [v, setV] = useState(value);
  useEffect(() => setV(value), [value]);
  return (
    <input
      className={`input ${mono ? "font-mono text-xs" : ""} ${className ?? ""}`}
      value={v}
      placeholder={placeholder}
      spellcheck={false}
      onInput={(e) => setV(e.currentTarget.value)}
      onBlur={() => v.trim() !== value && onCommit(v.trim())}
      onKeyDown={(e) => {
        if (e.key === "Enter") (e.target as HTMLInputElement).blur();
        if (e.key === "Escape") setV(value);
      }}
    />
  );
}

function NumberBox({ value, placeholder, onCommit }: { value: number | null; placeholder: string; onCommit: (v: number | null) => void }) {
  const [v, setV] = useState(value?.toString() ?? "");
  useEffect(() => setV(value?.toString() ?? ""), [value]);
  return (
    <input
      className="input w-20 text-center font-mono text-xs tabular-nums"
      value={v}
      placeholder={placeholder}
      inputMode="numeric"
      onInput={(e) => setV(e.currentTarget.value.replace(/\D/g, ""))}
      onBlur={() => {
        const n = v ? Math.min(16384, Math.max(320, parseInt(v, 10))) : null;
        if (n !== value) onCommit(n);
      }}
      onKeyDown={(e) => {
        if (e.key === "Enter") (e.target as HTMLInputElement).blur();
        // Arrow Up and Down step the size like a number field's keys (Shift steps ten at a time).
        else if ((e.key === "ArrowUp" || e.key === "ArrowDown") && v) {
          e.preventDefault();
          const k = (e.key === "ArrowUp" ? 1 : -1) * (e.shiftKey ? 10 : 1);
          setV(String(Math.min(16384, Math.max(320, parseInt(v, 10) + k))));
        }
      }}
    />
  );
}
