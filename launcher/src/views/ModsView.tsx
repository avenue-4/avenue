// Installed mods of one profile ("Mods for", the active one by default): one On/Off switch per mod, its page in the
// launcher (components/ModPage.tsx, opened from the row), the settings modal, `.citymod` install (file picker or drag and drop) and the problems found in the mods folder. Each profile
// keeps its own choices. Turning on built-in or verified native code trusts it in the same step; native code that
// nobody verified turns on only after the player confirms it. Below them, the legacy plugins: classic plugins copied
// by hand into the Plugins folder every profile shares, each turned off by moving it to PluginsDisabled.

import { useEffect, useMemo, useRef, useState } from "preact/hooks";
import type { ComponentChildren } from "preact";
import { File, Folder, FolderOpen, Pin, PinOff, TriangleAlert } from "../components/lucide";

import { api, errText, registryIcon } from "../api";
import { ModIcon } from "../components/ModIcon";
import { ModPage, usePageScroll } from "../components/ModPage";
import { relationIssues, type RelationIssue } from "../components/ModRelations";
import { ModSettingsModal } from "../components/ModSettingsModal";
import { NativeBuildHost, nativeBuilds, useNativeInstall } from "../components/NativeBuildDialog";
import { CompatibilityWarning, LegacyBadge, ModBadges, PermissionDialog, safeText, type DependencyAccess } from "../components/Permissions";
import { Button, ConfirmDialog, EmptyState, FilterRail, IconButton, PageHeader, railGroup, SearchInput, Select, Status, Toggle, cx, useToast } from "../components/ui";
import { useT, type I18n, type Key } from "../i18n";
import { toggleLegacy, visibleLegacy } from "../legacyPlugins";
import { modName, modSummary } from "../modText";
import { buildAction, running } from "../nativeBuild";
import { useRegistryInstall } from "../registryInstall";
import { isMac, isWindows } from "../platform";
import { formatBytes, useLauncher } from "../state";
import type { LegacyPlugin, ModInfo, ModUpdate, PackageManifest, SkippedUpdate, StartupUpdateSummary } from "../types";

type Filter = "all" | "enabled" | "attention" | "native" | "wasm" | "content" | "legacy";

export function ModsView() {
  const { mods, config, game, setMods, refreshMods, openFolder, navigate, modsProfile, editModsOf, updates, applyUpdatePrefs } = useLauncher();
  const toast = useToast();
  const i18n = useT();
  const { t, rich, lang } = i18n;
  const [q, setQ] = useState("");
  const [filter, setFilter] = useState<Filter>("all");
  const [editing, setEditing] = useState<string | null>(null);
  const [pending, setPending] = useState<string | null>(null);
  /** The mod waiting for the player's answer before it turns on. */
  const [asking, setAsking] = useState<ModInfo | null>(null);
  /** A picked or dropped package waiting for the player's answer: nothing is installed until they allow it. */
  const [local, setLocal] = useState<{ path: string; manifest: PackageManifest } | null>(null);
  /** A `.citymod` is being dragged over the window. */
  const [dropping, setDropping] = useState(false);
  /** The mod whose page is open, over the list. */
  const [pageId, setPageId] = useState<string | null>(null);
  const scroll = usePageScroll();
  /** An update offered on a mod's page installs like one from Discover. */
  const { installer, build } = useNativeInstall(useRegistryInstall());
  /** Whether this window is building `m` now (its dialog may be closed). */
  const buildingHere = (m: ModInfo) => {
    const s = nativeBuilds.get(m.id)?.state();
    return !!s && s.target.version === m.version && running(s);
  };

  const profile = config.profiles.find((p) => p.id === modsProfile) ?? config.profiles[0];
  const locked = mods && !mods.profileModsEnabled ? t("mods.locked", { profile: profile.name }) : null;
  const target = profile.id;

  const list = useMemo(() => {
    const all = mods?.mods ?? [];
    const needle = q.trim().toLowerCase();
    if (filter === "legacy") return [];
    return all.filter((m) => {
      const texts = `${m.name} ${modName(m, lang)} ${m.id} ${m.description} ${modSummary(m, lang)} ${m.authors.join(" ")} ${m.kind}`;
      if (needle && !texts.toLowerCase().includes(needle)) return false;
      if (filter === "enabled") return m.enabled;
      if (filter === "attention") return attention(m, i18n) !== null || relationIssues(m, all).length > 0;
      if (filter === "native" || filter === "wasm" || filter === "content") return m.kind === filter;
      return true;
    });
  }, [mods, q, filter, lang]);

  const legacy = useMemo(() => visibleLegacy(mods?.legacyPlugins ?? [], filter, q), [mods, q, filter]);

  /** On moves the plugin into Plugins/, off moves it to PluginsDisabled/; every profile sees the change. Held while
   *  the game runs (it reads `Plugins/`) and while another change is under way. */
  const setLegacyEnabled = (p: LegacyPlugin, on: boolean) =>
    void toggleLegacy(p, on, { gameRunning: game.running, busy: pending !== null }, (name, enabled) =>
      run(`legacy:${p.name}`, async () => setMods(await api.setLegacyPluginEnabled(name, enabled, target))),
    );

  const revealLegacy = (p: LegacyPlugin) => api.revealLegacyPlugin(p.name, p.enabled).catch((e) => toast("bad", t("mods.legacy_reveal"), errText(e)));

  async function run(id: string, f: () => Promise<unknown>) {
    setPending(id);
    try {
      await f();
    } catch (e) {
      toast("bad", t("mods.not_changed"), errText(e));
    } finally {
      setPending(null);
    }
  }

  /** On or off in one step. The backend writes the trust native code needs together with the switch; a mod it says
   *  needs confirmation asks first. */
  const setEnabled = (m: ModInfo, on: boolean) => {
    if (on && m.needsConfirmation) return setAsking(m);
    void run(m.id, async () => setMods(await api.setModEnabled(m.id, on, target)));
  };

  /** The player's yes: the mod turns on (and is trusted) in the same write. */
  const enableConfirmed = (m: ModInfo) => run(m.id, async () => setMods(await api.setModEnabled(m.id, true, target, true)));

  /** Pins a mod's version: it never updates on its own and is not offered at start. */
  const togglePin = (m: ModInfo) => void run(m.id, async () => applyUpdatePrefs(await api.togglePinMod(m.id, !config.updates.pinnedMods.includes(m.id))));

  /** Every local install first reads the package and asks, like a registry install does. */
  const inspect = (path: string) => run("install", async () => setLocal({ path, manifest: await api.inspectLocalMod(path) }));

  const install = async () => {
    const path = await api.pickCitymod();
    if (path) await inspect(path);
  };

  // A dropped `.citymod` goes through the same question as a picked one.
  const onDrop = useRef(inspect);
  onDrop.current = inspect;
  useEffect(() => {
    let live = true;
    let stop = () => {};
    void api
      .onCitymodDrop((paths) => {
        setDropping(false);
        if (paths[0]) void onDrop.current(paths[0]);
      }, setDropping)
      .then((off) => (live ? (stop = off) : off()));
    return () => {
      live = false;
      stop();
    };
  }, []);

  const allowLocal = (q: { path: string; manifest: PackageManifest }) =>
    run("install", async () => {
      if (!q.manifest.consentKey) throw "the package was not inspected";
      setMods(await api.installMod(q.path, q.manifest.consentKey, target));
      toast("ok", t("mods.installed"), q.path.split(/[\\/]/).pop());
    });

  /** What the installed mods ask for, for the required mods of a package being confirmed. */
  const installedAccess: Record<string, DependencyAccess> = Object.fromEntries((mods?.mods ?? []).map((x) => [x.id, { accessKind: x.accessKind, capabilities: x.capabilities }]));

  const opened = (pageId && mods?.mods.find((m) => m.id === pageId)) || null;
  const openPage = (id: string) => {
    scroll.enter();
    setPageId(id);
  };
  const busyLocked = !!locked || !!mods?.choicesError;

  const counts = {
    all: mods?.mods.length ?? 0,
    enabled: mods?.mods.filter((m) => m.enabled).length ?? 0,
    attention: mods?.mods.filter((m) => attention(m, i18n) !== null).length ?? 0,
    kind: (k: string) => mods?.mods.filter((m) => m.kind === k).length ?? 0,
    legacy: mods?.legacyPlugins.length ?? 0,
  };

  return (
    <>
      {opened && mods && (
        <ModPage
          installed={opened}
          back={t("nav.mods")}
          onBack={() => {
            setPageId(null);
            scroll.leave();
          }}
          installer={installer}
          onEditSettings={() => setEditing(opened.id)}
          onOpenUrl={(url) => api.openUrl(url).catch((e) => toast("bad", t("discover.link_failed"), errText(e)))}
          controls={
            <div className={cx("flex items-center gap-2", pending === opened.id && "opacity-60")}>
              {opened.source.type === "archive" && (
                <PinButton mod={opened} pinned={config.updates.pinnedMods.includes(opened.id)} busy={pending === opened.id} onPin={() => togglePin(opened)} />
              )}
              <span className="text-[13px] text-ink-2">{opened.enabled ? t("common.on") : t("common.off")}</span>
              <Toggle checked={opened.enabled} onChange={(v) => setEnabled(opened, v)} disabled={busyLocked || pending === opened.id} label={t("mods.enable", { name: opened.name })} />
            </div>
          }
          notices={
            <>
              {locked && <Note>{locked}</Note>}
              <ModNotes mod={opened} issues={relationIssues(opened, mods.mods)} update={pendingUpdate(updates, opened.id)} held={heldUpdate(updates, opened.id)} />
            </>
          }
        />
      )}
      <div hidden={!!opened}>
      <PageHeader
        title={t("nav.mods")}
        subtitle={t("mods.subtitle", { enabled: counts.enabled, all: counts.all, profile: profile.name })}
        actions={
          <>
            <Select
              value={profile.id}
              prefix={t("mods.for")}
              ariaLabel={t("mods.for")}
              align="right"
              className="min-w-[190px]"
              onChange={(id) => editModsOf(id)}
              options={config.profiles.map((p) => ({
                value: p.id,
                label: (
                  <>
                    <span className="truncate">{p.name}</span>
                    {p.id === config.activeProfile && <span className="text-[11px] font-normal text-ink-3">{t("mods.in_use")}</span>}
                  </>
                ),
              }))}
            />
            <Button variant="ghost" onClick={() => openFolder("mods")}>
              {t("mods.open_folder")}
            </Button>
            <Button variant="primary" onClick={install} disabled={pending === "install"}>
              {t("mods.install")}
            </Button>
          </>
        }
      />

      {locked && <Note>{locked}</Note>}
      {mods?.choicesError && <Note tone="bad">{t("mods.choices_bad", { error: mods.choicesError })}</Note>}

      <div className="flex gap-8">
        <FilterRail
          groups={[
            railGroup<Filter>({
              title: t("mods.show"),
              value: filter,
              onChange: setFilter,
              items: [
                { value: "all", label: t("mods.all"), count: counts.all },
                { value: "enabled", label: t("mods.enabled"), count: counts.enabled },
                { value: "attention", label: t("mods.attention"), count: counts.attention, tone: "warn" },
                { value: "legacy", label: t("mods.legacy"), count: counts.legacy },
              ],
            }),
            railGroup<Filter>({
              title: t("mods.runtime"),
              value: filter,
              onChange: setFilter,
              items: [
                { value: "native", label: t("runtime.native"), count: counts.kind("native") },
                { value: "wasm", label: t("runtime.wasm"), count: counts.kind("wasm") },
                { value: "content", label: t("runtime.content"), count: counts.kind("content") },
              ],
            }),
          ]}
        />
        <div className="min-w-0 flex-1">
      <SearchInput value={q} onChange={setQ} placeholder={t("mods.search")} className="mb-3" />

      {!mods ? (
        <div className="h-32" />
      ) : filter === "legacy" ? null : list.length === 0 ? (
        <EmptyState title={q || filter !== "all" ? t("mods.no_match") : t("mods.none")}>
          {q || filter !== "all"
            ? t("mods.clear")
            : rich("mods.none_body", undefined, {
                discover: (c) => (
                  <button className="text-ink-2 underline underline-offset-2" onClick={() => navigate("discover")}>
                    {c}
                  </button>
                ),
              })}
        </EmptyState>
      ) : (
        <div className="panel overflow-hidden">
          {list.map((m) => (
            <ModRow
              key={m.id}
              mod={m}
              issues={relationIssues(m, mods.mods)}
              locked={busyLocked}
              busy={pending === m.id}
              onEnabled={(v) => setEnabled(m, v)}
              onConfigure={() => setEditing(m.id)}
              onOpen={() => openPage(m.id)}
              update={pendingUpdate(updates, m.id)}
              held={heldUpdate(updates, m.id)}
              pinned={config.updates.pinnedMods.includes(m.id)}
              onPin={() => togglePin(m)}
              buildKey={buildAction(m, buildingHere(m))}
              onBuild={() => build(m)}
            />
          ))}
        </div>
      )}

      {mods && (filter === "legacy" || (filter === "all" && legacy.length > 0)) && (
        <LegacySection
          plugins={legacy}
          searching={!!q.trim()}
          first={filter === "legacy"}
          pending={pending}
          gameRunning={game.running}
          onEnabled={setLegacyEnabled}
          onReveal={revealLegacy}
          onOpen={() => openFolder("plugins")}
        />
      )}

        </div>
      </div>

      {mods && mods.problems.length > 0 && (
        <section className="mt-8">
          <h2 className="mb-2 text-[13px] font-semibold text-ink">{t("mods.problems")}</h2>
          <div className="panel px-5">
            {mods.problems.map((p) => (
              <div key={p.path} className="border-b border-line py-2.5 text-xs last:border-0">
                <div className="truncate font-mono text-ink-2" data-selectable>
                  {p.path}
                </div>
                <div className="mt-0.5 text-warn">{p.message}</div>
              </div>
            ))}
          </div>
        </section>
      )}

      <div className="mt-6 truncate font-mono text-[11px] text-ink-3" data-selectable title={`${mods?.modsDir}\n${mods?.settingsDir}`}>
        {mods?.modsDir}
      </div>
      </div>

      {installer.dialog}
      <NativeBuildHost />

      {asking &&
        (asking.accessKind === "native" && !asking.curated ? (
          <ConfirmDialog
            open
            caution
            danger
            title={t("perm.title_enable", { name: safeText(asking.name, 120) || asking.id })}
            confirm={t("perm.enable_anyway")}
            onClose={() => setAsking(null)}
            onConfirm={() => void enableConfirmed(asking)}
            body={
              <div data-unverified-native>
                <ModBadges kind={asking.accessKind} origin={asking.origin} />
                <p className="mt-2">{t("mods.unverified_body")}</p>
              </div>
            }
          />
        ) : (
          <PermissionDialog
            manifest={asking}
            author={asking.authors.join(", ")}
            linked={asking.source.type === "linked"}
            curated={asking.curated}
            action="enable"
            dependencyAccess={installedAccess}
            onClose={() => setAsking(null)}
            onAllow={() => {
              const m = asking;
              setAsking(null);
              void enableConfirmed(m);
            }}
          />
        ))}
      {local && (
        <PermissionDialog
          manifest={local.manifest}
          author={local.manifest.authors.join(", ")}
          curated={false}
          action="install"
          confirm={t("perm.install_anyway")}
          notice={
            <div className="mt-3 flex gap-2 text-xs text-warn" data-outside-store>
              <TriangleAlert className="mt-0.5 size-4 shrink-0" aria-hidden />
              <span>{t("mods.outside_store")}</span>
            </div>
          }
          dependencyAccess={installedAccess}
          onClose={() => setLocal(null)}
          onAllow={() => {
            const q = local;
            setLocal(null);
            void allowLocal(q);
          }}
        />
      )}

      {dropping && (
        <div className="pointer-events-none fixed inset-0 z-[80] flex items-center justify-center bg-black/45" data-drop-overlay>
          <div className="rounded-md border-2 border-dashed border-line-2 bg-raised px-8 py-6 text-[13px] font-medium text-ink">{t("mods.drop")}</div>
        </div>
      )}

      <ModSettingsModal mod={mods?.mods.find((m) => m.id === editing) ?? null} onClose={() => setEditing(null)} onSaved={refreshMods} readOnly={locked} />
    </>
  );
}

function Note({ tone, children }: { tone?: "bad"; children: ComponentChildren }) {
  return <div className={cx("mb-4 rounded-md border px-3.5 py-2.5 text-xs", tone === "bad" ? "border-bad/30 text-bad" : "border-line-2 text-ink-2")}>{children}</div>;
}

/** Why the engine will refuse this mod, if it will (`av_mods::Refused`, or the WASM-only mods profile). */
function attention(m: ModInfo, { t }: I18n): string | null {
  if (m.incompatible) return t(m.kind === "native" ? "mods.wasm_only_native" : "mods.wasm_only_needs");
  if (m.buildState === "stale") return t("native.build.stale");
  if (m.buildState === "needsBuild" || m.buildState === "needsToolchain" || m.buildState === "failed") return t("native.build.needed");
  if (m.notBuilt) return t("mods.not_built");
  if (m.buildOk === false) return t("mods.other_build", { build: String(m.nativeBuild ?? "") });
  if (m.consentMissing) return t("perm.reconfirm");
  if (m.settingsIssues.length) return m.settingsIssues[0];
  return null;
}

/** The newer version the last update check offers for `id` (installed on its own or waiting in the dialog). */
function pendingUpdate(s: StartupUpdateSummary | null, id: string): ModUpdate | null {
  return s?.modPlan.needsConfirmation.find((u) => u.id === id) ?? s?.modPlan.autoEligible.find((u) => u.id === id) ?? null;
}

/** A newer version the last check held back for a reason the row should say (another mod API line). */
function heldUpdate(s: StartupUpdateSummary | null, id: string): SkippedUpdate | null {
  return s?.modPlan.skipped.find((u) => u.id === id && u.reason.kind === "incompatibleApi") ?? null;
}

function LegacySection({
  plugins,
  searching,
  first,
  pending,
  gameRunning,
  onEnabled,
  onReveal,
  onOpen,
}: {
  plugins: LegacyPlugin[];
  searching: boolean;
  first: boolean;
  pending: string | null;
  gameRunning: boolean;
  onEnabled: (p: LegacyPlugin, on: boolean) => void;
  onReveal: (p: LegacyPlugin) => void;
  onOpen: () => void;
}) {
  const { t } = useT();
  return (
    <section className={cx(!first && "mt-8")} data-legacy-plugins>
      <div className="mb-2 flex items-end justify-between gap-4">
        <div className="min-w-0">
          <h2 className="text-[13px] font-semibold text-ink">{t("mods.legacy")}</h2>
          <p className="mt-0.5 text-xs text-ink-3">{t("mods.legacy_body")}</p>
        </div>
        <Button size="sm" variant="ghost" onClick={onOpen}>
          {t("mods.legacy_open")}
        </Button>
      </div>
      {plugins.length === 0 ? (
        <EmptyState title={searching ? t("mods.no_match") : t("mods.legacy_none")}>{searching ? t("mods.clear") : t("mods.legacy_none_body")}</EmptyState>
      ) : (
        <div className="panel overflow-hidden">
          {plugins.map((p) => (
            <LegacyRow
              key={`${p.enabled ? "on" : "off"}:${p.name}`}
              plugin={p}
              busy={pending === `legacy:${p.name}`}
              gameRunning={gameRunning}
              onEnabled={(on) => onEnabled(p, on)}
              onReveal={() => onReveal(p)}
            />
          ))}
        </div>
      )}
    </section>
  );
}

/** One legacy plugin: its badge, size and place, and the switch that moves it (off while the game runs). */
export function LegacyRow({
  plugin: p,
  busy,
  gameRunning,
  onEnabled,
  onReveal,
}: {
  plugin: LegacyPlugin;
  busy: boolean;
  gameRunning: boolean;
  onEnabled: (v: boolean) => void;
  onReveal: () => void;
}) {
  const { t, tn } = useT();
  const name = safeText(p.name, 200);
  const reveal = t(isMac ? "mods.legacy_reveal_mac" : isWindows ? "mods.legacy_reveal_win" : "mods.legacy_reveal");
  return (
    <div className={cx("flex items-center gap-4 border-b border-line px-5 py-3 transition-colors last:border-0 hover:bg-raised-2/60", busy && "opacity-60")} data-legacy-plugin={p.name}>
      <span className={cx("flex size-9 shrink-0 items-center justify-center rounded-md bg-raised-2 text-ink-3 [&_svg]:size-4", !p.enabled && "opacity-70")} aria-hidden>
        {p.isDir ? <Folder /> : <File />}
      </span>
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
          <span className={cx("truncate text-[14px] font-medium", p.enabled ? "text-ink" : "text-ink-2")} title={p.path} data-selectable>
            {name}
          </span>
          <LegacyBadge />
        </div>
        <div className="mt-0.5 flex flex-wrap items-center gap-x-1.5 text-xs text-ink-3">
          <span>{formatBytes(p.size)}</span>
          {p.isDir && <span>· {tn("mods.legacy_files", p.files)}</span>}
          {!p.enabled && <span>· {t("mods.legacy_off")}</span>}
        </div>
      </div>
      <IconButton label={reveal} onClick={onReveal} data-reveal>
        <FolderOpen />
      </IconButton>
      <span title={gameRunning ? t("updates.game_running") : undefined} className="inline-flex">
        <Toggle checked={p.enabled} onChange={onEnabled} disabled={busy || gameRunning} label={t("mods.enable", { name })} />
      </span>
    </div>
  );
}

function ModRow({
  mod: m,
  issues,
  locked,
  busy,
  onEnabled,
  onConfigure,
  update,
  held,
  pinned,
  onPin,
  onOpen,
  buildKey,
  onBuild,
}: {
  mod: ModInfo;
  issues: RelationIssue[];
  locked: boolean;
  busy: boolean;
  onEnabled: (v: boolean) => void;
  onConfigure: () => void;
  /** Opens the mod's page: the name is the link, and its ::after makes the whole row one. */
  onOpen: () => void;
  update: ModUpdate | null;
  held: SkippedUpdate | null;
  pinned: boolean;
  onPin: () => void;
  /** The build key of a native mod built on this computer (`buildAction`). */
  buildKey: "build" | "rebuild" | "progress" | null;
  onBuild: () => void;
}) {
  const { t, lang } = useT();
  const name = modName(m, lang);
  const summary = modSummary(m, lang);
  return (
    <div className={cx("relative flex items-center gap-4 border-b border-line px-5 py-4 transition-colors last:border-0 hover:bg-raised-2/60", busy && "opacity-60")} data-mod-row={m.id}>
      <ModIcon name={name} url={registryIcon(m.id)} size={44} className={cx("self-start", !m.enabled && "opacity-70")} />
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
          <button
            type="button"
            className={cx("text-left text-[14px] font-medium outline-none after:absolute after:inset-0 after:content-[''] focus-visible:underline", m.enabled ? "text-ink" : "text-ink-2")}
            title={t("modpage.open", { name })}
            onClick={onOpen}
            data-open-page
          >
            {safeText(name, 120)}
          </button>
          <span className="font-mono text-[11px] text-ink-3">{m.version}</span>
          <ModBadges kind={m.accessKind} origin={m.origin} />
          {pinned && (
            <span className="shrink-0 whitespace-nowrap">
              <Status tone="muted">{t("mods.pinned")}</Status>
            </span>
          )}
          {update && !pinned && (
            <span className="shrink-0 whitespace-nowrap">
              <Status tone="warn" dot>
                {t("mods.update_badge", { version: update.toVersion })}
              </Status>
            </span>
          )}
        </div>
        <ModNotes mod={m} issues={issues} update={update} held={held}>
          {summary && (
            <p className="mt-1 line-clamp-1 text-xs text-ink-2" title={safeText(summary, 500)}>
              {safeText(summary, 200)}
            </p>
          )}
        </ModNotes>
        {m.breaksOriginalSaves && <CompatibilityWarning reason={m.compatibilityReason} className="mt-2" />}
      </div>

      <div className="relative z-[1] flex shrink-0 items-center gap-1">
        {buildKey && (
          <Button size="sm" variant={buildKey === "progress" ? "ghost" : "primary"} onClick={onBuild} data-build-key={buildKey}>
            {t(BUILD_KEY[buildKey])}
          </Button>
        )}
        {m.source.type === "archive" && <PinButton mod={m} pinned={pinned} busy={busy} onPin={onPin} />}
        {m.schema.length > 0 && (
          <Button size="sm" variant="ghost" onClick={onConfigure}>
            {t("mods.settings")}
          </Button>
        )}
      </div>
      <span className="relative z-[1] inline-flex">
        <Toggle checked={m.enabled} onChange={onEnabled} disabled={locked || busy} label={t("mods.enable", { name: m.name })} />
      </span>
    </div>
  );
}

const BUILD_KEY: Record<"build" | "rebuild" | "progress", Key> = { build: "native.build.button", rebuild: "native.build.rebuild", progress: "native.build.view" };

/** Pins a mod's version, or unpins it. */
function PinButton({ mod: m, pinned, busy, onPin }: { mod: ModInfo; pinned: boolean; busy: boolean; onPin: () => void }) {
  const { t } = useT();
  return (
    <IconButton
      label={pinned ? t("mods.unpin_title", { version: m.version }) : t("mods.pin_title", { version: m.version })}
      aria-pressed={pinned}
      disabled={busy}
      className={cx(pinned && "text-ink")}
      onClick={onPin}
      data-pin
    >
      {pinned ? <PinOff /> : <Pin />}
    </IconButton>
  );
}

/** What needs the player's eye on an installed mod: an update's new permissions or API, an update this launcher
 *  cannot run, a problem of its folder, a missing or conflicting mod. The row and the page show the same notes. */
function ModNotes({
  mod: m,
  issues,
  update,
  held,
  children,
}: {
  mod: ModInfo;
  issues: RelationIssue[];
  update: ModUpdate | null;
  held: SkippedUpdate | null;
  /** The row's summary, between the update notes and the warnings. */
  children?: ComponentChildren;
}) {
  const i18n = useT();
  const { t } = i18n;
  const warn = attention(m, i18n);
  return (
    <>
      {update && update.addedCapabilities.length > 0 && (
        <div className="mt-1 text-xs" data-update-capabilities>
          <Status tone="warn" title={update.addedCapabilities.join(", ")}>
            {t("mods.update_caps", { version: update.toVersion, list: update.addedCapabilities.join(", ") })}
          </Status>
        </div>
      )}
      {update && update.apiTo !== update.apiFrom && (
        <div className="mt-1 text-xs">
          <Status tone="warn">{t("mods.update_api", { version: update.toVersion, api: update.apiTo })}</Status>
        </div>
      )}
      {held && held.reason.kind === "incompatibleApi" && (
        <div className="mt-1 text-xs">
          <Status tone="bad">{t("mods.update_api_unsupported", { version: held.toVersion, api: held.reason.required })}</Status>
        </div>
      )}
      {children}
      {warn && (
        <div className="mt-1.5 text-xs">
          <Status tone="warn">{warn}</Status>
        </div>
      )}
      {issues.map((i) => (
        <div key={`${i.kind}:${i.id}`} className="mt-1.5 text-xs">
          <Status tone="warn">
            {i.kind === "version"
              ? t("rel.issue_version", { id: i.id, requirement: i.requirement, version: i.installed })
              : t(`rel.issue_${i.kind}` as Key, { id: i.id })}
          </Status>
        </div>
      ))}
    </>
  );
}
