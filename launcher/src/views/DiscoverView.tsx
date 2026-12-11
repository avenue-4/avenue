// Discover: the mods of the Avenue registry (`website/`, `GET /api/v1/mods`) in the website's own /mods browser:
// the same markup (website/templates/mods.html and _macros.html, as components/avenue-ui.tsx) and the same CSS
// (website/static/avenue-ui.css). The filter rail (format, type, audit, runtime, tags) in collapsible groups, the
// sticky search head with the pager, the sort and page-size menus and the grid/list switch, then cards or rows.
// What the site does with links the launcher does with state; what only the launcher has sits on top: each mod's
// Install / Update / Installed key, and View page for a classic plugin. A mod's name opens its page in the launcher
// (components/ModPage.tsx), over the list. Every install goes through `useRegistryInstall` (registryInstall.tsx):
// the package's SHA-256 is checked before it reaches the mods folder, and nothing installs before the player allows
// what the package's own manifest asks for.

import type { ComponentChildren } from "preact";
import { useEffect, useMemo, useRef, useState } from "preact/hooks";

import { api, errText, isNative } from "../api";
import { Avatar, Ico, Menu, ModTags, Pager, Seal, StatusPill, TypeIco, useStuck } from "../components/avenue-ui";
import { ModIcon } from "../components/ModIcon";
import { ModPage, usePageScroll } from "../components/ModPage";
import { ModRelations } from "../components/ModRelations";
import { ModSettingsModal } from "../components/ModSettingsModal";
import { NativeBuildHost, useNativeInstall } from "../components/NativeBuildDialog";
import { AccessBadge, PermissionSummary, accessKindOf } from "../components/Permissions";
import { AUDITS, LAYOUTS, PAGE_SIZES, SORTS, catalogLoader, catalogView, loadPrefs, registryDay, savePrefs, type Audit, type DiscoverPrefs as Prefs, type Sort } from "../catalog";
import { Button, PageHeader, Status, useToast, cx } from "../components/ui";
import { useT, type Key } from "../i18n";
import { InstallAction, useRegistryInstall } from "../registryInstall";
import { useLauncher } from "../state";
import { MOD_TYPES, type RegistryListing, type RegistryMod } from "../types";

type Kind = "" | "wasm" | "native" | "content";
type Format = "" | "avenue" | "classic";
const RUNTIMES = ["wasm", "native", "content"] as const;
const TOP_TAGS = 12;
const RUNTIME: Record<string, Key> = { wasm: "runtime.wasm", native: "runtime.native", content: "runtime.content" };

const time = (s: string | null) => (s ? Date.parse(s) || 0 : 0);
/** The site's `thousands` and `date` filters (website/app/i18n.py): grouped digits and the medium date in the page's
 *  language; the date is the registry's UTC day, as the site prints it, not shifted to the local zone. */
const thousands = (n: number) => new Intl.NumberFormat(document.documentElement.lang || undefined).format(n);
const day = (s: string) => registryDay(s, document.documentElement.lang || undefined);
const statusOf = (m: RegistryMod) => (m.auditStatus === "blocked" ? "blocked" : m.verified ? "verified" : "unverified");

function sortMods(mods: RegistryMod[], sort: Sort): RegistryMod[] {
  const by: Record<Sort, (a: RegistryMod, b: RegistryMod) => number> = {
    downloads: (a, b) => b.downloads - a.downloads,
    likes: (a, b) => b.likes - a.likes || b.downloads - a.downloads,
    updated: (a, b) => time(b.updatedAt) - time(a.updatedAt),
    newest: (a, b) => time(b.createdAt ?? b.updatedAt) - time(a.createdAt ?? a.updatedAt),
    name: (a, b) => a.name.localeCompare(b.name),
  };
  return [...mods].sort((a, b) => by[sort](a, b) || a.name.localeCompare(b.name));
}

export function DiscoverView() {
  const { mods: installedMods, installLink, clearInstallLink, refreshMods } = useLauncher();
  const toast = useToast();
  const { t, tn } = useT();
  const [listing, setListing] = useState<RegistryListing | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [q, setQ] = useState("");
  const [kind, setKind] = useState<Kind>("");
  const [format, setFormat] = useState<Format>("");
  const [type, setType] = useState("");
  const [tags, setTags] = useState<string[]>([]);
  const [prefs, setPrefsState] = useState<Prefs>(loadPrefs);
  const [page, setPage] = useState(1);
  const [railOpen, setRailOpen] = useState(false);
  /** Which filter groups are open: like the site, a group starts open when it has a choice (Type always). */
  const [groups, setGroups] = useState(() => ({ format: false, type: true, audit: loadPrefs().audit !== "all", runtime: false, tags: false }));
  /** Every install reads the package and asks first; a finished one marks its card installed. */
  const registry = useRegistryInstall((m, r) =>
    setListing((l) => l && { ...l, mods: l.mods.map((x) => (x.slug === m.slug ? { ...x, installedVersion: r.installed.version, updateAvailable: false } : x)) }),
  );
  /** Native mods are built on this computer: their install opens the build dialog, which asks once for both. */
  const { installer } = useNativeInstall(registry);
  /** The mod whose page is open (by slug), over the list; the list keeps its filters and place underneath. */
  const [open, setOpen] = useState<string | null>(null);
  /** An installed mod's settings modal, opened from its page. */
  const [editing, setEditing] = useState<string | null>(null);
  const scroll = usePageScroll();

  // An avenue://install/... link: the registry's own entry for it (its audited version and SHA-256) is what the
  // player confirms, whatever the link says.
  useEffect(() => {
    if (!installLink) return;
    const link = installLink;
    clearInstallLink();
    api
      .resolveInstallLink(link.version ? `avenue://install/${link.slug}/${link.version}` : `avenue://install/${link.slug}`)
      .then(installer.request)
      .catch((e) => toast("bad", t("discover.link_invalid"), errText(e)));
  }, [installLink, clearInstallLink, toast, t]);
  const head = useRef<HTMLDivElement>(null);
  useStuck(head, 38);

  const setPrefs = (p: Partial<Prefs>) =>
    setPrefsState((old) => {
      const next = { ...old, ...p };
      savePrefs(next);
      return next;
    });

  const load = useMemo(
    () =>
      catalogLoader(api.fetchRegistryMods, (patch) => {
        if (patch.listing !== undefined) setListing(patch.listing);
        if (patch.error !== undefined) setError(patch.error);
        if (patch.loading !== undefined) setLoading(patch.loading);
      }),
    [],
  );

  // The registry searches server-side (`?q=`); debounce the typing (the Search key goes at once).
  useEffect(() => {
    const t = setTimeout(() => void load(q), q ? 250 : 0);
    return () => clearTimeout(t);
  }, [q, load]);

  // Any filter change goes back to the first page.
  useEffect(() => setPage(1), [q, kind, format, type, tags, prefs.audit, prefs.sort, prefs.perPage]);

  const all = useMemo(() => listing?.mods ?? [], [listing]);
  const shown = useMemo(
    () =>
      sortMods(
        all.filter(
          (m) =>
            (!format || m.format === format) &&
            (!type || m.type === type) &&
            (prefs.audit === "all" || (prefs.audit === "verified") === m.verified) &&
            (!kind || m.kind === kind) &&
            tags.every((tag) => m.tags.includes(tag)),
        ),
        prefs.sort,
      ),
    [all, format, type, prefs.audit, prefs.sort, kind, tags],
  );
  const results = catalogView(listing, error, shown.length, q);
  const pages = Math.max(1, Math.ceil(shown.length / prefs.perPage));
  const at = Math.min(page, pages);
  const visible = shown.slice((at - 1) * prefs.perPage, at * prefs.perPage);
  // The rail counts every mod, not only the ones the other filters let through (website/app/browse.py `run`).
  const count = (f: (m: RegistryMod) => boolean) => all.filter(f).length;
  const tagCounts = useMemo(() => {
    const n = new globalThis.Map<string, number>();
    for (const m of all) for (const tag of m.tags) n.set(tag, (n.get(tag) ?? 0) + 1);
    return n;
  }, [all]);
  const topTags = useMemo(() => {
    const top = [...tagCounts.entries()].sort((a, b) => b[1] - a[1]).slice(0, TOP_TAGS).map(([tag]) => tag);
    return [...top, ...tags.filter((tag) => !top.includes(tag))];
  }, [tagCounts, tags]);
  const filtered = !!format || !!type || prefs.audit !== "all" || !!kind || tags.length > 0;
  const resetFilters = () => {
    setFormat("");
    setType("");
    setKind("");
    setTags([]);
    setPrefs({ audit: "all" });
  };

  const openLink = (url: string | null, fallback: string) =>
    api.openUrl(url || fallback).catch((e) => toast("bad", t("discover.link_failed"), errText(e)));

  const offline = listing?.source === "preview";
  const cardProps = (m: RegistryMod): CardProps => ({
    mod: m,
    failed: installer.failed(m),
    onOpen: openLink,
    onPage: () => {
      scroll.enter();
      setOpen(m.slug);
    },
    action: <InstallAction mod={m} phase={installer.phase(m)} onInstall={() => void installer.request(m)} onPage={() => openLink(m.pageUrl, m.pageUrl)} />,
  });
  const opened = open ? all.find((m) => m.slug === open) : undefined;
  const installedOf = (id: string) => installedMods?.mods.find((x) => x.id === id) ?? null;

  /** One rail row (mods.html `rail_row`). */
  const row = (key: string, label: string, n: number, on: boolean, pick: () => void, ico?: string) => (
    <button key={key} type="button" className={cx("filter-row", on && "is-on")} aria-current={on ? "true" : undefined} onClick={pick}>
      {ico && <TypeIco type={ico} size={15} />}
      <span>{label}</span>
      <span className="count">{thousands(n)}</span>
    </button>
  );
  /** One collapsible group: the summary shows the group and its current choice. */
  const group = (key: keyof typeof groups, label: string, pick: string, set: boolean, body: ComponentChildren, title?: string) => (
    <details className="filter-group" open={groups[key]} onToggle={(e) => {
        const open = (e.currentTarget as HTMLDetailsElement).open;
        setGroups((g) => (g[key] === open ? g : { ...g, [key]: open }));
      }}>
      <summary title={title}>
        <span>{label}</span>
        <span className={cx("pick", set && "is-set")}>{pick}</span>
        <Ico name="chevron-down" size={13} className="chev" />
      </summary>
      {body}
    </details>
  );
  const pager = (
    <Pager
      page={at}
      pages={pages}
      onPage={setPage}
      label={{ at: t("discover.page_of", { page: at, pages }), prev: t("discover.prev"), next: t("discover.next"), nav: t("discover.page_of", { page: at, pages }) }}
    />
  );

  // The page of a mod covers the list without closing it: filters, folded groups and the sticky toolbar stay as
  // they were for the way back.
  return (
    <>
      {opened && (
        <div className="discover">
          <ModPage
            installed={installedOf(opened.id)}
            remote={opened}
            back={t("nav.discover")}
            onBack={() => {
              setOpen(null);
              scroll.leave();
            }}
            installer={installer}
            onEditSettings={() => setEditing(opened.id)}
            onOpenUrl={(url) => openLink(url, url)}
          />
        </div>
      )}
      <div className="discover" hidden={!!opened}>
      <PageHeader
        title={t("nav.discover")}
        subtitle={<ConnectionLine listing={listing} error={error} loading={loading} />}
        actions={
          <Button variant="ghost" onClick={() => load(q)} disabled={loading}>
            {loading ? t("discover.refreshing") : t("discover.refresh")}
          </Button>
        }
      />

      {offline && (
        <div className="mb-4 rounded-md border border-line-2 px-3.5 py-2.5 text-xs text-ink-2">
          {t("discover.offline_note")} <span className="text-ink-3">{listing?.offlineReason}</span>
        </div>
      )}

      <div className="av-ui browse">
        <aside className={cx("browse-sidebar", railOpen && "open")} aria-label={t("discover.filters")}>
          <button className="filters-toggle btn btn-sm" type="button" aria-expanded={railOpen} onClick={() => setRailOpen((o) => !o)}>
            <span className="btn-face">
              <Ico name="filter" size={15} />
              {t("discover.filters")}
            </span>
          </button>
          <nav className="filters">
            {group(
              "format",
              t("discover.format"),
              format ? t(format === "classic" ? "discover.format_classic" : "discover.format_avenue") : t("discover.format_any"),
              !!format,
              <div className="row-list">
                {row("", t("discover.format_any"), all.length, !format, () => setFormat(""))}
                {row("avenue", t("discover.format_avenue"), count((m) => m.format === "avenue"), format === "avenue", () => setFormat("avenue"))}
                {row("classic", t("discover.format_classic"), count((m) => m.format === "classic"), format === "classic", () => setFormat("classic"))}
              </div>,
            )}
            {group(
              "type",
              t("discover.type"),
              type ? t(`type.${type}` as Key) : t("discover.type_all"),
              !!type,
              <div className="row-list">
                {row("", t("discover.type_all"), all.length, !type, () => setType(""))}
                {MOD_TYPES.map((ty) => row(ty, t(`type.${ty}` as Key), count((m) => m.type === ty), type === ty, () => setType(ty), ty))}
              </div>,
            )}
            {group(
              "audit",
              t("discover.audit"),
              t(AUDIT_LABEL[prefs.audit]),
              prefs.audit !== "all",
              <div className="row-list">
                {AUDITS.map((v) =>
                  row(v, t(AUDIT_LABEL[v]), v === "all" ? all.length : count((m) => (v === "verified") === m.verified), prefs.audit === v, () => setPrefs({ audit: v })),
                )}
              </div>,
            )}
            {group(
              "runtime",
              t("mods.runtime"),
              kind ? t(RUNTIME[kind]) : t("discover.any_runtime"),
              !!kind,
              <div className="row-list">
                {row("", t("discover.any_runtime"), all.length, !kind, () => setKind(""))}
                {RUNTIMES.map((k) => row(k, t(RUNTIME[k]), count((m) => m.kind === k), kind === k, () => setKind(k)))}
              </div>,
            )}
            {topTags.length > 0 &&
              group(
                "tags",
                t("discover.tags"),
                tags.join(", "),
                tags.length > 0,
                <div className="tag-rail">
                  {topTags.map((tag) => {
                    const on = tags.includes(tag);
                    return (
                      <button
                        key={tag}
                        type="button"
                        className={cx("tag-chip", on && "is-on")}
                        aria-pressed={on}
                        onClick={() => setTags((ts) => (on ? ts.filter((x) => x !== tag) : [...ts, tag]))}
                      >
                        {tag}
                        <span className="count">{tagCounts.get(tag) ?? 0}</span>
                      </button>
                    );
                  })}
                </div>,
              )}
            {filtered && (
              <a className="reset-link" href="#" onClick={(e) => (e.preventDefault(), resetFilters())}>
                {t("discover.reset")}
              </a>
            )}
          </nav>
        </aside>

        <section className="browse-results" aria-label={tn("discover.count", shown.length)}>
          <div className="browse-head" ref={head}>
            <form
              className="searchbar"
              role="search"
              onSubmit={(e) => {
                e.preventDefault();
                void load(q);
              }}
            >
              <Ico name="search" size={16} />
              <input type="search" value={q} onInput={(e) => setQ(e.currentTarget.value)} placeholder={t("discover.search")} aria-label={t("discover.search")} spellcheck={false} />
              <button className="btn" type="submit">
                <span className="btn-face">{t("discover.search_go")}</span>
              </button>
            </form>

            <div className="browse-toolbar" aria-label={t("discover.sort")}>
              <div className="browse-toolbar-left">
                {pager}
                <p className="results-meta">
                  {tn("discover.count", shown.length)}
                  {q && ` ${t("discover.matching", { q })}`}
                </p>
              </div>
              <div className="browse-toolbar-right">
                <Menu<Sort>
                  label={t("discover.sort")}
                  current={t(`discover.sort_${prefs.sort}` as Key)}
                  ico="sort"
                  items={SORTS.map((s) => ({ value: s, text: t(`discover.sort_${s}` as Key), chosen: prefs.sort === s }))}
                  onPick={(v) => setPrefs({ sort: v })}
                />
                <Menu<number>
                  label={t("discover.per_page")}
                  current={prefs.perPage}
                  items={PAGE_SIZES.map((n) => ({ value: n, text: t("discover.per_n", { n }), chosen: prefs.perPage === n }))}
                  onPick={(v) => setPrefs({ perPage: v })}
                />
                <div className="seg" role="group" aria-label={t("discover.view")}>
                  {LAYOUTS.map((v) => (
                    <button
                      key={v}
                      type="button"
                      className={cx("seg-opt", prefs.layout === v && "is-on")}
                      aria-pressed={prefs.layout === v}
                      title={t(`discover.view_${v}`)}
                      onClick={() => setPrefs({ layout: v })}
                    >
                      <Ico name={v} size={15} />
                      <span className="vh">{t(`discover.view_${v}`)}</span>
                    </button>
                  ))}
                </div>
              </div>
            </div>
          </div>

          {results === "unreachable" ? (
            <div className="empty-state">
              <p>
                <strong>{t("discover.no_answer")}</strong>
              </p>
              <p data-selectable>{error}</p>
              <button className="btn btn-sm" type="button" onClick={() => load(q)}>
                <span className="btn-face">{t("discover.try_again")}</span>
              </button>
            </div>
          ) : results === "loading" ? (
            <div className="h-32" />
          ) : results === "results" ? (
            <>
              {prefs.layout === "list" ? (
                <div className="mod-lines">
                  {visible.map((m) => (
                    <ModLine key={m.slug} {...cardProps(m)} />
                  ))}
                </div>
              ) : (
                <div className="mod-grid">
                  {visible.map((m) => (
                    <ModCard key={m.slug} {...cardProps(m)} />
                  ))}
                </div>
              )}
              {pages > 1 && <div className="browse-foot">{pager}</div>}
            </>
          ) : results === "empty" ? (
            <div className="empty-state">
              <p>
                <strong>{t("discover.empty_catalog")}</strong>
              </p>
              <p>{t("discover.empty_catalog_hint")}</p>
            </div>
          ) : (
            <div className="empty-state">
              <p>
                <strong>{t("discover.no_match")}</strong>
              </p>
              <p>
                {filtered ? (
                  <a href="#" onClick={(e) => (e.preventDefault(), resetFilters())}>
                    {t("discover.reset")}
                  </a>
                ) : (
                  t("discover.try_other")
                )}
              </p>
            </div>
          )}
        </section>
      </div>

      </div>
      <div className="discover">
        {installer.dialog}
        <NativeBuildHost />
        <ModSettingsModal mod={installedMods?.mods.find((m) => m.id === editing) ?? null} onClose={() => setEditing(null)} onSaved={refreshMods} />
      </div>
    </>
  );
}

const AUDIT_LABEL: Record<Audit, Key> = { all: "discover.everything", verified: "discover.verified_only", unverified: "discover.unverified" };

function ConnectionLine({ listing, error, loading }: { listing: RegistryListing | null; error: string | null; loading: boolean }) {
  const { t, tn } = useT();
  if (loading && !listing) return <>{t("discover.connecting")}</>;
  if (error)
    return (
      <Status tone="bad" title={error}>
        {t("discover.unreachable")}
      </Status>
    );
  if (!listing) return null;
  if (listing.source === "preview")
    return (
      <Status tone="warn" title={listing.offlineReason}>
        {t("discover.preview")}
      </Status>
    );
  return (
    <span title={`${listing.registryUrl}${isNative ? "" : t("discover.dev_proxy")}`}>
      {tn("discover.connected", listing.count, { host: listing.registryUrl.replace(/^https?:\/\//, "") })}
    </span>
  );
}

type CardProps = { mod: RegistryMod; failed?: string; onOpen: (url: string | null, fallback: string) => void; onPage: () => void; action: ComponentChildren };

/** The name, opening the mod's page in the launcher; its ::after makes the whole card the link. */
function NameLink({ mod: m, onPage }: { mod: RegistryMod; onPage: () => void }) {
  const { t } = useT();
  return (
    <a
      className="mod-card-link"
      href={m.pageUrl}
      title={t("modpage.open", { name: m.name })}
      onClick={(e) => {
        e.preventDefault();
        onPage();
      }}
    >
      {m.name}
    </a>
  );
}

/** `ui.mod_by(m)`: "by" the creator, the small avatar and the name, linked to the profile. */
function ModBy({ mod: m, onOpen }: { mod: RegistryMod; onOpen: CardProps["onOpen"] }) {
  const { t } = useT();
  const name = m.creatorDisplayName || m.creatorUsername || m.authors.join(", ");
  if (!name) return null;
  const url = m.creatorProfileUrl ?? m.pageUrl;
  return (
    <span className="mod-by">
      {t("discover.by")}{" "}
      <a
        href={url}
        onClick={(e) => {
          e.preventDefault();
          onOpen(m.creatorProfileUrl, m.pageUrl);
        }}
      >
        <Avatar url={m.creatorAvatarUrl} />
        <span>{name}</span>
      </a>
      {m.creatorVerified && <Seal label={t("discover.creator_seal")} size={13} />}
    </span>
  );
}

function useFacts() {
  const { t, tn } = useT();
  const date = day;
  return {
    tags: (m: RegistryMod, n: number) => <ModTags tags={m.tags} n={n} more={(k) => tn("discover.more_tags", k)} />,
    downloads: (m: RegistryMod) => (
      <span title={tn("discover.downloads", m.downloads, { count: thousands(m.downloads) })}>
        <Ico name="download" size={14} />
        {thousands(m.downloads)}
      </span>
    ),
    updated: (m: RegistryMod) =>
      m.updatedAt && (
        <span title={t("discover.updated_on", { date: date(m.updatedAt) })}>
          <Ico name="clock" size={14} />
          {date(m.updatedAt)}
        </span>
      ),
    status: (m: RegistryMod) => (
      <StatusPill
        status={statusOf(m)}
        labels={{
          verified: [t("discover.status_verified"), t("discover.verified_title")],
          blocked: [t("discover.status_blocked"), t("discover.blocked_title")],
          unverified: [t("discover.status_unverified"), m.securityWarning || t("discover.unverified_title")],
        }}
      />
    ),
  };
}

/** `ui.mod_card(m)`: the icon (else the letters) with the type on it; the name, the creator, two tags on one line;
 *  downloads and the last update under a hairline. The body closes with what the mod may touch (its access badge;
 *  the full list is on its page) beside the install key, so the foot stays the site's. */
function ModCard({ mod: m, failed, onOpen, onPage, action }: CardProps) {
  const { t } = useT();
  const f = useFacts();
  return (
    <article className={cx("mod-card", statusOf(m) !== "verified" && "is-unverified")}>
      <div className="mod-card-media">
        <CardMedia mod={m} />
        {(MOD_TYPES as readonly string[]).includes(m.type) && (
          <span className="mod-type-badge">
            <TypeIco type={m.type} size={13} />
            {t(`type.${m.type}` as Key)}
          </span>
        )}
      </div>
      <div className="mod-card-body">
        <h3 className="mod-card-name">
          <NameLink mod={m} onPage={onPage} />
          {m.verified && <Seal label={t("discover.seal")} size={15} />}
        </h3>
        <ModBy mod={m} onOpen={onOpen} />
        {f.tags(m, 2)}
        <ModRelations dependencies={m.dependencies ?? []} conflicts={m.conflicts ?? []} />
        {failed && (
          <p className="mod-error" data-selectable>
            {failed}
          </p>
        )}
        <div className="mod-card-act">
          {m.format !== "classic" ? <AccessBadge kind={accessKindOf(m.kind, m.capabilities)} curated={m.verified} /> : <span />}
          <div className="mod-cta">{action}</div>
        </div>
      </div>
      <div className="mod-card-foot">
        {f.downloads(m)}
        {f.updated(m)}
      </div>
    </article>
  );
}

/** The card's picture: the mod's icon, or its letters (also when the icon does not load). */
function CardMedia({ mod: m }: { mod: RegistryMod }) {
  const [broken, setBroken] = useState(false);
  if (m.iconUrl && !broken) return <img src={m.iconUrl} alt="" width={256} height={256} loading="lazy" decoding="async" draggable={false} onError={() => setBroken(true)} />;
  return <ModIcon name={m.name} size={120} className="mod-card-letters" />;
}

/** `ui.mod_line(m)`: a 96 px icon, the name and version, the creator, one line of summary, then the facts; the
 *  install key at the end of the row. */
function ModLine({ mod: m, failed, onOpen, onPage, action }: CardProps) {
  const { t } = useT();
  const f = useFacts();
  return (
    <article className={cx("mod-line", statusOf(m) !== "verified" && "is-unverified")}>
      <ModIcon name={m.name} url={m.iconUrl} size={96} className="mod-line-icon" />
      <div className="mod-line-main">
        <div className="mod-line-title">
          <h3>
            <NameLink mod={m} onPage={onPage} />
          </h3>
          <span className="mono">{m.version}</span>
          <ModBy mod={m} onOpen={onOpen} />
        </div>
        <p className="mod-line-summary">{m.summary}</p>
        {m.format !== "classic" && <PermissionSummary kind={accessKindOf(m.kind, m.capabilities)} capabilities={m.capabilities} curated={m.verified} className="my-1.5" />}
        <ModRelations dependencies={m.dependencies ?? []} conflicts={m.conflicts ?? []} className="my-1.5" />
        <div className="mod-line-meta">
          {(MOD_TYPES as readonly string[]).includes(m.type) && (
            <span>
              <TypeIco type={m.type} size={14} />
              {t(`type.${m.type}` as Key)}
            </span>
          )}
          {f.tags(m, 3)}
          {f.downloads(m)}
          {f.updated(m)}
          <span>
            <Ico name="package" size={14} />
            {m.format === "classic" ? t("discover.format_classic") : t("discover.format_avenue")}
          </span>
          <span>
            <Ico name="chip" size={14} />
            {RUNTIME[m.kind] ? t(RUNTIME[m.kind]) : m.kind}
          </span>
          {f.status(m)}
        </div>
        {failed && (
          <p className="mod-error" data-selectable>
            {failed}
          </p>
        )}
      </div>
      <div className="mod-cta">{action}</div>
    </article>
  );
}
