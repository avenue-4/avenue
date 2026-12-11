// One mod's page inside the launcher, opened from a row of Mods or a card of Discover. Every mod gets the same
// page from one model (`modPageModel`): the header (icon, name, seal, creator, version, tags, downloads and stars),
// the install or switch, then the website's tabs: Overview (the README in the player's language, else About),
// Versions, Settings & permissions and Stats (the 30-day activity and the Quality Score), beside the Details and
// Dependencies, which stay on every tab. A tab or section without data stays out.
// An installed mod shows its saved settings and opens the settings modal to change them; a registry mod shows the
// settings its latest version declares (`GET /api/v1/mods/<slug>`), read-only, with the install key beside them.

import type { ComponentChildren } from "preact";
import { useEffect, useMemo, useRef, useState } from "preact/hooks";

import { api, registryIcon } from "../api";
import { registryDay } from "../catalog";
import { useT, type Key } from "../i18n";
import { Markdown } from "../markdown";
import { hostOf, modPageModel, pickReadme, settingText, type ModPageModel, type PageSetting, type RegistryModDetail } from "../modPage";
import { InstallProgress, type RegistryInstaller } from "../registryInstall";
import { formatBytes, useLauncher } from "../state";
import { MOD_TYPES, type ModInfo, type RegistryMod, type SettingValue } from "../types";
import { Avatar, Ico, ModTags, Seal } from "./avenue-ui";
import { Settings2 } from "./lucide";
import { ModIcon } from "./ModIcon";
import { ActivityChart, QualityPanel, StatsStrip, TabBar, VersionsList, type PageTab } from "./ModPageTabs";
import { ModRelations, relationIssues } from "./ModRelations";
import { AccessBadge, CompatibilityWarning, PermissionSummary, safeText } from "./Permissions";
import { Button, Section, Status, cx } from "./ui";

const thousands = (n: number) => new Intl.NumberFormat(document.documentElement.lang || undefined).format(n);
const day = (s: string) => registryDay(s, document.documentElement.lang || undefined);

/** Where the list was when a page opened over it: the page starts at the top, and going back returns to that place. */
export function usePageScroll() {
  const saved = useRef(0);
  return useMemo(() => {
    const main = () => document.querySelector("main");
    return {
      enter() {
        saved.current = main()?.scrollTop ?? 0;
        requestAnimationFrame(() => main()?.scrollTo({ top: 0 }));
      },
      leave() {
        requestAnimationFrame(() => main()?.scrollTo({ top: saved.current }));
      },
    };
  }, []);
}

export function ModPage({
  installed,
  remote,
  back,
  onBack,
  installer,
  onEditSettings,
  onOpenUrl,
  controls,
  notices,
}: {
  installed: ModInfo | null;
  /** The registry's entry; `undefined`: looked up by the installed mod's id. */
  remote?: RegistryMod | null;
  /** The name of the list the page came from ("Discover", "Mods"). */
  back: string;
  onBack: () => void;
  installer: RegistryInstaller;
  /** Opens the settings modal of the installed mod. */
  onEditSettings: () => void;
  onOpenUrl: (url: string) => void;
  /** The host's controls of an installed mod (its switch, its pin), in place of "Installed". */
  controls?: ComponentChildren;
  /** The host's warnings about an installed mod. */
  notices?: ComponentChildren;
}) {
  const { t, tn, lang } = useT();
  const { mods, config, modsProfile } = useLauncher();

  // The registry's entry of an installed mod, when the host did not bring one.
  const [found, setFound] = useState<RegistryMod | null | undefined>(undefined);
  useEffect(() => {
    if (remote !== undefined || !installed) return;
    let live = true;
    setFound(undefined);
    void api.registryModById(installed.id).then((r) => live && setFound(r));
    return () => {
      live = false;
    };
  }, [remote, installed?.id]);
  const reg = remote !== undefined ? remote : (found ?? null);

  // The registry's page of the mod: the settings its latest version declares, its licence.
  const [detail, setDetail] = useState<RegistryModDetail | null | undefined>(undefined);
  useEffect(() => {
    if (!reg || reg.format === "classic") return setDetail(null);
    let live = true;
    setDetail(undefined);
    api.fetchRegistryModDetail(reg.slug, reg.version).then(
      (d) => live && setDetail(d),
      () => live && setDetail(null),
    );
    return () => {
      live = false;
    };
  }, [reg?.slug, reg?.version, reg?.format]);

  // Each mod's page opens on Overview.
  const [picked, setPicked] = useState<PageTab>("overview");
  useEffect(() => setPicked("overview"), [installed?.id, remote?.slug]);

  if (!installed && !reg) return null;
  const m = modPageModel({ installed, remote: reg, detail, lang, icon: installed ? registryIcon(installed.id) : null });
  // The registry entry as an install key sees it: what this player has installed, and whether it is older.
  const offer = reg && { ...reg, installedVersion: installed?.version ?? null, updateAvailable: !!m.update };
  // The page's main action is a yellow key; the one beside the settings is a plain key, so one screen has one yellow.
  const action = (main: boolean) => offer && (!installed || m.update) && <PageAction mod={offer} main={main} installer={installer} onOpenUrl={onOpenUrl} />;
  const failed = reg && installer.failed(reg);
  const profile = config.profiles.find((p) => p.id === modsProfile)?.name ?? "";
  const loadingSettings = !installed && !!reg && reg.format !== "classic" && detail === undefined;
  const sealLabel = reg?.verified ? t("discover.seal") : m.builtIn ? t("perm.badge_official") : t("perm.badge_verified");
  const readme = detail ? pickReadme(detail.readme, lang) : null;
  const hasSettings = loadingSettings || (!!m.settings && m.settings.length > 0);
  const hasStats = !!detail && (detail.stats !== null || detail.checklist.length > 0);
  const tabs = [
    { id: "overview" as const, label: t("modpage.tab_overview") },
    ...(detail && detail.versions.length ? [{ id: "versions" as const, label: t("modpage.tab_versions"), count: detail.versions.length }] : []),
    ...(hasSettings || m.format !== "classic" ? [{ id: "settings" as const, label: t("modpage.tab_settings") }] : []),
    ...(hasStats ? [{ id: "stats" as const, label: t("modpage.tab_stats") }] : []),
  ];
  const tab = tabs.some((x) => x.id === picked) ? picked : "overview";

  return (
    <div data-mod-page={m.id}>
      <button
        type="button"
        className="mb-4 -ml-2 inline-flex h-7 items-center gap-1 rounded-[4px] pr-2.5 pl-1.5 text-xs font-medium text-ink-3 transition-colors hover:bg-raised-2 hover:text-ink"
        onClick={onBack}
        aria-label={t("modpage.back", { place: back })}
        data-back
      >
        <Ico name="chevron-left" size={16} />
        {back}
      </button>

      <header className="mb-6 flex items-start gap-5 border-b border-line pb-6">
        <ModIcon name={m.name} url={m.iconUrl} size={88} className="shrink-0" />
        <div className="min-w-0 flex-1">
          <h1 className="flex min-w-0 items-center gap-2.5 text-[26px] leading-tight font-bold tracking-[-0.01em] text-ink">
            <span className="min-w-0 truncate" data-selectable>
              {safeText(m.name, 120)}
            </span>
            {m.verified && <Seal label={sealLabel} size={21} />}
          </h1>
          <div className="mt-2 flex flex-wrap items-center gap-x-3 gap-y-1.5 text-[13px] text-ink-3">
            <Creator m={m} onOpenUrl={onOpenUrl} />
            <span className="font-mono text-xs text-ink-2" title={t("discover.version")}>
              {m.version}
            </span>
            <span className="inline-flex items-center gap-1">
              <AccessBadge kind={m.accessKind} curated={m.verified} />
              {m.builtIn && <span className="inline-block rounded-[3px] border border-line-2 px-1.5 py-px text-[11px] font-medium text-ink-2">{t("perm.badge_official")}</span>}
            </span>
            {m.update && (
              <Status tone="warn" dot>
                {t("mods.update_badge", { version: m.update })}
              </Status>
            )}
          </div>
          {m.tags.length > 0 && (
            <div className="mt-3">
              <ModTags tags={m.tags} n={8} more={(k) => tn("discover.more_tags", k)} />
            </div>
          )}
          {(m.downloads !== null || m.updatedAt || m.pageUrl) && (
            <div className="mt-3 flex flex-wrap items-center gap-x-4 gap-y-1 text-xs text-ink-3 [&>span]:inline-flex [&>span]:items-center [&>span]:gap-1.5">
              {m.downloads !== null && (
                <span title={tn("discover.downloads", m.downloads, { count: thousands(m.downloads) })}>
                  <Ico name="download" size={14} />
                  {thousands(m.downloads)}
                </span>
              )}
              {m.likes !== null && (
                <span title={tn("modpage.likes", m.likes, { count: thousands(m.likes) })}>
                  <Ico name="star" size={14} />
                  {thousands(m.likes)}
                </span>
              )}
              {m.updatedAt && (
                <span title={t("discover.updated_on", { date: day(m.updatedAt) })}>
                  <Ico name="clock" size={14} />
                  {day(m.updatedAt)}
                </span>
              )}
              {m.pageUrl && (
                <a
                  href={m.pageUrl}
                  className="-mx-1.5 inline-flex h-6 items-center gap-1 rounded-[4px] px-1.5 text-ink-2 transition-colors hover:bg-raised-2 hover:text-ink"
                  onClick={(e) => {
                    e.preventDefault();
                    onOpenUrl(m.pageUrl!);
                  }}
                  data-open-site
                >
                  {t("modpage.open_site", { host: hostOf(m.pageUrl) })}
                  <Ico name="external" size={13} />
                </a>
              )}
            </div>
          )}
        </div>
        <div className="flex shrink-0 flex-col items-end gap-2 pt-1">
          {action(true)}
          {installed &&
            (controls ?? (
              <span className="inline-flex h-[30px] items-center gap-1.5 text-[13px] text-ink-3">
                <Ico name="check" size={14} className="text-ok" />
                {t("discover.installed")}
              </span>
            ))}
          {failed && (
            <p className="max-w-[240px] text-right text-xs text-bad" data-selectable>
              {failed}
            </p>
          )}
        </div>
      </header>

      {(notices || m.breaksOriginalSaves) && (
        <div className="mb-5 space-y-3">
          {notices && <div className="text-xs empty:hidden">{notices}</div>}
          {m.breaksOriginalSaves && <CompatibilityWarning reason={m.compatibilityReason ?? undefined} />}
        </div>
      )}

      {tabs.length > 1 && <TabBar tabs={tabs} current={tab} onPick={setPicked} />}

      <div className="grid grid-cols-[minmax(0,1fr)_272px] items-start gap-5">
        <div className="min-w-0 space-y-5" role={tabs.length > 1 ? "tabpanel" : undefined} data-tab-panel={tab}>
          {tab === "overview" &&
            (readme ? (
              <section className="panel px-6 py-5">
                <Markdown source={readme.text} lang={readme.lang} title={m.name} onOpenUrl={onOpenUrl} />
              </section>
            ) : (
              m.description && (
                <Section title={t("modpage.about")}>
                  <p className="pb-3 text-[13px] leading-relaxed whitespace-pre-line text-ink-2" data-selectable>
                    {safeText(m.description, 4000)}
                  </p>
                </Section>
              )
            ))}
          {tab === "versions" && detail && <VersionsList versions={detail.versions} latest={detail.version} />}
          {tab === "stats" && detail && (
            <div className="flex flex-col gap-5">
              <StatsStrip stats={detail.stats} downloads={m.downloads} likes={m.likes} />
              {detail.stats && detail.stats.days.length > 0 && <ActivityChart stats={detail.stats} />}
              {detail.checklist.length > 0 && <QualityPanel quality={detail.quality} rows={detail.checklist} />}
            </div>
          )}
          {tab === "settings" && hasSettings && (
            <Section
              title={t("mods.settings")}
              description={installed ? t("modpage.settings_current", { profile }) : reg && t("modpage.settings_declared", { version: reg.version })}
              actions={
                installed ? (
                  <Button size="sm" onClick={onEditSettings} data-edit-settings>
                    <Settings2 />
                    {t("modpage.edit_settings")}
                  </Button>
                ) : (
                  action(false)
                )
              }
            >
              {loadingSettings ? (
                <p className="pb-3 text-xs text-ink-3">{t("modpage.settings_loading")}</p>
              ) : (
                <div className="-mx-5 border-t border-line" data-settings>
                  {m.settings!.map((s) => (
                    <SettingLine key={s.key} s={s} profile={profile} onOpen={installed ? onEditSettings : undefined} />
                  ))}
                </div>
              )}
            </Section>
          )}
          {tab === "settings" && m.format !== "classic" && (
            <Section title={t("perm.permissions")}>
              <PermissionSummary kind={m.accessKind} capabilities={m.capabilities} curated={m.verified} className="pb-3" />
            </Section>
          )}
        </div>

        <aside className="space-y-5">
          <Details m={m} />
          {(m.dependencies.length > 0 || m.conflicts.length > 0) && (
            <Section title={t("modpage.relations")}>
              <ModRelations dependencies={m.dependencies} conflicts={m.conflicts} issues={installed && mods ? relationIssues(installed, mods.mods) : []} className="pb-3" />
            </Section>
          )}
        </aside>
      </div>
    </div>
  );
}

/** Install, Install… (unverified: the player confirms), Update, a running install's phase, or View page for a classic
 *  plugin (Avenue installs .citymod packages only). */
function PageAction({ mod: m, main, installer, onOpenUrl }: { mod: RegistryMod; main: boolean; installer: RegistryInstaller; onOpenUrl: (url: string) => void }) {
  const { t } = useT();
  const phase = installer.phase(m);
  if (phase) return <InstallProgress phase={phase} />;
  const size = main ? "md" : "sm";
  if (m.format === "classic")
    return (
      <Button size={size} onClick={() => onOpenUrl(m.pageUrl)} title={t("discover.classic_tip")}>
        {t("discover.view_page")}
        <Ico name="external" size={14} />
      </Button>
    );
  return (
    <Button
      size={size}
      variant={main ? "primary" : "secondary"}
      onClick={() => void installer.request(m)}
      disabled={!m.sha256}
      title={m.updateAvailable ? t("discover.installed_version", { version: m.installedVersion ?? "" }) : m.verified ? undefined : t("discover.confirm_tip")}
      data-install
    >
      <Ico name={m.updateAvailable ? "download" : "install"} size={main ? 16 : 14} />
      {m.updateAvailable ? t("discover.update") : m.verified ? t("discover.install") : t("discover.install_confirm")}
    </Button>
  );
}

/** "by" the creator (their picture and seal, their profile on the website), else the manifest's authors. */
function Creator({ m, onOpenUrl }: { m: ModPageModel; onOpenUrl: (url: string) => void }) {
  const { t } = useT();
  if (m.creator) {
    const url = m.creator.profileUrl;
    return (
      <span className="mod-by">
        {t("discover.by")}{" "}
        <a
          href={url ?? undefined}
          className="-mx-1 rounded-[4px] px-1 py-0.5 transition-colors hover:bg-raised-2 hover:text-ink"
          onClick={(e) => {
            e.preventDefault();
            if (url) onOpenUrl(url);
          }}
        >
          <Avatar url={m.creator.avatarUrl} />
          <span>{m.creator.name}</span>
        </a>
        {m.creator.verified && <Seal label={t("discover.creator_seal")} size={13} />}
      </span>
    );
  }
  if (!m.authors.length) return null;
  return <span className="text-ink-2">{t("mods.by", { authors: m.authors.join(", ") })}</span>;
}

/** One setting, read: its label, what it does, its kind, default and bounds, and the value it has (the saved one
 *  for an installed mod, else its default). An installed mod's line opens the settings modal. */
function SettingLine({ s, profile, onOpen }: { s: PageSetting; profile: string; onOpen?: () => void }) {
  const { t, number } = useT();
  const words = (v: SettingValue) => (typeof v === "number" ? number(v) : settingText(s, v, (on) => t(on ? "common.on" : "common.off")));
  const value = s.value ?? s.default;
  const changed = s.value !== undefined && s.value !== s.default;
  const facts = [
    t(`modpage.kind_${s.type}` as Key),
    t("modsettings.default", { value: words(s.default) }),
    s.min !== undefined && s.max !== undefined && t("modsettings.range", { min: number(s.min), max: number(s.max) }),
    s.options && s.options.length > 1 && t("modpage.options", { list: s.options.map((o) => o.label).join(", ") }),
    s.maxLen !== undefined && t("modpage.max_len", { count: s.maxLen }),
  ].filter(Boolean);
  const body = (
    <>
      <div className="min-w-0">
        <div className="flex items-baseline gap-2 text-[13px] text-ink" title={s.key}>
          {safeText(s.label, 120)}
          {changed && <span className="text-xs text-orange-hi">{t("modsettings.changed")}</span>}
        </div>
        {s.description && <p className="mt-0.5 text-xs text-ink-2">{safeText(s.description, 400)}</p>}
        <div className="mt-1 text-xs text-ink-3">{facts.join(" · ")}</div>
      </div>
      <span
        className={cx(
          "mt-0.5 inline-block max-w-[180px] shrink-0 truncate rounded-[4px] px-2 py-[3px] text-xs",
          changed ? "bg-orange/[0.11] font-medium text-orange-hi" : "bg-white/[0.05] text-ink-2",
          (s.type === "int" || s.type === "float" || s.type === "text") && "font-mono tabular-nums",
        )}
        title={s.value !== undefined ? t("modpage.value_title", { profile }) : t("modpage.default_title")}
        data-setting-value
      >
        {words(value) || " "}
      </span>
    </>
  );
  const line = "flex w-full items-start justify-between gap-6 border-b border-line px-5 py-3.5 text-left transition-colors last:border-0 hover:bg-raised-2/60";
  return onOpen ? (
    <button type="button" className={cx(line, "cursor-pointer")} onClick={onOpen} data-setting={s.key}>
      {body}
    </button>
  ) : (
    <div className={line} data-setting={s.key}>
      {body}
    </div>
  );
}

/** The facts of the mod, those it has. */
function Details({ m }: { m: ModPageModel }) {
  const { t } = useT();
  const i = m.installed;
  const rows: [string, ComponentChildren, string?][] = [];
  const add = (k: Key, v: ComponentChildren, cls?: string) => v !== null && v !== undefined && v !== "" && rows.push([t(k), v, cls]);
  add("discover.version", m.version, "font-mono");
  if (m.update) add("modpage.latest", <Status tone="warn">{m.update}</Status>, "font-mono");
  if (["native", "wasm", "content"].includes(m.kind)) add("mods.runtime", t(`runtime.${m.kind}` as Key));
  if (m.type && (MOD_TYPES as readonly string[]).includes(m.type)) add("discover.type", t(`type.${m.type}` as Key));
  if (m.format) add("discover.format", t(m.format === "classic" ? "discover.format_classic" : "discover.format_avenue"));
  add("modpage.license", m.license);
  add("modpage.api", m.api, "font-mono");
  if (m.sizeBytes) add("modpage.size", formatBytes(m.sizeBytes));
  if (m.updatedAt) add("modpage.updated", day(m.updatedAt));
  if (i) add("modpage.source", t(m.builtIn ? "modpage.source_builtin" : i.source.type === "linked" ? "modpage.source_linked" : "modpage.source_package"));
  add("modpage.id", m.id, "font-mono");
  return (
    <Section title={t("modpage.details")}>
      <dl className="-mx-2 pb-2 text-xs" data-details>
        {rows.map(([k, v, cls]) => (
          <div key={k} className="flex items-baseline justify-between gap-4 rounded-[4px] px-2 py-1.5 transition-colors hover:bg-white/[0.03]">
            <dt className="shrink-0 text-ink-3">{k}</dt>
            <dd className={cx("min-w-0 truncate text-right text-ink-2", cls)} data-selectable>
              {v}
            </dd>
          </div>
        ))}
      </dl>
    </Section>
  );
}
