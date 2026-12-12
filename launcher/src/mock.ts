// Browser preview backend: answers every command of src-tauri/src/lib.rs with the same shapes, from an
// in-memory model saved in localStorage. The linked mods are the repository's real ones (mods/*/mod.toml and the
// settings their `register` declares); the WASM package and the preview registry catalog exist only here.

import type {
  AppliedMod,
  AppliedUpdates,
  BuildEvent,
  ConfirmReason,
  ConsentKind,
  ConsentState,
  ConsentStatus,
  Environment,
  ErrorReport,
  ErrorReportsStatus,
  Field,
  GameState,
  LaunchPreview,
  LauncherConfig,
  LegacyPlugin,
  LogLevel,
  LogLine,
  ModInfo,
  ModList,
  ModOrigin,
  NativeBuildProgress,
  NativeBuildSummary,
  Profile,
  RegistryMod,
  SentReport,
  SettingValue,
  StartupUpdateSummary,
  ToolchainStatus,
  UpdateSelection,
  UpdateSettings,
  UpdatesInfo,
  Values,
} from "./types";
import { displayEnv, profileEnv } from "./launchEnv";
import { defaultProfiles, normalizeProfiles } from "./profiles";
import { accessKindOf } from "./components/Permissions";

const STORE_KEY = "avenue-launcher-preview-v3";
/** `config::LANGUAGES`. */
const LANGUAGE_CODES = ["en", "es", "pt-BR", "ru", "zh-CN", "de"];
const HOME = "/Users/you";
const DATA = `${HOME}/Library/Application Support`;
const MODS_DIR = `${DATA}/dev.avenue4.launcher/Mods`;
const ENGINE_SETTINGS = `${DATA}/dev.avenue4.launcher/ModSettings`;
const PROFILES_DIR = `${DATA}/dev.avenue4.launcher/LauncherProfiles`;
const GAME_DATA = `${DATA}/Steam/steamapps/common/SimCity 4 Deluxe/Sim City 4 Deluxe Edition.app/Contents/GameData`;
const REPO = `${HOME}/Development/simcity4-rust`;
export const DEFAULT_REGISTRY_URL = "http://127.0.0.1:8000";
const DAT_FILES = ["SimCity_1.dat", "SimCity_2.dat", "SimCity_3.dat", "SimCity_4.dat", "SimCity_5.dat", "EP1.dat", "Sound.dat", "Intro.dat"];

type CatalogMod = Omit<ModInfo, "accessKind" | "capabilities" | "hasSaveData" | "storageScope" | "trustKey" | "consented" | "consentMissing" | "enabled" | "trusted" | "needsTrust" | "origin" | "curated" | "needsConfirmation" | "missingDependencies" | "buildOk" | "notBuilt" | "values" | "settingsFile" | "settingsIssues" | "package"> & {
  capabilities?: string[];
  /** Where an installed package came from; a linked mod is always built in. */
  origin?: ModOrigin;
};

/** The manifests of mods/autosave and mods/visual_clarity, and the settings they register. */
const CATALOG: CatalogMod[] = [
  {
    id: "autosave",
    name: "Auto-Save",
    version: "0.1.0",
    authors: ["Avenue"],
    description: "Saves the open city every few game months.",
    api: "1.0",
    kind: "native",
    dependencies: {},
    conflicts: [],
    nativeBuild: "0.1.0",
    source: { type: "linked", path: `${REPO}/mods/autosave` },
    schemaSource: "known",
    schema: [
      { key: "interval_months", label: "Months between auto-saves", type: "int", default: 6, min: 1, max: 120 },
      { key: "show_toast", label: "Show notification on auto-save", type: "bool", default: true },
    ],
  },
  {
    id: "visual_clarity",
    name: "Visual Clarity (Sharpen & Anisotropic Filtering)",
    version: "0.1.0",
    authors: ["Avenue"],
    description: "Optional modern clarity enhancements: Contrast-Adaptive Sharpening (CAS) and anisotropic texture filtering (up to 16x). Off by default so vanilla Avenue matches the original game's look.",
    api: "1.0",
    kind: "native",
    dependencies: {},
    conflicts: [],
    nativeBuild: "0.1.0",
    source: { type: "linked", path: `${REPO}/mods/visual_clarity` },
    schemaSource: "known",
    schema: [
      { key: "cas_sharpen", label: "Contrast-Adaptive Sharpening", type: "bool", default: true },
      { key: "cas_strength", label: "Sharpening strength (%)", type: "int", default: 35, min: 0, max: 100 },
      { key: "anisotropy", label: "Anisotropic filtering", type: "int", default: 8, min: 1, max: 16 },
    ],
  },
  {
    id: "transit_heatmap",
    name: "Transit Heatmap (preview sample)",
    version: "0.3.2",
    authors: ["preview"],
    description: "A sample sandboxed package that exists only in the browser preview, to show a WASM mod with every setting type.",
    api: "1.0",
    kind: "wasm",
    dependencies: {},
    conflicts: [],
    nativeBuild: null,
    source: { type: "archive", path: `${MODS_DIR}/transit_heatmap.citymod` },
    origin: "verified",
    schemaSource: "known",
    schema: [
      { key: "overlay", label: "Show the overlay", type: "bool", default: true },
      { key: "opacity", label: "Overlay opacity", type: "float", default: 0.6, min: 0.1, max: 1.0 },
      { key: "palette", label: "Palette", type: "choice", default: 1, options: ["mono", "dusk", "thermal"] },
      { key: "refresh_days", label: "Refresh every (days)", type: "int", default: 7, min: 1, max: 30 },
      { key: "legend_title", label: "Legend title", type: "text", default: "Riders" },
    ],
  },
];

/** A picked file in the preview is content, or native code when its name says "native" (to show that question). */
const sideloadKind = (file: string) => (/native/i.test(file) ? "native" : "content");

/** Classic plugins copied by hand into the preview's `Plugins` folder (`mods::legacy_plugins`), in the backend's
 *  order: by name in upper case. */
const LEGACY_PLUGINS: Omit<LegacyPlugin, "path" | "enabled">[] = [
  { name: "custom_park.SC4Lot", isDir: false, files: 1, size: 48_128 },
  { name: "Seasonal Trees", isDir: true, files: 14, size: 18_874_368 },
  { name: "terrain_textures.dat", isDir: false, files: 1, size: 6_291_456 },
];

const PROBLEMS = [
  { path: `${MODS_DIR}/my_wip_mod`, message: "an unpacked mod folder: the engine loads only .citymod packages (zip the folder's files)" },
];

/** The preview registry: what `GET /api/v1/mods` would list. Each package's bytes are generated here, so the
 *  SHA-256 shown is the real digest of what "downloads" and the install path verifies it for real. The
 *  verification and creator fields are filled in by `previewRegistry` the way `registry::RegistryMod::from_wire`
 *  derives them. */
type Derived = "sha256" | "installedVersion" | "updateAvailable" | "audited" | "verified" | "auditStatus" | "securityWarning" | "immutable" | "creatorUsername" | "creatorDisplayName" | "creatorVerified" | "creatorAvatarUrl" | "creatorProfileUrl" | "pageUrl" | "category" | "likes" | "iconUrl" | "coverUrl" | "createdAt" | "format";
interface PreviewPackage extends Omit<RegistryMod, Derived> {
  format?: "avenue" | "classic";
  likes?: number;
  icon?: string;
  cover?: string;
  createdAt?: string;
  /** Serves bytes that do not match the listed digest, to show the refusal. */
  tampered?: boolean;
  /** Defaults to verified. */
  verified?: boolean;
  securityWarning?: string;
  creator: { username: string; displayName: string; verified: boolean };
  schema: Field[];
  description: string;
}

const AVENUE_TEAM = { username: "avenue", displayName: "Avenue Team", verified: true };

const PREVIEW_REGISTRY: PreviewPackage[] = [
  {
    slug: "visual-clarity", id: "visual_clarity", name: "Visual Clarity", kind: "native", runtime: "Native Verified",
    summary: "Contrast-adaptive sharpening and anisotropic texture filtering, off by default.",
    description: CATALOG[1].description, type: "graphics", tags: ["sharpening", "filtering"],
    authors: ["avenue"], creator: AVENUE_TEAM, downloads: 27_380, featured: true, version: "0.1.1", sizeBytes: 412_880, api: "1.0",
    updatedAt: "2026-11-29T18:20:00Z", downloadUrl: "", capabilities: [], schema: CATALOG[1].schema, likes: 1_204, icon: "road", createdAt: "2026-09-02T10:00:00Z",
  },
  {
    slug: "autosave", id: "autosave", name: "Auto-Save", kind: "native", runtime: "Native Verified",
    summary: "Saves the open city every few game months, with an optional notification.",
    description: CATALOG[0].description, type: "utilities", tags: ["save", "utility"],
    authors: ["avenue"], creator: AVENUE_TEAM, downloads: 8_904, featured: false, version: "0.1.0", sizeBytes: 188_112, api: "1.0",
    updatedAt: "2026-11-20T11:00:00Z", downloadUrl: "", schema: CATALOG[0].schema,
  },
  {
    slug: "transit-heatmap", id: "transit_heatmap", name: "Transit Heatmap", kind: "wasm", runtime: "WASM Sandboxed",
    summary: "Ridership overlay for bus, rail and subway lines, recomputed every few in-game days.",
    description: "Ridership overlay for bus, rail and subway lines.", type: "interface", tags: ["transit", "overlay"],
    authors: ["avenue-community"], creator: { username: "avenue-community", displayName: "Avenue Community", verified: true },
    downloads: 18420, featured: true, version: "0.4.0", sizeBytes: 182_314, api: "1.0",
    updatedAt: "2026-11-24T10:12:00Z", downloadUrl: "", capabilities: ["sim-read", "ui", "camera"], schema: CATALOG[2].schema, likes: 842, icon: "heat", cover: "heat", createdAt: "2026-10-11T10:00:00Z",
  },
  {
    slug: "harbor-district-pack", id: "harbor_district_pack", name: "Harbor District Pack", kind: "content", runtime: "Content",
    summary: "Thirty waterfront lots for industrial seaports: container cranes, warehouses and fish markets.",
    description: "Waterfront industrial lots.", type: "buildings", tags: ["industry", "waterfront"],
    authors: ["portside_builds"], creator: { username: "portside_builds", displayName: "Portside Builds", verified: false },
    downloads: 1_204, featured: false, version: "0.3.0", sizeBytes: 9_640_221, api: "1.0",
    updatedAt: "2026-11-30T21:40:00Z", downloadUrl: "", schema: [], verified: false,
    securityWarning: "Not reviewed by the Avenue team yet. Only the automatic upload checks ran on this package.",
  },
  {
    slug: "skyline-props", id: "skyline_props", name: "Skyline Props", kind: "content", runtime: "Content",
    summary: "Forty hand-made rooftop props: water towers, antennas and neon signs for tall downtown lots.",
    description: "Rooftop props for downtown lots.", type: "buildings", tags: ["props", "downtown"],
    authors: ["mira.k"], creator: { username: "mira.k", displayName: "Mira K.", verified: true },
    downloads: 9311, featured: false, version: "1.2.0", sizeBytes: 4_812_002, api: "1.0",
    updatedAt: "2026-11-18T08:30:00Z", downloadUrl: "", schema: [], likes: 377, cover: "skyline", createdAt: "2026-08-21T10:00:00Z",
  },
  {
    slug: "budget-advisor-plus", id: "budget_advisor_plus", name: "Budget Advisor Plus", kind: "wasm", runtime: "WASM Sandboxed",
    summary: "Explains each line of the monthly budget and warns two months before a deficit.",
    description: "Budget explanations and deficit warnings.", type: "gameplay", tags: ["budget", "advisor"],
    authors: ["ledger"], creator: { username: "ledger", displayName: "Ledger", verified: false },
    downloads: 6120, featured: false, version: "0.9.1", sizeBytes: 96_440, api: "1.0",
    updatedAt: "2026-11-02T16:45:00Z", downloadUrl: "", capabilities: ["sim-read", "ui", "input"],
    schema: [
      { key: "warn_months", label: "Warn this many months ahead", type: "int", default: 2, min: 1, max: 6 },
      { key: "verbose", label: "Explain every line", type: "bool", default: false },
    ],
    likes: 158,
  },
  {
    slug: "tampered-mirror-demo", id: "tampered_mirror_demo", name: "Tampered Mirror (preview demo)", kind: "wasm", runtime: "WASM Sandboxed",
    summary: "Preview only: its download does not match the published SHA-256, so the install is refused.",
    description: "Shows the SHA-256 refusal.", type: "utilities", tags: ["demo"],
    authors: ["preview"], creator: { username: "preview", displayName: "Preview", verified: false },
    downloads: 0, featured: false, version: "1.0.0", sizeBytes: 2048, api: "1.0",
    updatedAt: "2026-11-30T09:00:00Z", downloadUrl: "", tampered: true, schema: [],
  },
  ...classic("sandstone-terrain", "Sandstone Terrain", "textures", "lotsmith", "Lotsmith", "Warm desert terrain and beach textures that replace the default grass.", 14_210, 611, ["terrain", "desert"]),
  ...classic("network-addon-lite", "Network Addon Lite", "networks", "nam-crew", "NAM Crew", "Diagonal avenues, turn lanes and roundabouts for the classic road tools.", 52_008, 2_930, ["roads", "intersections", "avenues", "highways"], true),
  ...classic("river-valley-map", "River Valley", "maps", "atlas", "Atlas", "A 4×4 region with a wide river, two deltas and room for a port city.", 3_402, 120, ["region", "river"]),
  ...classic("prop-library-vol-1", "Prop Library Vol. 1", "libraries", "lotsmith", "Lotsmith", "Shared props and textures other lots depend on. Install it before the lots that need it.", 22_901, 214, ["dependency", "props"], true),
  ...classic("night-lights", "Night Lights", "graphics", "lumen", "Lumen", "Warmer street lights and lit windows after dark.", 7_715, 402, ["night", "lighting"]),
  ...classic("menu-tweaks", "Menu Tweaks", "interface", "ledger", "Ledger", "Larger query panels and a cleaner budget window.", 1_980, 77, ["ui"]),
];

/** A classic SimCity 4 plugin of the preview catalog (`format = "classic"`). */
function classic(slug: string, name: string, type: string, user: string, display: string, summary: string, downloads: number, likes: number, tags: string[], verified = false): PreviewPackage[] {
  return [
    {
      slug, id: slug.replace(/-/g, "_"), name, kind: "content", runtime: "Content", format: "classic", summary, description: summary, type, tags,
      authors: [user], creator: { username: user, displayName: display, verified }, downloads, likes, featured: false, version: "1.0.0",
      sizeBytes: 3_200_000, api: "", updatedAt: "2026-10-30T12:00:00Z", createdAt: "2026-07-01T12:00:00Z", downloadUrl: "", schema: [],
    },
  ];
}

/** Uploaded icons and covers of the preview catalog, drawn inline (the preview has no image server). */
const svg = (body: string, w = 64, h = 64) => `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${w} ${h}">${body}</svg>`)}`;
const PREVIEW_IMAGES: Record<string, string> = {
  road: svg('<rect width="64" height="64" fill="#24303a"/><path d="M26 0h12l6 64H20z" fill="#3b444d"/><path d="M31 4h2v8h-2zM31 20h2v8h-2zM31 36h2v8h-2zM31 52h2v8h-2z" fill="#f5b120"/><circle cx="46" cy="18" r="7" fill="#e5675f"/>'),
  heat: svg('<defs><radialGradient id="g" cx=".4" cy=".45" r=".6"><stop offset="0" stop-color="#ffd25e"/><stop offset=".45" stop-color="#e0622a"/><stop offset="1" stop-color="#2a1745"/></radialGradient></defs><rect width="64" height="64" fill="url(#g)"/><path d="M8 50 26 30l12 10 18-22" fill="none" stroke="#fff" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"/>'),
  "cover:heat": svg('<defs><linearGradient id="g" x1="0" x2="1"><stop offset="0" stop-color="#2a1745"/><stop offset=".6" stop-color="#b3421f"/><stop offset="1" stop-color="#ffcc55"/></linearGradient></defs><rect width="320" height="160" fill="url(#g)"/><path d="M0 120 70 80l50 25 70-60 60 30 70-40" fill="none" stroke="#fff3" stroke-width="10"/>', 320, 160),
  "cover:skyline": svg('<rect width="320" height="160" fill="#1b2433"/><path d="M0 160V96h30V70h26v40h20V50h34v60h18V84h24V40h30v70h22V76h28v34h22V64h26v96z" fill="#0d121a"/><circle cx="260" cy="34" r="12" fill="#f5d27a"/>', 320, 160),
};

const enc = new TextEncoder();
const pause = (ms: number) => new Promise((r) => setTimeout(r, ms));
const packageBytes = (p: PreviewPackage) => enc.encode(`avenue-preview-package\n${p.slug}@${p.version}\n${p.summary}\n`);

export async function sha256Hex(bytes: ArrayBuffer | Uint8Array): Promise<string> {
  const buf = await crypto.subtle.digest("SHA-256", bytes as BufferSource);
  return [...new Uint8Array(buf)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

/** `logs::classify`, for the preview: a `[LEVEL]` tag wins, else the words of the line; the subsystem is a leading
 *  `[name]`, else `engine`. */
function classifyPreview(line: string): Pick<LogLine, "level" | "target" | "message"> {
  const tagged = /^\s*\[(DEBUG|INFO|WARN|ERROR|DANGER)\]\s*(.*)$/.exec(line);
  const rest = tagged ? tagged[2] : line.replace(/^avenue: /, "");
  const named = /^\[([A-Za-z0-9_.:-]{1,24})\]\s*(.*)$/.exec(rest);
  const target = named ? named[1].toLowerCase() : "engine";
  const message = named ? named[2] : rest;
  if (tagged) return { level: tagged[1].toLowerCase() as LogLevel, target, message };
  // "0 errors" and "no warnings" are not problems.
  const l = line.toLowerCase().replace(/\b(0|no|zero|without) (errors?|warnings?|failures?)\b/g, "");
  const level: LogLevel = /\b(panic|panicked|fatal|refused|refusing|tampered|corrupt\w*|blocked|segfault|sigsegv|sigabrt)\b/.test(l)
    ? "danger"
    : /não portado|not ported|\[radio\]|playing voices/.test(l)
      ? "debug"
      : /\b(error|errors|failed|failure|cannot)\b|could not/.test(l)
        ? "error"
        : /\b(warn|warning|warnings|skipping|fallback|missing)\b|falling back/.test(l)
          ? "warn"
          : "info";
  return { level, target, message };
}

function defaultConfig(): LauncherConfig {
  return {
    version: 3,
    binaryPath: null,
    gameDataDir: null,
    modsDir: null,
    realUserDir: false,
    activeProfile: "enhanced",
    profiles: defaultProfiles(),
    display: { windowMode: "fullscreen", resolution: "auto", width: null, height: null, customResolution: false, vsync: false, maxFps: 0, originalFpsCap: false, mute: false, skipIntro: false, fpsHud: "off" },
    extraArgs: "",
    extraEnv: [],
    whilePlaying: "keep",
    updates: { keepTwoEngines: true, autoUpdateMods: false, autoUpdateModsVerifiedOnly: true, autoUpdateEngine: true, autoUpdateLauncher: false, pinnedMods: [] },
  };
}

/** `Updates::normalize`: the old single switch becomes the engine and launcher switches. */
function normalizeUpdates(u: Partial<UpdateSettings> & { autoInstall?: boolean }): UpdateSettings {
  const { autoInstall, ...rest } = u;
  const out: UpdateSettings = { ...defaultConfig().updates, ...rest };
  if (autoInstall) out.autoUpdateEngine = out.autoUpdateLauncher = true;
  out.pinnedMods = [...new Set(out.pinnedMods ?? [])].filter((id) => /^[a-z0-9_]+$/.test(id)).sort();
  return out;
}

/** `LauncherConfig::normalize`: the profiles' rules (`profiles.ts`), empty paths unset, known values only. */
function normalize(c: LauncherConfig) {
  ({ profiles: c.profiles, active: c.activeProfile } = normalizeProfiles(c.profiles ?? [], c.activeProfile));
  for (const k of ["binaryPath", "gameDataDir", "modsDir"] as const) if (typeof c[k] === "string" && !c[k]!.trim()) c[k] = null;
  // A code the launcher does not have means "not chosen yet".
  if (!c.language || (c.language !== "system" && !LANGUAGE_CODES.includes(c.language))) delete c.language;
  delete (c as { registryUrl?: unknown }).registryUrl;
  c.whilePlaying = (["keep", "minimize", "hide"] as const).includes(c.whilePlaying) ? c.whilePlaying : "keep";
  c.updates = normalizeUpdates(c.updates ?? {});
  c.version = 3;
}

const defaultValue = (f: Field): SettingValue => (f.type === "choice" ? f.options[f.default] : f.default);
const sanitize = (id: string) => (id || "profile").toLowerCase().replace(/[^a-z0-9_-]/g, "-");

interface Folder {
  enabled: string[];
  trusted: string[];
  values: Record<string, Values>;
}

/** `error_reports::ConsentRecord` (`[crashReports]` / `[launcherReports]` of the config file). */
interface ConsentRecord {
  consent: string;
  answeredAt: string;
  noticeVersion: number;
  installId?: string;
}

interface Store {
  config: LauncherConfig;
  folders: Record<string, Folder>;
  installed: CatalogMod[];
  /** Kept apart from `config` like the backend keeps them apart from what the window saves. */
  consent?: Partial<Record<ConsentKind, ConsentRecord | null>>;
  reportQueue?: ErrorReport[];
  reportsSent?: SentReport[];
  /** `error_reports::Store::keys`: install id → delete secret. */
  deleteKeys?: Record<string, string>;
  /** The preview's installed engine and launcher versions (`updates.rs`). */
  engineVersion?: string;
  /** `Engine/previous`: what a rollback goes back to. */
  previousEngineVersion?: string;
  launcherVersion?: string;
  /** Mod id -> the version an update installed in the preview. */
  modVersions?: Record<string, string>;
  /** Legacy plugins the player moved to `PluginsDisabled/` in the preview. */
  legacyOff?: string[];
}

/** The newer versions the preview registry offers for the bundled mods. */
const PREVIEW_MOD_UPDATES: { id: string; to: string; addedCapabilities: string[]; verified: boolean; summary: string }[] = [
  { id: "transit_heatmap", to: "0.4.0", addedCapabilities: ["input"], verified: true, summary: "Toggle the heatmap with a key." },
];
/** `api.ts` `EVENTS.engineInstall` (mock.ts cannot import api.ts, which imports it). */
const EVENTS_ENGINE_INSTALL = "avenue://engine-install";
const PREVIEW_ENGINE = { version: "0.2.0", notes: "Faster region loading and a new save header.\nRoads under bridges no longer flicker.\nThe budget window opens twice as fast.", breakingChanges: ["Cities saved by 0.2.0 do not open in 0.1.x."] };
/** The launcher the preview pretends to be (package.json's version), and the one its update server offers. */
const LAUNCHER_VERSION = "0.0.1";
const PREVIEW_LAUNCHER = { version: "0.0.2", notes: "Smaller download." };

/** `auto_update::is_breaking_bump`: a new major version, or a new minor one below 1.0. */
function breakingBump(from: string, to: string): boolean {
  const [a, b] = [from, to].map((v) => v.split(".").map((n) => parseInt(n, 10) || 0));
  return b[0] > a[0] || (a[0] === 0 && b[0] === 0 && b[1] > a[1]);
}

// --- Error reports: the same fail-closed rules as src-tauri/src/error_reports.rs ------------------------------

const NOTICE_VERSION = 2;
const MAX_QUEUE = 20;
const LOG_TAIL = 200;

/** `error_reports::state_of`: only a complete grant for the current notice counts. */
function consentState(r: ConsentRecord | null | undefined): ConsentState {
  if (r && r.consent === "granted" && r.noticeVersion === NOTICE_VERSION && !!r.answeredAt && /^[0-9a-f]{32}$/.test(r.installId ?? "")) return "granted";
  if (r && r.consent === "denied") return "denied";
  return "unanswered";
}

const randomHex = () => [...crypto.getRandomValues(new Uint8Array(16))].map((b) => b.toString(16).padStart(2, "0")).join("");
const nowIso = () => new Date().toISOString().replace(/\.\d{3}Z$/, "Z");

function exampleReport(): ErrorReport {
  return {
    report_id: "5f0c9a7e3b2d4c18a6e1f09b7d3c2a41",
    install_id: "c41d2e9a0b7f4e6d8a3c5b1f2e9d7a60",
    created_at: "2026-12-01T18:42:07Z",
    launcher_version: LAUNCHER_VERSION,
    engine_version: "0.1.0",
    os: "macos",
    arch: "aarch64",
    kind: "engine_panic",
    exit_code: 101,
    signal: null,
    message: "panicked at crates/avenue/src/app/city.rs:812:14: called `Option::unwrap()` on a `None` value",
    log_tail: [
      "[mods] loaded giant_city 0.1.0 (native)",
      '[region] loading region "Timbuktu" (16 cities)',
      "avenue: AVENUE_GAMEDATA=~/Library/Application Support/Steam/steamapps/common/SimCity 4 Deluxe/...",
      "thread 'main' panicked at crates/avenue/src/app/city.rs:812:14:",
      "called `Option::unwrap()` on a `None` value",
    ],
    mods: [{ id: "giant_city", version: "0.1.0" }],
    delete_key_sha256: "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
  };
}

/** `ReportKind::consent`. */
const kindOf = (r: ErrorReport): ConsentKind => (r.kind === "launcher_error" ? "launcher" : "crash");

type Handler = (args: Record<string, any>) => unknown;

// --- Native builds (`src-tauri/src/native_build/`) -------------------------------------------------------------

/** What the preview's native builds do; `?native=<scenario>` in the preview's address picks one. */
export const NATIVE_SCENARIOS = ["build", "toolchain-missing", "linker-missing", "cache-hit", "error"] as const;
export type NativeScenario = (typeof NATIVE_SCENARIOS)[number];

const previewScenario = (): NativeScenario => {
  const asked = typeof location === "undefined" ? null : new URLSearchParams(location.search).get("native");
  return NATIVE_SCENARIOS.find((s) => s === asked) ?? "build";
};

/** The preview's engine at start; `?engine=<scenario>` in the preview's address picks one. `missing`: no engine, the
 *  first-run install succeeds; `fail`: no engine, the first download answers 404 and Retry succeeds; `unconfigured`:
 *  no engine and a build that cannot download one. `update`: engine 0.1.0 and a plain 0.2.0 that installs on its
 *  own at start (then the "what changed" notice); `update-fail`: the same, its first download fails; `breaking`:
 *  0.2.0 has a breaking change and asks first. `installed` (the default) behaves as `breaking`. */
export const ENGINE_SCENARIOS = ["installed", "missing", "fail", "unconfigured", "update", "update-fail", "breaking"] as const;
export type EngineScenario = (typeof ENGINE_SCENARIOS)[number];

const engineScenario = (): EngineScenario => {
  const asked = typeof location === "undefined" ? null : new URLSearchParams(location.search).get("engine");
  return ENGINE_SCENARIOS.find((s) => s === asked) ?? "installed";
};

/** The address the `fail` scenario's first download answers 404 for (a release still in draft). */
export const PREVIEW_MISSING_ARCHIVE = "https://github.com/avenue-4/avenue/releases/download/v0.0.1/avenue-0.0.1-macos-aarch64.zip";

const PREVIEW_TRIPLE = "aarch64-apple-darwin";
const PREVIEW_UNITS = ["mod-api v0.2.0", "serde v1.0.228", "serde_json v1.0.145", "the mod itself"];
const PREVIEW_COMPILE_ERROR = "error[E0308]: mismatched types\n --> src/lib.rs:12:18\n  |\n12 |     let months: u32 = \"six\";\n  |                       ^^^^^ expected `u32`, found `&str`\n";

/** The native build commands and events of the preview. `step` is the pause before each thing a build or the
 *  compiler install reports. `built` holds `id@version` of the libraries on disk. */
export function createNativeMock({
  emit,
  scenario,
  step,
  built = new Set<string>(),
}: {
  emit: (event: string, payload: unknown) => void;
  scenario: () => NativeScenario;
  step: () => Promise<unknown>;
  built?: Set<string>;
}): Record<string, Handler> {
  type Job = { id: string; version: string; cached: boolean };
  const tokens = new Map<string, Job>();
  const running = new Map<number, Job>();
  const logs = new Map<number, string>();
  let managed = false;
  let next = 1;

  const status = (): ToolchainStatus => {
    const missing = scenario() === "toolchain-missing" && !managed;
    return {
      source: missing ? null : managed ? "managed" : "rustup",
      release: missing ? null : "1.99.1",
      host: PREVIEW_TRIPLE,
      linker: scenario() === "linker-missing" ? { status: "missing_xcode_clt" } : { status: "ready" },
      pinned: "1.99.1",
      min: "1.85.0",
    };
  };

  const send = (build_id: number, job: Job, progress: NativeBuildProgress) =>
    emit("avenue://native-build", { build_id, mod_id: job.id, version: job.version, progress } satisfies BuildEvent);

  async function compile(buildId: number, job: Job) {
    const fails = scenario() === "error";
    const total = PREVIEW_UNITS.length;
    const units = (fails ? PREVIEW_UNITS.slice(0, -1) : PREVIEW_UNITS).map((unit, i): NativeBuildProgress => ({ phase: "compiling", done: i + 1, total, unit }));
    const end: NativeBuildProgress[] = fails
      ? [{ phase: "failed", reason: "compile", log_tail: PREVIEW_COMPILE_ERROR }]
      : [{ phase: "linking" }, { phase: "promoting" }, { phase: "done", library: `${DATA}/dev.avenue4.launcher/NativeBuilds/cache/lib${job.id}.dylib`, cached: false }];
    for (const progress of [{ phase: "verifying" }, { phase: "extracting" }, { phase: "resolving" }, ...units, ...end] as NativeBuildProgress[]) {
      await step();
      if (!running.has(buildId)) return; // cancelled
      logs.set(buildId, `${logs.get(buildId) ?? ""}${progress.phase === "compiling" ? `   Compiling ${progress.unit}\n` : progress.phase === "failed" ? progress.log_tail : ""}`);
      if (progress.phase === "done") built.add(`${job.id}@${job.version}`);
      if (progress.phase === "done" || progress.phase === "failed") running.delete(buildId);
      send(buildId, job, progress);
    }
  }

  return {
    native_toolchain_status: () => status(),
    async install_managed_toolchain() {
      for (const line of ["info: downloading rustup-init", "info: installing rustc 1.99.1", "info: installing cargo", "info: installing rust-std"]) {
        await step();
        emit("avenue://toolchain", { line, done: false });
      }
      managed = true;
      emit("avenue://toolchain", { line: "Rust 1.99.1 installed", done: true });
      return status();
    },
    async inspect_native_source({ id, version }) {
      const sha256 = await sha256Hex(enc.encode(`avenue-preview-source\n${id}@${version}\n`));
      const job: Job = { id, version, cached: scenario() === "cache-hit" || built.has(`${id}@${version}`) };
      const token = `source-${next++}`;
      tokens.set(token, job);
      return {
        token,
        sha256,
        trust: "reviewed",
        commit: sha256.slice(0, 40),
        repo_url: `https://github.com/avenue-preview/${String(id).replace(/_/g, "-")}`,
        dependencies: PREVIEW_UNITS.length - 1,
        build_scripts: 1,
        proc_macros: 1,
        size: 48_200,
        cached: job.cached,
      };
    },
    start_native_build({ token }) {
      const job = tokens.get(token);
      if (!job) throw "this source was not inspected: ask again";
      tokens.delete(token);
      const build_id = next++;
      if (!job.cached) {
        running.set(build_id, job);
        void compile(build_id, job);
      }
      return { build_id, cached: job.cached };
    },
    cancel_native_build({ buildId }) {
      const job = running.get(buildId);
      if (!job) return false;
      running.delete(buildId);
      send(buildId, job, { phase: "cancelled" });
      return true;
    },
    native_build_log: ({ buildId }) => logs.get(buildId) ?? "",
    list_native_builds: (): NativeBuildSummary[] =>
      [...built].map((key) => {
        const [mod_id, version] = key.split("@");
        return { digest: key, mod_id, version, target: PREVIEW_TRIPLE, api_line: "1.0", toolchain: "rustc 1.99.1", built_at: 0 };
      }),
    remove_native_build({ digest }) {
      built.delete(digest);
      return null;
    },
  };
}

export function createMock() {
  const listeners = new Map<string, ((p: unknown) => void)[]>();
  let saved: Store | null = null;
  try {
    saved = JSON.parse(localStorage.getItem(STORE_KEY) || "null");
  } catch {
    saved = null;
  }
  const state: Store = saved || {
    config: defaultConfig(),
    folders: { [ENGINE_SETTINGS]: { enabled: ["visual_clarity"], trusted: ["visual_clarity@0.1.0"], values: {} } },
    installed: [],
  };
  // A preview store from before Auto: keep its size (`LauncherConfig::normalize`).
  state.config.display.resolution ??= state.config.display.width && state.config.display.height ? "custom" : "auto";
  state.config.display.fpsHud ??= "off";
  normalize(state.config);
  const persist = () => localStorage.setItem(STORE_KEY, JSON.stringify(state));

  let game: GameState = { running: false, pid: null, exitCode: null, profileId: null, startedAt: null, command: null };
  let timers: number[] = [];

  const emit = (event: string, payload: unknown) => (listeners.get(event) || []).forEach((cb) => cb(payload));
  const nativeBuilt = new Set<string>();
  // The first-run engine (`install_engine`): not kept in the preview's store, so a reload starts the scenario again.
  const scenario = engineScenario();
  let engineThere = !["missing", "fail", "unconfigured"].includes(scenario);
  // The update scenarios start again from 0.1.0 at every load.
  if (["update", "update-fail", "breaking"].includes(scenario)) {
    state.engineVersion = "0.1.0";
    delete state.previousEngineVersion;
    delete state.config.updates.skippedEngineVersion;
    // And without the notice an earlier run of the scenario left (`engineSetup.ts` NOTICE_KEY).
    try {
      localStorage.removeItem("avenue-engine-updated");
    } catch {
      /* no storage */
    }
  }
  const releaseBreaks = !["update", "update-fail"].includes(scenario);
  const release = () => ({ ...PREVIEW_ENGINE, breakingChanges: releaseBreaks ? PREVIEW_ENGINE.breakingChanges : [] });
  /** The download's progress, as `install_engine_offer_reporting` sends it; `fail` throws the draft release's 404. */
  async function simulateDownload(fail: boolean) {
    const total = 48_000_000;
    emit(EVENTS_ENGINE_INSTALL, { phase: "downloading", received: 0, total });
    if (fail) {
      await pause(400);
      throw `${PREVIEW_MISSING_ARCHIVE}: 404 Not Found`;
    }
    for (let i = 1; i <= 20; i++) {
      await pause(150);
      emit(EVENTS_ENGINE_INSTALL, { phase: "downloading", received: Math.round((total * i) / 20), total });
    }
    emit(EVENTS_ENGINE_INSTALL, { phase: "installing" });
    await pause(800);
  }
  let engineAttempts = 0;
  /** A line to the Console: the launcher's own lines at the level given (info by default), the engine's classified
   *  the way `logs::classify` does. */
  const log = (stream: LogLine["stream"], line: string, level?: LogLevel) => {
    if (captured && stream !== "launcher") captured = [...captured, line].slice(-LOG_TAIL);
    const c = stream === "launcher" ? { level: level ?? "info", target: "launcher", message: line } : classifyPreview(line);
    emit("avenue://log", { stream, line, ts: Date.now(), ...c } satisfies LogLine);
  };

  const profile = (id: string): Profile => state.config.profiles.find((p) => p.id === id) || state.config.profiles[0];
  const active = () => profile(state.config.activeProfile);
  const modsDir = () => state.config.modsDir || MODS_DIR;
  const settingsDir = (p: Profile) =>
    !p.modsEnabled ? `${PROFILES_DIR}/${p.id}/NoMods` : p.id === "enhanced" ? ENGINE_SETTINGS : `${PROFILES_DIR}/${p.id}/ModSettings`;
  const folder = (p = active()): Folder => (state.folders[settingsDir(p)] ??= { enabled: [], trusted: [], values: {} });
  /** The profile a mod command names, else the active one. */
  const target = (id: unknown): Profile => {
    if (typeof id !== "string" || !id) return active();
    const p = state.config.profiles.find((x) => x.id === id);
    if (!p) throw `no profile "${id}"`;
    return p;
  };

  // A registry install replaces the bundled sample with the same id.
  const catalog = (): CatalogMod[] =>
    [...CATALOG.filter((c) => !state.installed.some((i) => i.id === c.id)), ...state.installed].map((m) => {
      const update = PREVIEW_MOD_UPDATES.find((u) => u.id === m.id);
      const version = state.modVersions?.[m.id];
      return version && update ? { ...m, version, capabilities: [...new Set([...(m.capabilities ?? []), ...update.addedCapabilities])] } : m;
    });

  function listMods(p: Profile = active()): ModList {
    const f = folder(p);
    const installed = new Set(catalog().map((m) => m.id));
    return {
      mods: catalog().map((m) => {
        const trustKey = `${m.id}@${m.version}`;
        const values = Object.fromEntries(m.schema.map((s) => [s.key, f.values[m.id]?.[s.key] ?? defaultValue(s)]));
        const capabilities = m.capabilities ?? [];
        const origin: ModOrigin = m.source.type === "linked" ? "builtIn" : (m.origin ?? "local");
        const curated = origin === "builtIn" || origin === "verified";
        return {
          ...m,
          capabilities,
          accessKind: accessKindOf(m.kind, capabilities),
          hasSaveData: capabilities.includes("persistence"),
          storageScope: [`Mods/${m.id}.citymod`, `ModSettings/${m.id}.toml`],
          trustKey,
          consented: true,
          consentMissing: false,
          enabled: f.enabled.includes(m.id),
          trusted: f.trusted.includes(trustKey),
          needsTrust: m.kind === "native",
          origin,
          curated,
          needsConfirmation: m.kind === "native" && !curated,
          missingDependencies: Object.entries(m.dependencies ?? {})
            .filter(([id]) => !installed.has(id) && !(m.optionalDependencies ?? []).includes(id))
            .map(([id, requirement]) => ({ id, requirement, installed: null })),
          buildOk: m.nativeBuild && m.nativeBuild !== "source" ? m.nativeBuild === "0.1.0" : null,
          notBuilt: m.kind === "native" && m.source.type !== "linked" && !nativeBuilt.has(trustKey),
          buildState: m.nativeBuild === "source" ? (nativeBuilt.has(trustKey) ? "ready" : "needsBuild") : undefined,
          values,
          settingsFile: `${settingsDir(p)}/${m.id}.toml`,
          settingsIssues: [],
          package: null,
        };
      }),
      problems: PROBLEMS,
      modsDir: modsDir(),
      settingsDir: settingsDir(p),
      choicesError: null,
      profileModsEnabled: p.modsEnabled,
      uiThemes: [{ id: "default", name: "Default", base: "default", dir: null }],
      pluginsDir: pluginsDir(),
      legacyPlugins: legacyPlugins(),
      modsProfile: p.modsProfile ?? "compatibility",
    };
  }

  const pluginsDir = () => (state.config.realUserDir ? `${HOME}/Documents/SimCity 4/Plugins` : `${DATA}/dev.avenue4.launcher/Documents/SimCity 4/Plugins`);

  /** `mods::legacy_plugins`: what is on (in `Plugins/`) first, then what is off (in `PluginsDisabled/`). */
  function legacyPlugins(): LegacyPlugin[] {
    const off = new Set(state.legacyOff ?? []);
    const at = (name: string, on: boolean) => `${pluginsDir().replace(/Plugins$/, on ? "Plugins" : "PluginsDisabled")}/${name}`;
    const rows = LEGACY_PLUGINS.map((p) => ({ ...p, enabled: !off.has(p.name), path: at(p.name, !off.has(p.name)) }));
    return [...rows.filter((p) => p.enabled), ...rows.filter((p) => !p.enabled)];
  }

  function ensureMods(p: Profile) {
    if (!p.modsEnabled) throw `"${p.name}" is the original game: its mods stay off.`;
  }

  function find(id: string) {
    const m = catalog().find((x) => x.id === id);
    if (!m) throw `no mod "${id}"`;
    return m;
  }

  function checkValue(f: Field, v: SettingValue): SettingValue {
    switch (f.type) {
      case "bool":
        if (typeof v !== "boolean") throw `${f.key}: expected a boolean`;
        return v;
      case "text": {
        if (typeof v !== "string") throw `${f.key}: expected a string`;
        const chars = [...v].length;
        const limit = f.maxLen ?? 4096;
        if (chars > limit) throw `${f.key}: the text has ${chars} characters, at most ${limit} are allowed`;
        return v;
      }
      case "int":
        if (typeof v !== "number" || !Number.isInteger(v)) throw `${f.key}: expected an integer`;
        if (v < f.min || v > f.max) throw `${f.key}: ${v} is outside ${f.min}..=${f.max}`;
        return v;
      case "float":
        if (typeof v !== "number" || !Number.isFinite(v)) throw `${f.key}: expected a number`;
        if (v < f.min || v > f.max) throw `${f.key}: ${v} is outside ${f.min}..=${f.max}`;
        return v;
      case "choice":
        if (typeof v !== "string" || !f.options.includes(v)) throw `${f.key}: "${v}" is not an option`;
        return v;
    }
  }

  /** `launch::auto_size` on the primary monitor: the browser's screen size is already in points. */
  const autoSize = (): [number, number] | null => (screen.width >= 320 && screen.height >= 240 ? [screen.width, screen.height] : null);

  function commandLine(id: string): LaunchPreview {
    const cfg = state.config;
    const p = profile(id);
    const d = cfg.display;
    const args = [d.windowMode === "fullscreen" ? "-f" : "-w"];
    const auto = d.resolution === "auto" ? autoSize() : null;
    if (d.resolution === "custom" && d.width && d.height) {
      args.push(`-r${d.width}x${d.height}x32`);
      if (d.customResolution) args.push("-CustomResolution:enabled");
    } else if (auto) {
      args.push(`-r${auto[0]}x${auto[1]}x32`, "-CustomResolution:enabled");
    }
    if (d.skipIntro) args.push("-intro:off");
    if (cfg.realUserDir) args.push("--real-user-dir");
    args.push(...(cfg.extraArgs.match(/"[^"]*"|\S+/g) || []).map((a) => a.replace(/^"|"$/g, "")));
    const env: [string, string][] = [
      ["AVENUE_MODS", modsDir()],
      ["AVENUE_MODS_SETTINGS", settingsDir(p)],
      ["AVENUE_GAMEDATA", cfg.gameDataDir || GAME_DATA],
    ];
    env.push(...displayEnv(d), ...profileEnv(p));
    for (const v of cfg.extraEnv) if (v.key.trim() && !v.key.includes("=")) env.push([v.key.trim(), v.value]);
    return { binary: cfg.binaryPath || (engineThere ? `${REPO}/target/release/avenue` : null), args, env, auto: d.resolution === "auto" ? { size: auto } : null };
  }

  // Error reports. Each consent is read "fresh" from localStorage (the preview's config file) and must agree with
  // the in-memory copy, like `consent_token` in lib.rs; nothing is built or queued without it.
  const diskConsent = (kind: ConsentKind): ConsentRecord | null => {
    try {
      return (JSON.parse(localStorage.getItem(STORE_KEY) || "null") as Store | null)?.consent?.[kind] ?? null;
    } catch {
      return null;
    }
  };
  const grantedInstallId = (kind: ConsentKind): string | null => {
    const held = state.consent?.[kind];
    const disk = diskConsent(kind);
    if (consentState(held) !== "granted" || consentState(disk) !== "granted" || held!.installId !== disk!.installId) return null;
    return held!.installId!;
  };
  const kindStatus = (kind: ConsentKind): ConsentStatus => {
    const r = state.consent?.[kind];
    const st = consentState(r);
    return { state: st, answeredAt: st === "unanswered" ? null : (r?.answeredAt ?? null) };
  };

  function errorStatus(): ErrorReportsStatus {
    const installId = (["crash", "launcher"] as const).map((k) => state.consent?.[k]).find((r) => consentState(r) === "granted")?.installId ?? null;
    return {
      crash: kindStatus("crash"),
      launcher: kindStatus("launcher"),
      noticeVersion: NOTICE_VERSION,
      installId,
      queued: state.reportQueue?.length ?? 0,
      sent: state.reportsSent ?? [],
      pendingDeletes: Object.keys(state.deleteKeys ?? {}).filter((k) => k !== installId).length,
      example: exampleReport(),
      endpoint: `${DEFAULT_REGISTRY_URL}/api/v1/error-reports`,
    };
  }

  /** `error_reports::enqueue`: with the delete key's hash, under a consent of the report's own kind. */
  async function enqueue(report: ErrorReport) {
    const id = grantedInstallId(kindOf(report));
    if (!id || id !== report.install_id) return;
    state.deleteKeys ??= {};
    const secret = (state.deleteKeys[id] ??= randomHex() + randomHex());
    report.delete_key_sha256 = await sha256Hex(enc.encode(secret));
    state.reportQueue = [...(state.reportQueue ?? []), report].slice(-MAX_QUEUE);
    persist();
    flush();
  }

  let flushing = false;
  /** Simulated sending: one report at a time, the consent of its kind checked before each; a report whose kind
   *  has no consent now is dropped. */
  function flush() {
    if (flushing) return;
    flushing = true;
    const step = () => {
      const queue = state.reportQueue ?? [];
      const next = queue[0];
      if (!next) {
        flushing = false;
        return persist();
      }
      if (grantedInstallId(kindOf(next)) !== next.install_id) {
        state.reportQueue = queue.slice(1);
        return step();
      }
      window.setTimeout(() => {
        if (grantedInstallId(kindOf(next)) !== next.install_id) return step();
        state.reportQueue = (state.reportQueue ?? []).filter((x) => x.report_id !== next.report_id);
        const what = { engine_crash: "Engine crash", engine_panic: "Engine panic", launcher_error: "Launcher error" }[next.kind];
        const entry: SentReport = { reportId: next.report_id, sentAt: nowIso(), kind: next.kind, summary: `${what}: ${next.message.slice(0, 140)}` };
        state.reportsSent = [...(state.reportsSent ?? []), entry].slice(-100);
        persist();
        emit("avenue://error-report-sent", entry);
        step();
      }, 700);
    };
    step();
  }

  /** `on_engine_exit`: a report only with the consent granted now, for a run whose output was kept. */
  function onEngineExit(exit: { exitCode: number | null; signal: number | null; panic: string | null; tail: string[] | null; stoppedByUser: boolean }) {
    const id = grantedInstallId("crash");
    if (!id || !exit.tail || exit.stoppedByUser) return;
    const kind = exit.panic ? "engine_panic" : exit.signal ? "engine_crash" : exit.exitCode ? "engine_crash" : null;
    if (!kind) return;
    const f = folder(active());
    const scrub = (l: string) => l.replaceAll(HOME, "~");
    const report: ErrorReport = {
      report_id: randomHex(),
      install_id: id,
      created_at: nowIso(),
      launcher_version: LAUNCHER_VERSION,
      engine_version: "0.1.0",
      os: "macos",
      arch: "aarch64",
      kind,
      exit_code: exit.exitCode,
      signal: exit.signal,
      message: scrub(exit.panic ?? (exit.signal ? `terminated by signal ${exit.signal}` : `exited with code ${exit.exitCode}`)),
      log_tail: exit.tail.slice(-LOG_TAIL).map(scrub),
      mods: active().modsEnabled ? catalog().filter((m) => f.enabled.includes(m.id)).map((m) => ({ id: m.id, version: m.version })) : [],
    };
    void enqueue(report);
  }

  /** Output kept for a report: only for a launch made while the consent was granted. */
  let captured: string[] | null = null;

  function launch(id: string): GameState {
    if (game.running) throw "Avenue is already running";
    const p = profile(id);
    const { binary, args, env } = commandLine(p.id);
    if (!binary) throw "the engine binary was not found: install the engine first";
    const command = [binary, ...args].join(" ");
    log("launcher", `$ ${env.map(([k, v]) => `${k}='${v}'`).join(" ")} ${command}`);
    captured = grantedInstallId("crash") ? [] : null;
    game = { running: true, pid: 40000 + Math.floor(Math.random() * 9000), exitCode: null, profileId: p.id, startedAt: Date.now(), command };
    emit("avenue://state", { ...game });
    const f = folder(p);
    const on = p.modsEnabled ? catalog().filter((m) => f.enabled.includes(m.id)) : [];
    const d = state.config.display;
    const lines: [number, LogLine["stream"], string][] = [
      [300, "stderr", `avenue: AVENUE_GAMEDATA=${state.config.gameDataDir || GAME_DATA}`],
      [500, "stdout", "[boot] cGZFramework::Main: PreFrameWorkInit"],
      [700, "stdout", "[boot] user dir = sandbox Documents (copy of ~/Documents/SimCity 4/Regions)"],
      [900, "stdout", `[mods] ${on.length} enabled: ${on.map((m) => m.id).join(", ") || "none"}`],
      ...on.map((m, i): [number, LogLine["stream"], string] => {
        const trusted = m.kind !== "native" || f.trusted.includes(`${m.id}@${m.version}`);
        return [1000 + i * 120, trusted ? "stdout" : "stderr", trusted ? `[mods] loaded ${m.id} ${m.version} (${m.kind})` : `[mods] refused ${m.id}: native code needs the player's trust`];
      }),
      [1400, "stdout", "[gfx] wgpu driver: Metal, present mode Mailbox"],
      [1700, "stdout", `[gfx] screen ${d.width || 1280}x${d.height || 800}, ${d.windowMode}`],
      [2000, "stdout", d.mute ? "[sound] AVENUE_MUTE: no audio output; the mixer still runs" : "[sound] CoreAudio device opened, 44100 Hz"],
      [2300, "stdout", d.skipIntro ? "[intro] skipped (-intro:off)" : "[intro] EA_logo, MaxisLogo, SC4Intro"],
      [2600, "stderr", "avenue: não portado: cSC4TutorialManager (tutorial)"],
      [2900, "stderr", "[radio] next song: track 4"],
      [3200, "stdout", '[region] loading region "Riverside" (12 cities)'],
      [3900, "stdout", "[region] ready"],
    ];
    timers = lines.map(([ms, s, l]) => window.setTimeout(() => game.running && log(s, l), ms));
    if (state.config.whilePlaying !== "keep") log("launcher", `(preview) the launcher window would ${state.config.whilePlaying} now and come back when the game exits`);
    let tick = 0;
    timers.push(
      window.setInterval(() => {
        if (!game.running) return;
        tick += 1;
        log("stdout", `[frame-log] p50 ${(6 + Math.random() * 2).toFixed(1)} ms, p99 ${(11 + Math.random() * 5).toFixed(1)} ms (${tick * 5}s)`);
      }, 5000),
    );
    return { ...game };
  }

  /** Preview only: the running (or a new) engine panics and exits with 101. */
  function simulateCrash() {
    if (!game.running) launch(state.config.activeProfile);
    window.setTimeout(() => {
      const lines = ["thread 'main' panicked at crates/avenue/src/app/city.rs:812:14:", "called `Option::unwrap()` on a `None` value", "note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace"];
      lines.forEach((l) => log("stderr", l));
      timers.forEach((t) => (clearTimeout(t), clearInterval(t)));
      timers = [];
      game = { ...game, running: false, exitCode: 101 };
      log("launcher", "Avenue exited (exit status: 101)", "error");
      emit("avenue://state", { ...game });
      const tail = captured;
      captured = null;
      onEngineExit({ exitCode: 101, signal: null, panic: "panicked at crates/avenue/src/app/city.rs:812:14: called `Option::unwrap()` on a `None` value", tail, stoppedByUser: false });
    }, 1800);
  }

  function stop() {
    if (!game.running) throw "Avenue is not running";
    captured = null; // a stop is never reported
    timers.forEach((t) => (clearTimeout(t), clearInterval(t)));
    timers = [];
    window.setTimeout(() => {
      game = { ...game, running: false, exitCode: null };
      log("launcher", "Avenue exited (signal: 9 (SIGKILL))");
      emit("avenue://state", { ...game });
    }, 350);
    return null;
  }

  function installedVersion(id: string) {
    return catalog().find((m) => m.id === id)?.version ?? null;
  }

  /** `mods::set_enabled`: on or off in one write. Native code is trusted with it, and unverified native code turns
   *  on only once the player confirmed it. */
  function setEnabled(p: Profile, id: string, on: boolean, confirmed: boolean) {
    const m = listMods(p).mods.find((x) => x.id === id);
    if (!m) throw `no mod "${id}"`;
    if (on && m.needsConfirmation && !confirmed) throw `${m.name} needs your confirmation before it turns on`;
    const f = folder(p);
    f.enabled = f.enabled.filter((x) => x !== id);
    if (on) f.enabled.push(id);
    if (m.needsTrust && (on || !m.curated)) {
      f.trusted = f.trusted.filter((x) => x !== m.trustKey);
      if (on) f.trusted.push(m.trustKey);
    }
    persist();
  }

  /** Records a verified registry package as installed (`registry::verify_and_install` in the preview). A package the
   *  registry verified turns on at once; any other one waits for the player. */
  function installVerified(meta: { id: string; name: string; version: string; kind: string; summary: string; authors: string[]; schema: Field[]; capabilities?: string[]; verified?: boolean }) {
    state.installed = state.installed.filter((m) => m.id !== meta.id);
    state.installed.push({
      id: meta.id,
      name: meta.name,
      version: meta.version,
      authors: meta.authors,
      description: meta.summary,
      api: "1.0",
      kind: meta.kind,
      capabilities: meta.capabilities,
      dependencies: {},
      conflicts: [],
      nativeBuild: meta.kind === "native" ? "source" : null,
      source: { type: "archive", path: `${modsDir()}/${meta.id}.citymod` },
      origin: meta.verified ? "verified" : "unverified",
      schemaSource: meta.schema.length ? "known" : "none",
      schema: meta.schema,
    });
    persist();
    const enabled = !!meta.verified && active().modsEnabled;
    if (enabled) setEnabled(active(), meta.id, true, false);
    return { path: `${modsDir()}/${meta.id}.citymod`, list: listMods(), enabled };
  }

  // --- Updates (`auto_update.rs`): the same sorting rules, over the preview's fixed releases ---------------------

  const setPrefs = (f: (u: UpdateSettings) => UpdateSettings): UpdateSettings => {
    state.config.updates = normalizeUpdates(f(structuredClone(state.config.updates)));
    persist();
    return structuredClone(state.config.updates);
  };

  const engineStatus = () => ({
    currentVersion: state.engineVersion ?? "0.1.0",
    previousVersion: state.previousEngineVersion ?? null,
    canRollback: !!state.previousEngineVersion,
    unverified: false,
  });

  function installEngine() {
    const from = state.engineVersion ?? "0.1.0";
    state.previousEngineVersion = from;
    state.engineVersion = PREVIEW_ENGINE.version;
    persist();
    return { version: PREVIEW_ENGINE.version, removed: [], notes: PREVIEW_ENGINE.notes };
  }

  function applyMods(ids: string[]): AppliedMod[] {
    const done: AppliedMod[] = [];
    for (const id of ids) {
      const u = PREVIEW_MOD_UPDATES.find((x) => x.id === id);
      const m = catalog().find((x) => x.id === id);
      if (!u || !m || !semverGt(u.to, m.version)) continue;
      state.modVersions = { ...state.modVersions, [id]: u.to };
      done.push({ id, name: m.name, fromVersion: m.version, toVersion: u.to, path: `${modsDir()}/${id}.citymod`, sha256: "0".repeat(64), consentCarried: true });
    }
    persist();
    return done;
  }

  function checkAll(): StartupUpdateSummary {
    const prefs = state.config.updates;
    const s: StartupUpdateSummary = {
      currentEngineVersion: engineThere ? (state.engineVersion ?? "0.1.0") : null,
      engineOffer: null,
      engineNeedsConfirm: false,
      engineBreakingReasons: [],
      engineBlocked: null,
      launcherOffer: null,
      modPlan: { autoEligible: [], needsConfirmation: [], skipped: [] },
      autoAppliedMods: [],
      autoAppliedEngine: null,
      autoAppliedLauncher: null,
      failures: [],
      shouldShowModal: false,
      canRollbackEngine: false,
      previousEngineVersion: null,
      engineMissing: !engineThere && !state.config.binaryPath,
      engineAutoInstall: false,
    };
    if (engineThere && semverGt(PREVIEW_ENGINE.version, state.engineVersion ?? "0.1.0") && prefs.skippedEngineVersion !== PREVIEW_ENGINE.version) {
      // A breaking release waits for the player; a plain one installs on its own when allowed (`defer_engine_install`).
      const r = release();
      s.engineOffer = { version: r.version, notes: r.notes, size: 48_000_000, modApiLine: "1.0", minLauncherVersion: null, breakingChanges: r.breakingChanges, requiredCapabilities: [] };
      s.engineBreakingReasons = r.breakingChanges.map((text) => ({ kind: "breakingChange", text }));
      s.engineNeedsConfirm = r.breakingChanges.length > 0;
      s.engineAutoInstall = !s.engineNeedsConfirm && prefs.autoUpdateEngine && !game.running;
    }
    if (semverGt(PREVIEW_LAUNCHER.version, state.launcherVersion ?? LAUNCHER_VERSION) && prefs.skippedLauncherVersion !== PREVIEW_LAUNCHER.version) {
      if (prefs.autoUpdateLauncher && !game.running) {
        state.launcherVersion = PREVIEW_LAUNCHER.version;
        s.autoAppliedLauncher = PREVIEW_LAUNCHER.version;
      } else {
        s.launcherOffer = { version: PREVIEW_LAUNCHER.version, currentVersion: state.launcherVersion ?? LAUNCHER_VERSION, notes: PREVIEW_LAUNCHER.notes };
      }
    }
    for (const u of PREVIEW_MOD_UPDATES) {
      // Only packages in the mods folder come from the registry; built-in mods update with the engine.
      const m = catalog().find((x) => x.id === u.id && x.source.type === "archive");
      if (!m || !semverGt(u.to, m.version)) continue;
      const base = { id: m.id, name: m.name, fromVersion: m.version, toVersion: u.to };
      if (prefs.pinnedMods.includes(m.id)) {
        s.modPlan.skipped.push({ ...base, reason: { kind: "pinned" } });
        continue;
      }
      if (prefs.skippedModVersions?.[m.id] === u.to) {
        s.modPlan.skipped.push({ ...base, reason: { kind: "skippedVersion" } });
        continue;
      }
      const reasons: ConfirmReason[] = [];
      if (!prefs.autoUpdateMods) reasons.push({ kind: "autoUpdateDisabled" });
      if (u.addedCapabilities.length) reasons.push({ kind: "newCapabilities", capabilities: u.addedCapabilities });
      if (!u.verified && prefs.autoUpdateModsVerifiedOnly) reasons.push({ kind: "unverifiedMod" });
      if (m.kind === "native") reasons.push({ kind: "nativeMod" });
      if (breakingBump(m.version, u.to)) reasons.push({ kind: "breakingChange", detail: `new major version ${u.to}` });
      const capabilities = [...new Set([...(m.capabilities ?? []), ...u.addedCapabilities])].sort();
      const update = { ...base, slug: m.id.replace(/_/g, "-"), summary: u.summary, sha256: "0".repeat(64), sizeBytes: 180_000, verified: u.verified, kind: m.kind, apiFrom: m.api, apiTo: m.api, capabilities, addedCapabilities: u.addedCapabilities, reasons };
      (reasons.length ? s.modPlan.needsConfirmation : s.modPlan.autoEligible).push(update);
    }
    if (prefs.autoUpdateMods && !game.running && s.modPlan.autoEligible.length) {
      s.autoAppliedMods = applyMods(s.modPlan.autoEligible.map((u) => u.id));
      s.modPlan.autoEligible = [];
    }
    const st = engineStatus();
    s.canRollbackEngine = st.canRollback;
    s.previousEngineVersion = st.previousVersion;
    s.shouldShowModal = !!s.engineOffer || !!s.launcherOffer || s.modPlan.needsConfirmation.length > 0;
    persist();
    return s;
  }

  const handlers: Record<string, Handler> = {
    ...createNativeMock({ emit, scenario: previewScenario, step: () => pause(450), built: nativeBuilt }),
    detect_environment(): Environment {
      const cfg = state.config;
      const gd = cfg.gameDataDir || GAME_DATA;
      const valid = !cfg.gameDataDir || /simcity/i.test(cfg.gameDataDir);
      return {
        os: "macos",
        arch: "aarch64",
        repoRoot: REPO,
        binary: {
          path: cfg.binaryPath || (engineThere ? `${REPO}/target/release/avenue` : null),
          source: cfg.binaryPath ? "configured" : engineThere ? "release build" : null,
          candidates: [`${REPO}/target/release/avenue`, `${REPO}/target/debug/avenue`],
        },
        gameData: { path: gd, valid, datFiles: valid ? DAT_FILES : [], candidates: [GAME_DATA, "/Applications/SimCity 4 Deluxe Edition.app/Contents/GameData"], fromEnv: false },
        modsDir: modsDir(),
        settingsDir: settingsDir(active()),
        engineSettingsDir: ENGINE_SETTINGS,
        regionsDir: cfg.realUserDir ? `${HOME}/Documents/SimCity 4/Regions` : `${DATA}/dev.avenue4.launcher/Documents/SimCity 4/Regions`,
        pluginsDir: cfg.realUserDir ? `${HOME}/Documents/SimCity 4/Plugins` : `${DATA}/dev.avenue4.launcher/Documents/SimCity 4/Plugins`,
        configPath: `${DATA}/dev.avenue4.launcher/avenue-launcher.toml`,
        engineVersion: engineThere || cfg.binaryPath ? (state.engineVersion ?? "0.1.0") : null,
        launcherVersion: LAUNCHER_VERSION,
      };
    },
    list_mods: ({ profile }) => listMods(target(profile)),
    set_mod_enabled({ id, enabled, confirmed = false, profile }) {
      const p = target(profile);
      ensureMods(p);
      setEnabled(p, id, !!enabled, !!confirmed);
      return listMods(p);
    },
    set_legacy_plugin_enabled({ name, enabled, profile }) {
      if (game.running) throw "quit the game before turning plugins on or off";
      const plugin = LEGACY_PLUGINS.find((p) => p.name === name);
      if (!plugin) throw `${JSON.stringify(name)} is not the name of a plugin in the plugins folder`;
      const off = new Set(state.legacyOff ?? []);
      if (enabled) off.delete(plugin.name);
      else off.add(plugin.name);
      state.legacyOff = [...off];
      persist();
      return listMods(target(profile));
    },
    reveal_legacy_plugin({ name }) {
      log("launcher", `(preview) would show ${String(name)} in Finder`);
      return null;
    },
    save_mod_settings({ id, values, profile }) {
      const p = target(profile);
      ensureMods(p);
      const m = find(id);
      const out: Values = {};
      for (const s of m.schema) out[s.key] = checkValue(s, values[s.key] ?? defaultValue(s));
      folder(p).values[id] = out;
      persist();
      return out;
    },
    reset_mod_settings({ id, profile }) {
      const p = target(profile);
      ensureMods(p);
      const m = find(id);
      delete folder(p).values[id];
      persist();
      return Object.fromEntries(m.schema.map((s) => [s.key, defaultValue(s)]));
    },
    inspect_local_mod({ path }) {
      const file = String(path).split(/[\\/]/).pop() || "package.citymod";
      const id = sanitize(file.replace(/\.citymod$/, "")).replace(/-/g, "_");
      const kind = sideloadKind(file);
      return {
        id,
        name: id.replace(/_/g, " ").replace(/\b\w/g, (c: string) => c.toUpperCase()),
        version: "1.0.0",
        authors: ["you"],
        kind,
        accessKind: kind,
        capabilities: [],
        hasSaveData: false,
        storageScope: [`Mods/${id}.citymod`, `ModSettings/${id}.toml`],
        dependencies: {},
        conflicts: [],
        consentKey: `${id}@1.0.0`,
      };
    },
    install_mod({ path, profile }) {
      const file = String(path).split(/[\\/]/).pop() || "package.citymod";
      const id = sanitize(file.replace(/\.citymod$/, "")).replace(/-/g, "_");
      if (!catalog().some((m) => m.id === id)) {
        state.installed.push({
          id,
          name: id.replace(/_/g, " ").replace(/\b\w/g, (c) => c.toUpperCase()),
          version: "1.0.0",
          authors: ["you"],
          description: "Installed in the preview from a picked file name.",
          api: "1.0",
          kind: sideloadKind(file),
          dependencies: {},
          conflicts: [],
          nativeBuild: sideloadKind(file) === "native" ? "0.1.0" : null,
          source: { type: "archive", path: `${modsDir()}/${file}` },
          schemaSource: "none",
          schema: [],
        });
        persist();
      }
      return listMods(target(profile));
    },
    get_launcher_config: () => structuredClone(state.config),
    save_launcher_config({ cfg }) {
      // The window never changes the consents or the update preferences through here (the backend keeps its own).
      const { crashReports: _a, launcherReports: _b, ...rest } = cfg as LauncherConfig & { crashReports?: unknown; launcherReports?: unknown };
      const c: LauncherConfig = { ...structuredClone(rest), updates: structuredClone(state.config.updates) };
      normalize(c);
      state.config = c;
      persist();
      return structuredClone(c);
    },
    error_reports_status: () => errorStatus(),
    set_error_reports_consent({ kind = "both", granted, noticeVersion }) {
      const kinds: ConsentKind[] = kind === "both" ? ["crash", "launcher"] : kind === "crash" || kind === "launcher" ? [kind] : [];
      if (!kinds.length) throw `unknown kind of report "${kind}"`;
      state.consent ??= {};
      for (const k of kinds) {
        if (granted) {
          if (noticeVersion !== NOTICE_VERSION) throw `the notice shown was version ${noticeVersion}, the current one is ${NOTICE_VERSION}`;
          const other = state.consent[k === "crash" ? "launcher" : "crash"];
          const installId = consentState(other) === "granted" ? other!.installId : randomHex();
          state.consent[k] = { consent: "granted", answeredAt: nowIso(), noticeVersion: NOTICE_VERSION, installId };
        } else {
          state.reportQueue = (state.reportQueue ?? []).filter((r) => kindOf(r) !== k); // its unsent reports go first
          if (k === "crash") captured = null;
          state.consent[k] = { consent: "denied", answeredAt: nowIso(), noticeVersion: NOTICE_VERSION };
        }
      }
      persist();
      return errorStatus();
    },
    async delete_error_report_data() {
      // `delete_error_report_data`: local copies first, then the server (simulated), then a new install id.
      const keys = Object.keys(state.deleteKeys ?? {});
      state.reportQueue = [];
      state.reportsSent = [];
      captured = null;
      persist();
      await pause(700);
      state.deleteKeys = {};
      const id = randomHex();
      for (const k of ["crash", "launcher"] as const) {
        const r = state.consent?.[k];
        if (r && consentState(r) === "granted") r.installId = id;
      }
      persist();
      return { outcome: { deletedRemote: keys.length, failedRemote: 0, error: null }, status: errorStatus() };
    },
    // Updates (`updates.rs`): the preview simulates a signed engine 0.2.0 and launcher 0.0.2.
    updates_info: (): UpdatesInfo => ({
      engine: { current: engineThere ? (state.engineVersion ?? "0.1.0") : null, configured: scenario !== "unconfigured" },
      launcher: { current: state.launcherVersion ?? LAUNCHER_VERSION, configured: true },
    }),
    async check_engine_update() {
      await pause(600);
      if (!semverGt(PREVIEW_ENGINE.version, state.engineVersion ?? "0.1.0")) return null;
      return { version: PREVIEW_ENGINE.version, notes: PREVIEW_ENGINE.notes, breaking: PREVIEW_ENGINE.breakingChanges.map((text) => ({ kind: "breakingChange", text })), blocked: null };
    },
    async install_engine_update() {
      if (game.running) throw "Close the game before updating the engine";
      await pause(500);
      engineAttempts += 1;
      await simulateDownload(scenario === "update-fail" && engineAttempts === 1);
      return { ...installEngine(), notes: release().notes };
    },
    async install_engine() {
      if (scenario === "unconfigured") throw "updates are not set up in this build";
      if (engineThere) throw `Avenue ${state.engineVersion ?? "0.1.0"} is already installed`;
      if (game.running) throw "Close the game before updating the engine";
      await pause(700);
      engineAttempts += 1;
      await simulateDownload(scenario === "fail" && engineAttempts === 1);
      engineThere = true;
      state.engineVersion = PREVIEW_ENGINE.version;
      persist();
      return { version: PREVIEW_ENGINE.version, removed: [], notes: "" };
    },
    async check_launcher_update() {
      await pause(600);
      return semverGt(PREVIEW_LAUNCHER.version, state.launcherVersion ?? LAUNCHER_VERSION) ? { version: PREVIEW_LAUNCHER.version, notes: "", breaking: [], blocked: null } : null;
    },
    get_update_preferences: () => structuredClone(state.config.updates),
    set_update_preferences({ prefs }) {
      return setPrefs(() => normalizeUpdates(prefs as UpdateSettings));
    },
    toggle_pin_mod({ id, pinned }) {
      if (typeof id !== "string" || !/^[a-z0-9_]+$/.test(id)) throw `invalid mod id ${JSON.stringify(id)}`;
      return setPrefs((u) => {
        const pin = typeof pinned === "boolean" ? pinned : !u.pinnedMods.includes(id);
        return { ...u, pinnedMods: pin ? [...u.pinnedMods, id] : u.pinnedMods.filter((x) => x !== id) };
      });
    },
    async check_all_updates() {
      await pause(700);
      return checkAll();
    },
    async apply_selected_updates({ selection }) {
      if (game.running) throw "quit the game before updating";
      const sel = selection as UpdateSelection;
      await pause(1200);
      const out: AppliedUpdates = { engine: null, launcher: null, mods: [], failures: [], list: null };
      if (sel.engine && semverGt(PREVIEW_ENGINE.version, state.engineVersion ?? "0.1.0")) out.engine = installEngine();
      if (sel.launcher && semverGt(PREVIEW_LAUNCHER.version, state.launcherVersion ?? LAUNCHER_VERSION)) {
        state.launcherVersion = PREVIEW_LAUNCHER.version;
        out.launcher = PREVIEW_LAUNCHER.version;
      }
      out.mods = applyMods(sel.mods);
      if (out.mods.length) out.list = listMods();
      persist();
      return out;
    },
    skip_update_version({ kind, version, id }) {
      if (typeof version !== "string" || !/^\d+\.\d+\.\d+/.test(version)) throw `${JSON.stringify(version)} is not a version`;
      if (kind === "engine") return setPrefs((u) => ({ ...u, skippedEngineVersion: version }));
      if (kind === "launcher") return setPrefs((u) => ({ ...u, skippedLauncherVersion: version }));
      if (kind === "mod" && typeof id === "string") return setPrefs((u) => ({ ...u, skippedModVersions: { ...u.skippedModVersions, [id]: version } }));
      throw `unknown kind of update ${JSON.stringify(kind)}`;
    },
    engine_status: () => engineStatus(),
    rollback_engine_version() {
      if (game.running) throw "quit the game before rolling the engine back";
      const prev = state.previousEngineVersion;
      if (!prev) throw "there is no previous engine version to go back to";
      const from = state.engineVersion ?? "0.1.0";
      state.engineVersion = prev;
      delete state.previousEngineVersion;
      state.config.updates = { ...state.config.updates, skippedEngineVersion: from };
      persist();
      return engineStatus();
    },
    async install_launcher_update({ restart }) {
      await pause(1500);
      state.launcherVersion = PREVIEW_LAUNCHER.version;
      persist();
      if (restart) window.setTimeout(() => location.reload(), 300);
      return null;
    },
    launch_game: ({ profileId }) => launch(profileId || state.config.activeProfile),
    preview_launch: ({ profileId }) => commandLine(profileId || state.config.activeProfile),
    stop_game: () => stop(),
    game_state: () => ({ ...game }),
    take_pending_install_link: () => null,
    resolve_install_link() {
      throw "Install links work in the launcher app, not in this preview.";
    },
    open_folder({ kind }) {
      log("launcher", `(preview) would open the ${kind} folder in Finder`);
      return null;
    },
  };

  // `start_error_reports`: send what an earlier run queued for the kinds still allowed, drop the rest.
  if (state.reportQueue?.length) {
    state.reportQueue = state.reportQueue.filter((r) => grantedInstallId(kindOf(r)) === r.install_id);
    persist();
    if (state.reportQueue.length) flush();
  }

  return {
    async invoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
      await new Promise((r) => setTimeout(r, 60 + Math.random() * 90));
      const fn = handlers[cmd];
      if (!fn) throw `unknown command ${cmd}`;
      return (await fn(args)) as T;
    },
    listen(event: string, cb: (p: unknown) => void): Promise<() => void> {
      if (!listeners.has(event)) listeners.set(event, []);
      listeners.get(event)!.push(cb);
      return Promise.resolve(() => listeners.set(event, (listeners.get(event) || []).filter((x) => x !== cb)));
    },
    installedVersion,
    installVerified,
    /** The preview registry, with each listed digest computed from the bytes the preview serves. */
    async previewRegistry(query: string): Promise<RegistryMod[]> {
      const q = query.trim().toLowerCase();
      const rows = PREVIEW_REGISTRY.filter((p) => !q || `${p.name} ${p.summary} ${p.tags.join(" ")} ${p.type}`.toLowerCase().includes(q));
      return Promise.all(
        rows.map(async ({ tampered: _t, schema: _s, description: _d, verified = true, securityWarning, creator, icon, cover, likes, createdAt, format, ...p }): Promise<RegistryMod> => {
          const have = installedVersion(p.id);
          const src = PREVIEW_REGISTRY.find((x) => x.slug === p.slug)!;
          const base = DEFAULT_REGISTRY_URL;
          return {
            ...p,
            category: p.type,
            format: format ?? "avenue",
            likes: likes ?? Math.round(p.downloads / 40),
            iconUrl: icon ? PREVIEW_IMAGES[icon] : null,
            coverUrl: cover ? PREVIEW_IMAGES[`cover:${cover}`] : null,
            createdAt: createdAt ?? p.updatedAt,
            creatorAvatarUrl: null,
            audited: verified,
            verified,
            auditStatus: verified ? "verified" : "unverified",
            securityWarning: securityWarning ?? null,
            immutable: true,
            creatorUsername: creator.username,
            creatorDisplayName: creator.displayName,
            creatorVerified: creator.verified,
            creatorProfileUrl: `${base}/u/${creator.username}`,
            pageUrl: `${base}/mods/${p.slug}`,
            sha256: await sha256Hex(packageBytes(src)),
            installedVersion: have,
            updateAvailable: have !== null && semverGt(p.version, have),
          };
        }),
      );
    },
    /** `GET /api/v1/mods/<slug>` of the preview catalog: its settings as the registry declares them
     *  (`settings_schema`, `kind` named `type`, a text setting named `string`). */
    async previewDetail(slug: string) {
      const p = PREVIEW_REGISTRY.find((x) => x.slug === slug);
      if (!p) throw `the registry has no mod "${slug}"`;
      await pause(120);
      const settings_schema = p.schema.map((field) => {
        const { labelI18n, descriptionI18n, choicesI18n: _c, label, description, type, maxLen, ...f } = field as Field & { maxLen?: number; choicesI18n?: unknown };
        return {
          ...f,
          type: type === "text" ? "string" : type,
          label: labelI18n ? { default: label, translations: labelI18n } : label,
          description: descriptionI18n ? { default: description ?? "", translations: descriptionI18n } : (description ?? ""),
          ...(maxLen !== undefined ? { max_len: maxLen } : {}),
        };
      });
      const days = Array.from({ length: 30 }, (_, i) => new Date(Date.UTC(2026, 10, 10 + i)).toISOString().slice(0, 10));
      const wave = (scale: number) => days.map((_, i) => Math.max(0, Math.round(scale * (1 + Math.sin(i / 3) * 0.6 + (i % 7 === 5 ? 0.8 : 0)))));
      return {
        slug: p.slug,
        id: p.id,
        latest_version: p.version,
        settings_schema,
        license: p.format === "classic" ? null : "MIT",
        breaks_original_saves: false,
        compatibility_reason: null,
        readme: { en: `# ${p.name}\n\n${p.description}\n\n## Install\n\n- Open **Discover** in Avenue.\n- Click **Install** and pick a profile.\n` },
        quality_checklist: ["readme", "docs", "tests", "warnings", "settings_i18n", "scan_clean"].map((key, i) => ({ key, state: i < 4 ? "pass" : "unknown", earned: i < 4 ? 20 : 0, max: key === "scan_clean" ? 0 : 20, points: key !== "scan_clean" })),
        stats: { views: p.downloads * 3, series_30d: { days, downloads: wave(p.downloads / 900), stars: wave(p.downloads / 9000) } },
        versions: [{ version: p.version, status: "verified", verified: true, api: p.api, created_at: p.updatedAt, size_bytes: p.sizeBytes, sha256: null, downloads: p.downloads }],
      };
    },
    /** The bytes the preview registry serves (altered for the tampered demo), with its `X-Avenue-SHA256`. */
    async previewDownload(slug: string, version: string) {
      const p = PREVIEW_REGISTRY.find((x) => x.slug === slug && x.version === version);
      if (!p) throw `no published version ${version} of ${slug}`;
      await new Promise((r) => setTimeout(r, 500 + Math.random() * 500));
      const good = packageBytes(p);
      const header = await sha256Hex(good);
      const bytes = p.tampered ? enc.encode("tampered bytes from a mirror") : good;
      return { bytes, header, meta: p };
    },
    async pickCitymod() {
      const name = window.prompt("Preview: name of the .citymod to install", "skyline_props.citymod");
      return name ? `${HOME}/Downloads/${name.endsWith(".citymod") ? name : `${name}.citymod`}` : null;
    },
    async pickFolder(title: string) {
      return window.prompt(`Preview: ${title}`, GAME_DATA);
    },
    async pickFile(title: string) {
      return window.prompt(`Preview: ${title}`, `${REPO}/target/release/avenue`);
    },
    reset() {
      localStorage.removeItem(STORE_KEY);
    },
    simulateCrash,
  };
}

export type Mock = ReturnType<typeof createMock>;

/** `a > b` for plain `x.y.z` versions (pre-release tags compare as lower). */
export function semverGt(a: string, b: string): boolean {
  const parse = (v: string) => {
    const [core, pre] = v.split("-", 2);
    return { n: core.split(".").map((x) => parseInt(x, 10) || 0), pre: pre ?? null };
  };
  const x = parse(a);
  const y = parse(b);
  for (let i = 0; i < 3; i++) {
    if ((x.n[i] ?? 0) !== (y.n[i] ?? 0)) return (x.n[i] ?? 0) > (y.n[i] ?? 0);
  }
  if (x.pre === y.pre) return false;
  if (x.pre === null) return true;
  if (y.pre === null) return false;
  return x.pre > y.pre;
}
