// The one door to the backend. Inside Tauri every call is a `#[tauri::command]` of src-tauri/src/lib.rs; in a
// plain browser the same calls are served by mock.ts, and the registry is reached over HTTP (through the Vite
// proxy) or, when it is not running, from the preview catalog.

import { invoke as tauriInvoke, isTauri } from "@tauri-apps/api/core";
import { listen as tauriListen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open as openDialog } from "@tauri-apps/plugin-dialog";

import { accessKindOf } from "./components/Permissions";
import { createMock, DEFAULT_REGISTRY_URL, semverGt, sha256Hex } from "./mock";
import { fieldsFromWire, readModDetail, type RegistryModDetail, type WireModDetail } from "./modPage";
import type {
  AppliedUpdates,
  BuildEvent,
  BuildTicket,
  ConsentKind,
  EngineInstallProgress,
  EngineRollback,
  EngineStatus,
  StartupUpdateSummary,
  UpdateSelection,
  UpdateSettings,
  DeleteOutcome,
  Environment,
  ErrorReportsStatus,
  UpdateOffer,
  UpdatesInfo,
  SentReport,
  FolderKind,
  GameState,
  LaunchPreview,
  LauncherConfig,
  InstallLink,
  LogLine,
  ModList,
  NativeBuildSummary,
  NativeSourceInspection,
  PackageManifest,
  RegistryInstall,
  RegistryListing,
  RegistryMod,
  ToolchainProgress,
  ToolchainStatus,
  Values,
} from "./types";

const isCitymod = (path: string) => /\.citymod$/i.test(path);

/** True inside the desktop app. */
export const isNative = isTauri();

const mock = isNative ? null : createMock();

function invoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  return isNative ? tauriInvoke<T>(cmd, args) : mock!.invoke<T>(cmd, args);
}

function listen<T>(event: string, cb: (payload: T) => void): Promise<() => void> {
  if (isNative) return tauriListen<T>(event, (e) => cb(e.payload));
  return mock!.listen(event, cb as (p: unknown) => void);
}

/** Events emitted by src-tauri/src/launch.rs (`LOG_EVENT`, `STATE_EVENT`). */
export const EVENTS = {
  log: "avenue://log",
  state: "avenue://state",
  install: "avenue://install",
  reportSent: "avenue://error-report-sent",
  engineRollback: "avenue://engine-rollback",
  /** `install_engine`'s progress (`auto_update::EngineInstallProgress`). */
  engineInstall: "avenue://engine-install",
  /** A link opened while the launcher runs (macOS): it is waiting in `take_pending_install_link`. */
  installLink: "avenue://install-link",
  /** `native_build::BUILD_EVENT` and `TOOLCHAIN_EVENT`. */
  nativeBuild: "avenue://native-build",
  toolchain: "avenue://toolchain",
} as const;

/** Where a registry install is: the download, then the SHA-256 check and the copy into the mods folder. */
export type InstallPhase = "downloading" | "installing";

/** A Tauri command error (a `String`) or a thrown `Error`, as one line. */
export function errText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  return JSON.stringify(e);
}

// --- Browser-side registry client (the Tauri build uses src-tauri/src/registry.rs instead) -------------------

/** `GET /api/v1/mods` summary as the registry sends it (`website/app/views/*`). */
interface WireMod {
  slug: string;
  id: string;
  name: string;
  summary: string;
  kind: string;
  runtime: string;
  category: string;
  format?: string | null;
  type?: string | null;
  tags: string[];
  authors: string[];
  downloads: number;
  likes?: number;
  featured: boolean;
  icon_url?: string | null;
  cover_url?: string | null;
  created_at?: string | null;
  latest_version: string;
  sha256: string;
  size_bytes: number;
  api: string;
  status: string;
  updated_at: string | null;
  download_url: string;
  // Newer registries (all optional; `registry::WireMod`).
  verified?: boolean;
  audit_status?: string;
  security_warning?: string | null;
  curation_status?: string | null;
  original_author?: string | null;
  source_url?: string | null;
  immutable?: boolean;
  creator?: { username?: string; display_name?: string; verified?: boolean; is_verified_creator?: boolean; profile_url?: string; avatar_url?: string | null } | null;
  creator_username?: string | null;
  creator_display_name?: string | null;
  creator_verified?: boolean;
  creator_profile_url?: string | null;
  dependencies?: { id?: string; version?: string; settings?: Record<string, unknown> }[];
  conflicts?: string[];
  capabilities?: string[] | null;
  author?: string | { username?: string; name?: string; display_name?: string } | null;
}

/** `registry::safe_segment`. */
const safeSegment = (s: string) => s.length > 0 && s.length <= 100 && s !== "." && s !== ".." && /^[A-Za-z0-9._+-]+$/.test(s);
const isWebUrl = (u: string | null | undefined): u is string => !!u && /^https?:\/\//.test(u);

/** `registry::absolute_url`: absolute http(s) as is, `/path` joined to the registry, anything else dropped. */
function absoluteUrl(base: string, u: string | null | undefined): string | null {
  const v: string = u?.trim() ?? "";
  if (!v) return null;
  if (/^https?:\/\//.test(v)) return v;
  return v.startsWith("/") && !v.startsWith("//") ? `${base}${v}` : null;
}

/** `WireMod::is_verified`. */
function isVerified(w: WireMod): boolean {
  if (typeof w.verified === "boolean") return w.verified;
  const a = w.audit_status?.trim().toLowerCase();
  if (a === "verified" || a === "audited") return true;
  if (a === "unverified") return false;
  return w.status === "audited";
}

const trimmed = (s: string | null | undefined) => s?.trim() || null;

/** `registry::RegistryMod::from_wire`. */
function fromWire(w: WireMod, installed: string | null, base: string): RegistryMod {
  const verified = isVerified(w);
  const author = typeof w.author === "string" ? w.author : (w.author?.username ?? null);
  const username =
    [w.creator?.username, w.creator_username, author, w.authors?.[0]].map((s) => s?.trim().replace(/^@+/, "") ?? "").find(safeSegment) ?? null;
  const authorName = typeof w.author === "object" && w.author ? (w.author.name ?? w.author.display_name) : undefined;
  const displayName = [w.creator?.display_name, w.creator_display_name, authorName].map((s) => s?.trim() ?? "").find((s) => s.length > 0) ?? null;
  const profile = [w.creator?.profile_url, w.creator_profile_url].find(isWebUrl) ?? (username ? `${base}/u/${username}` : null);
  return {
    curationStatus: trimmed(w.curation_status),
    originalAuthor: trimmed(w.original_author),
    sourceUrl: [trimmed(w.source_url)].find(isWebUrl) ?? null,
    creatorRequestUrl: `${base}/creator-requests/new?mod=${w.slug}`,
    dependencies: (w.dependencies ?? [])
      .filter((d) => !!d.id)
      .map((d) => ({ id: d.id ?? "", version: d.version ?? "", settings: Object.fromEntries(Object.entries(d.settings ?? {}).map(([k, v]) => [k, typeof v === "string" ? v : JSON.stringify(v)])) })),
    conflicts: w.conflicts ?? [],
    capabilities: w.capabilities ?? null,
    verified,
    auditStatus: verified ? "verified" : "unverified",
    securityWarning: w.security_warning?.trim() || null,
    immutable: w.immutable ?? true,
    creatorUsername: username,
    creatorDisplayName: displayName,
    creatorVerified: w.creator?.verified ?? w.creator?.is_verified_creator ?? w.creator_verified ?? false,
    creatorAvatarUrl: absoluteUrl(base, w.creator?.avatar_url),
    creatorProfileUrl: profile,
    pageUrl: `${base}/mods/${w.slug}`,
    slug: w.slug,
    id: w.id,
    name: w.name,
    summary: w.summary ?? "",
    kind: w.kind,
    runtime: w.runtime ?? w.kind,
    category: w.category || w.type || "",
    format: w.format?.trim() === "classic" ? "classic" : "avenue",
    type: w.type?.trim() || w.category || "",
    tags: w.tags ?? [],
    authors: w.authors ?? [],
    downloads: w.downloads ?? 0,
    likes: w.likes ?? 0,
    featured: Boolean(w.featured),
    iconUrl: absoluteUrl(base, w.icon_url),
    coverUrl: absoluteUrl(base, w.cover_url),
    createdAt: w.created_at ?? null,
    version: w.latest_version,
    sha256: (w.sha256 ?? "").toLowerCase(),
    sizeBytes: w.size_bytes ?? 0,
    api: w.api ?? "",
    audited: verified,
    updatedAt: w.updated_at ?? null,
    downloadUrl: w.download_url ?? "",
    installedVersion: installed,
    updateAvailable: installed !== null && semverGt(w.latest_version, installed),
  };
}

// The registry's icons by mod id, remembered from the last listing so the Mods page can show the uploaded icon of
// an installed mod (a per-window convenience; without it the letter tile shows).
const ICONS_KEY = "avenue-mod-icons";
let icons: Record<string, string> = (() => {
  try {
    return JSON.parse(localStorage.getItem(ICONS_KEY) || "{}") as Record<string, string>;
  } catch {
    return {};
  }
})();
function rememberIcons(mods: RegistryMod[]) {
  icons = { ...icons };
  for (const m of mods) {
    if (m.iconUrl) icons[m.id] = m.iconUrl;
    else delete icons[m.id];
  }
  try {
    localStorage.setItem(ICONS_KEY, JSON.stringify(icons));
  } catch {
    /* the letter tile shows instead */
  }
}
/** The uploaded icon of a mod the registry listed, if any. */
export const registryIcon = (id: string): string | null => icons[id] ?? null;

const trimUrl = (u: string) => u.trim().replace(/\/+$/, "");

/** Where the browser can reach the registry: the Vite proxy for the local default (it sends no CORS headers),
 *  else the URL itself (works when that registry allows cross-origin reads). */
function browserBases(registryUrl: string): string[] {
  const url = trimUrl(registryUrl || DEFAULT_REGISTRY_URL);
  const viaProxy = import.meta.env.DEV || location.port === "4173";
  return url === DEFAULT_REGISTRY_URL && viaProxy ? ["/__registry", url] : [url];
}

async function fetchWithTimeout(url: string, ms = 4000): Promise<Response> {
  const ctl = new AbortController();
  const t = setTimeout(() => ctl.abort(), ms);
  try {
    return await fetch(url, { signal: ctl.signal });
  } finally {
    clearTimeout(t);
  }
}

/** The registry base that answered last, for the download. */
let liveBase: string | null = null;

async function browserRegistry(registryUrl: string, query: string): Promise<RegistryListing> {
  const url = trimUrl(registryUrl || DEFAULT_REGISTRY_URL);
  let lastError = "";
  for (const base of browserBases(url)) {
    try {
      const qs = query.trim() ? `?q=${encodeURIComponent(query.trim())}` : "";
      const r = await fetchWithTimeout(`${base}/api/v1/mods${qs}`);
      const type = r.headers.get("content-type") || "";
      if (!r.ok || !type.includes("json")) throw new Error(`${r.status} ${r.statusText}`);
      const body = (await r.json()) as { mods: WireMod[] };
      liveBase = base;
      const mods = body.mods.map((w) => fromWire(w, mock!.installedVersion(w.id), url));
      return { registryUrl: url, count: mods.length, mods, source: "live" };
    } catch (e) {
      lastError = errText(e);
    }
  }
  liveBase = null;
  const mods = await mock!.previewRegistry(query);
  return {
    registryUrl: url,
    count: mods.length,
    mods,
    source: "preview",
    offlineReason: `The registry at ${url} did not answer (${lastError || "no response"}). Showing the preview catalog.`,
  };
}

/** `GET /api/v1/mods/<slug>` through the base that answered the listing, else the preview catalog's own entry. */
async function browserDetail(slug: string): Promise<WireModDetail> {
  if (liveBase) {
    const r = await fetchWithTimeout(`${liveBase}/api/v1/mods/${encodeURIComponent(slug)}`);
    const type = r.headers.get("content-type") || "";
    if (!r.ok || !type.includes("json")) throw `the registry answered ${r.status} ${r.statusText}`;
    const body = (await r.json()) as WireModDetail;
    if (body.slug !== slug) throw `the registry answered for ${JSON.stringify(body.slug)}`;
    return body;
  }
  return mock!.previewDetail(slug);
}

const pause = (ms: number) => new Promise((r) => setTimeout(r, ms));

async function browserDownload(m: RegistryMod, expected: string, onPhase: (p: InstallPhase) => void): Promise<RegistryInstall> {
  onPhase("downloading");
  const want = expected.trim().toLowerCase();
  if (!/^[0-9a-f]{64}$/.test(want)) throw `"${expected}" is not a SHA-256 digest (64 hex digits)`;
  let bytes: ArrayBuffer | Uint8Array;
  let header: string | null;
  let meta = { id: m.id, name: m.name, version: m.version, kind: m.kind, summary: m.summary, authors: m.authors, schema: [] as never[], verified: m.verified };
  if (liveBase) {
    const r = await fetch(`${liveBase}/api/v1/mods/${encodeURIComponent(m.slug)}/versions/${encodeURIComponent(m.version)}/download`);
    if (!r.ok) throw `the registry answered ${r.status} ${(await r.text()).slice(0, 200)}`;
    header = r.headers.get("X-Avenue-SHA256");
    bytes = await r.arrayBuffer();
    // The browser cannot open the package: the installed mod gets the settings its registry page declares.
    const declared = await browserDetail(m.slug).then((d) => readModDetail(d).settings, () => []);
    meta = { ...meta, schema: fieldsFromWire(declared) as never[] };
  } else {
    const d = await mock!.previewDownload(m.slug, m.version);
    bytes = d.bytes;
    header = d.header;
    meta = { ...meta, schema: d.meta.schema as never[], capabilities: d.meta.capabilities ?? [] } as typeof meta;
    await pause(900); // the preview catalog answers at once; let the phases show
  }
  onPhase("installing");
  if (!liveBase) await pause(600);
  // Same order as registry::verify_and_install: the header, then the bytes, before anything is installed.
  if (header && header.toLowerCase() !== want) {
    throw `SHA-256 mismatch: the registry served ${header.toLowerCase()} but the audited listing says ${want}; nothing was installed`;
  }
  const actual = await sha256Hex(bytes);
  if (actual !== want) {
    throw `SHA-256 mismatch: the download is ${actual} but the audited package is ${want}; nothing was installed`;
  }
  const { path, list, enabled } = mock!.installVerified(meta);
  const size = bytes instanceof ArrayBuffer ? bytes.byteLength : bytes.length;
  return { installed: { id: m.id, name: m.name, version: m.version, kind: m.kind, path, sha256: actual, sizeBytes: size, replaced: [] }, list, enabled };
}

/** The preview of `inspect_registry_mod`. A browser cannot read a live package, so its permissions stay unknown. */
async function browserInspect(m: RegistryMod): Promise<PackageManifest> {
  let capabilities = m.capabilities ?? null;
  if (!liveBase) {
    const d = await mock!.previewDownload(m.slug, m.version);
    if ((await sha256Hex(d.bytes)) !== m.sha256) throw "SHA-256 mismatch: the download is not the audited package; nothing was installed";
    capabilities = d.meta.capabilities ?? [];
  }
  return {
    id: m.id,
    name: m.name,
    version: m.version,
    authors: m.authors,
    kind: m.kind,
    accessKind: accessKindOf(m.kind, capabilities),
    capabilities,
    hasSaveData: !!capabilities?.includes("persistence"),
    storageScope: [`Mods/${m.id}.citymod`, `ModSettings/${m.id}.toml`],
    dependencies: Object.fromEntries((m.dependencies ?? []).map((d) => [d.id, d.version])),
    pinned: Object.fromEntries((m.dependencies ?? []).map((d) => [d.id, d.settings])),
    conflicts: m.conflicts ?? [],
    consentKey: `${m.id}@${m.version}`,
  };
}

/** The last full listing (no search), for the page of an installed mod; and each mod's registry page, read once
 *  per version. */
let fullListing: Promise<RegistryListing> | null = null;
const details = new Map<string, Promise<RegistryModDetail>>();

/** `profile`: the profile whose mods the call reads or changes (the active one when left out). */
export const api = {
  detectEnvironment: () => invoke<Environment>("detect_environment"),
  listMods: (profile?: string) => invoke<ModList>("list_mods", { profile }),
  /** `set_mod_enabled`: on or off in one step. `confirmed`: the player answered the dialog a `needsConfirmation` mod asks. */
  setModEnabled: (id: string, enabled: boolean, profile?: string, confirmed = false) => invoke<ModList>("set_mod_enabled", { id, enabled, confirmed, profile }),
  /** `set_legacy_plugin_enabled`: moves a classic plugin between `Plugins/` and `PluginsDisabled/`. */
  setLegacyPluginEnabled: (name: string, enabled: boolean, profile?: string) => invoke<ModList>("set_legacy_plugin_enabled", { name, enabled, profile }),
  /** `reveal_legacy_plugin`: shows the plugin selected in Finder or Explorer. */
  revealLegacyPlugin: (name: string, enabled: boolean) => invoke<null>("reveal_legacy_plugin", { name, enabled }),
  saveModSettings: (id: string, values: Values, profile?: string) => invoke<Values>("save_mod_settings", { id, values, profile }),
  resetModSettings: (id: string, profile?: string) => invoke<Values>("reset_mod_settings", { id, profile }),
  /** `inspect_local_mod`: the manifest of a picked package, for the permissions dialog. Installs nothing. */
  inspectLocalMod: (path: string) => invoke<PackageManifest>("inspect_local_mod", { path }),
  /** `install_mod`: installs the package only if it still has the `consentKey` the player was shown. */
  installMod: (path: string, consentKey: string, profile?: string) => invoke<ModList>("install_mod", { path, consentKey, profile }),
  getLauncherConfig: () => invoke<LauncherConfig>("get_launcher_config"),
  saveLauncherConfig: (cfg: LauncherConfig) => invoke<LauncherConfig>("save_launcher_config", { cfg }),
  launchGame: (profileId?: string) => invoke<GameState>("launch_game", { profileId }),
  previewLaunch: (profileId?: string) => invoke<LaunchPreview>("preview_launch", { profileId }),
  stopGame: () => invoke<null>("stop_game"),
  gameState: () => invoke<GameState>("game_state"),
  openFolder: (kind: FolderKind) => invoke<null>("open_folder", { kind }),
  errorReportsStatus: () => invoke<ErrorReportsStatus>("error_reports_status"),
  /** The only call that changes an error reports consent. `noticeVersion` is the notice the player saw. */
  setErrorReportsConsent: (kind: ConsentKind | "both", granted: boolean, noticeVersion: number) =>
    invoke<ErrorReportsStatus>("set_error_reports_consent", { kind, granted, noticeVersion }),
  /** "Delete my data": local queue and history, the server's copies, then a new install id. */
  deleteErrorReportData: () => invoke<{ outcome: DeleteOutcome; status: ErrorReportsStatus }>("delete_error_report_data"),
  updatesInfo: () => invoke<UpdatesInfo>("updates_info"),
  checkEngineUpdate: () => invoke<UpdateOffer | null>("check_engine_update"),
  installEngineUpdate: () => invoke<{ version: string; removed: string[] }>("install_engine_update"),
  /** The first-run install of a launcher with no engine: the newest signed release, progress as `onEngineInstall`. */
  installEngine: () => invoke<{ version: string; removed: string[] }>("install_engine"),
  checkLauncherUpdate: () => invoke<UpdateOffer | null>("check_launcher_update"),
  installLauncherUpdate: (restart: boolean) => invoke<null>("install_launcher_update", { restart }),
  getUpdatePreferences: () => invoke<UpdateSettings>("get_update_preferences"),
  setUpdatePreferences: (prefs: UpdateSettings) => invoke<UpdateSettings>("set_update_preferences", { prefs }),
  /** Pins (`true`), unpins (`false`) or flips a mod's version. */
  togglePinMod: (id: string, pinned?: boolean) => invoke<UpdateSettings>("toggle_pin_mod", { id, pinned: pinned ?? null }),
  /** The startup check: engine, launcher and mods; installs what may install on its own, sorts the rest. */
  checkAllUpdates: () => invoke<StartupUpdateSummary>("check_all_updates"),
  /** The startup dialog's "Update now": only what the last check offered. */
  applySelectedUpdates: (selection: UpdateSelection) => invoke<AppliedUpdates>("apply_selected_updates", { selection }),
  skipUpdateVersion: (kind: "engine" | "launcher" | "mod", version: string, id?: string) => invoke<UpdateSettings>("skip_update_version", { kind, version, id: id ?? null }),
  engineStatus: () => invoke<EngineStatus>("engine_status"),
  rollbackEngineVersion: () => invoke<EngineStatus>("rollback_engine_version"),

  /** `open_url`: a registry page in the default browser (http/https only, like `launch::open_url`). */
  async openUrl(url: string): Promise<void> {
    if (!isWebUrl(url)) throw `refusing to open ${JSON.stringify(url)}: only http(s) links are opened`;
    if (isNative) return void (await invoke<null>("open_url", { url }));
    window.open(url, "_blank", "noopener,noreferrer");
  },

  /** `fetch_registry_mods`: the mods of the registry this build talks to (fixed at build time). */
  async fetchRegistryMods(query = ""): Promise<RegistryListing> {
    const load = async (): Promise<RegistryListing> => {
      if (isNative) {
        const listing = await invoke<RegistryListing>("fetch_registry_mods", { query: query || null });
        rememberIcons(listing.mods);
        return { ...listing, source: "live" };
      }
      const listing = await browserRegistry(DEFAULT_REGISTRY_URL, query);
      rememberIcons(listing.mods);
      return listing;
    };
    const p = load();
    if (!query.trim()) {
      fullListing = p;
      p.catch(() => fullListing === p && (fullListing = null));
    }
    return p;
  },

  /** The registry's entry for an installed mod id, from the last full listing (loaded once if none was). Null when
   *  the registry does not list it or does not answer. */
  async registryModById(id: string): Promise<RegistryMod | null> {
    try {
      const listing = await (fullListing ?? api.fetchRegistryMods());
      return listing.mods.find((m) => m.id === id) ?? null;
    } catch {
      return null;
    }
  },

  /** `fetch_registry_mod_detail`: what a mod's registry page adds to the listing (the settings its latest version
   *  declares, its licence). Read once per slug and version. */
  fetchRegistryModDetail(slug: string, version: string): Promise<RegistryModDetail> {
    const key = `${slug}@${version}`;
    let p = details.get(key);
    if (!p) {
      p = (isNative ? invoke<WireModDetail>("fetch_registry_mod_detail", { slug }) : browserDetail(slug)).then(readModDetail);
      p.catch(() => details.delete(key));
      details.set(key, p);
    }
    return p;
  },

  /** `take_pending_install_link`: the `avenue://install/<slug>/<version>` link the launcher was started with, once. */
  takePendingInstallLink: () => (isNative ? invoke<InstallLink | null>("take_pending_install_link") : Promise.resolve(null)),

  /** `resolve_install_link`: the registry's own entry (version, SHA-256) for a link; the link's numbers are never trusted. */
  resolveInstallLink: (url: string) => invoke<RegistryMod>("resolve_install_link", { url }),

  /** `inspect_registry_mod`: the checked package's manifest, for the permissions dialog. Installs nothing. */
  inspectRegistryMod(m: RegistryMod): Promise<PackageManifest> {
    if (!isNative) return browserInspect(m);
    return invoke<PackageManifest>("inspect_registry_mod", { slug: m.slug, id: m.id, version: m.version, expectedSha256: m.sha256 });
  },

  /** `download_registry_mod`: downloads one audited version and installs it only if its SHA-256 matches. */
  async downloadRegistryMod(m: RegistryMod, inspectToken: string | undefined, onPhase: (p: InstallPhase) => void = () => {}): Promise<RegistryInstall> {
    if (isNative) {
      if (!inspectToken) throw "this package was not inspected: ask again";
      const un = await listen<{ slug: string; phase: InstallPhase }>(EVENTS.install, (p) => { if (p.slug === m.slug) onPhase(p.phase); });
      try {
        return await invoke<RegistryInstall>("download_registry_mod", { slug: m.slug, id: m.id, version: m.version, expectedSha256: m.sha256, inspectToken });
      } finally {
        un();
      }
    }
    return browserDownload(m, m.sha256, onPhase);
  },

  // Native mods built on this computer. A build runs in the backend: `startNativeBuild` answers at once with a
  // ticket and the progress arrives through `onNativeBuild` until `done`, `failed` or `cancelled`.
  nativeToolchainStatus: () => invoke<ToolchainStatus>("native_toolchain_status"),
  /** Downloads Rust for Avenue only; call it only after the player asked for it. */
  installManagedToolchain: () => invoke<ToolchainStatus>("install_managed_toolchain"),
  /** Downloads the source and checks its signature and policy; builds nothing. */
  inspectNativeSource: (id: string, version: string) => invoke<NativeSourceInspection>("inspect_native_source", { id, version }),
  /** Builds the inspected source; call it only after the player accepted native code. */
  startNativeBuild: (token: string) => invoke<BuildTicket>("start_native_build", { token }),
  /** `false`: the build had already ended. */
  cancelNativeBuild: (buildId: number) => invoke<boolean>("cancel_native_build", { buildId }),
  /** The end of a build's log, of a running build or of a cached one. */
  nativeBuildLog: (of: { buildId: number } | { digest: string }) =>
    invoke<string>("native_build_log", { buildId: "buildId" in of ? of.buildId : null, digest: "digest" in of ? of.digest : null }),
  listNativeBuilds: () => invoke<NativeBuildSummary[]>("list_native_builds"),
  removeNativeBuild: (digest: string) => invoke<null>("remove_native_build", { digest }),
  onNativeBuild: (cb: (e: BuildEvent) => void) => listen<BuildEvent>(EVENTS.nativeBuild, cb),
  onToolchain: (cb: (p: ToolchainProgress) => void) => listen<ToolchainProgress>(EVENTS.toolchain, cb),

  onLog: (cb: (l: LogLine) => void) => listen<LogLine>(EVENTS.log, cb),
  onState: (cb: (s: GameState) => void) => listen<GameState>(EVENTS.state, cb),
  onReportSent: (cb: (r: SentReport) => void) => listen<SentReport>(EVENTS.reportSent, cb),
  /** The updated engine failed its first start and the launcher went back to the previous version. */
  onEngineRollback: (cb: (r: EngineRollback) => void) => listen<EngineRollback>(EVENTS.engineRollback, cb),
  onEngineInstall: (cb: (p: EngineInstallProgress) => void) => listen<EngineInstallProgress>(EVENTS.engineInstall, cb),
  onInstallLink: (cb: () => void) => listen<null>(EVENTS.installLink, () => cb()),

  /** A `.citymod` to install, through the native open dialog (`tauri-plugin-dialog`). */
  async pickCitymod(): Promise<string | null> {
    if (!isNative) return mock!.pickCitymod();
    const r = await openDialog({ title: "Install a .citymod package", multiple: false, directory: false, filters: [{ name: "Avenue mod package", extensions: ["citymod"] }] });
    return typeof r === "string" ? r : null;
  },

  /** `.citymod` files dropped on the window, in the desktop app (the browser preview has no file paths). */
  async onCitymodDrop(cb: (paths: string[]) => void, hover: (over: boolean) => void = () => {}): Promise<() => void> {
    if (!isNative) return () => {};
    return getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload;
      if (p.type === "enter") hover(p.paths.some(isCitymod));
      else if (p.type === "leave") hover(false);
      else if (p.type === "drop") {
        hover(false);
        const paths = p.paths.filter(isCitymod);
        if (paths.length) cb(paths);
      }
    });
  },

  async pickFolder(title: string): Promise<string | null> {
    if (!isNative) return mock!.pickFolder(title);
    const r = await openDialog({ title, directory: true, multiple: false });
    return typeof r === "string" ? r : null;
  },

  async pickFile(title: string): Promise<string | null> {
    if (!isNative) return mock!.pickFile(title);
    const r = await openDialog({ title, directory: false, multiple: false });
    return typeof r === "string" ? r : null;
  },

  /** Preview only: makes the mock engine crash, to show the report path (a no-op without consent). */
  simulateCrash() {
    mock?.simulateCrash();
  },

  /** Clears the browser preview's saved state. */
  resetPreview() {
    mock?.reset();
  },
};
