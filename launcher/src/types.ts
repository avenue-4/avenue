// The JSON shapes of src-tauri/src/lib.rs (serde camelCase). Keep in step with the Rust structs named in each
// comment; the browser preview (mock.ts) answers with the same shapes.

/** `config::Profile`: a named mod set with its own enabled mods, trust and settings. `modsEnabled` is false only for
 *  the Vanilla profile (`VANILLA_PROFILE`); the backend keeps it that way. */
export interface Profile {
  id: string;
  name: string;
  description: string;
  modsEnabled: boolean;
  accent: Accent;
  /** `classic` (the game's own panels, the default), `console` or the id of an installed UI theme mod. */
  uiTheme: string;
  /** A theme folder of the player's own (`AVENUE_HTML_UI_DIR`). */
  uiThemeDir?: string | null;
  /** Windows 32-bit parity mode: `AVENUE_WIN32_PARITY=1` at launch when on. Off by default. */
  win32Parity: boolean;
  /** `mods_profile::ModsProfile`: which kinds of mod the profile builds and loads. Absent (an older backend or
   *  config) is `compatibility`. */
  modsProfile?: ModsProfile;
}

/** `mods_profile::ModsProfile`: `compatibility` builds and loads every kind of mod; `wasm-only` never builds or
 *  loads native code (`AVENUE_MODS_PROFILE=wasm-only` at launch). */
export type ModsProfile = "compatibility" | "wasm-only";

export type Accent = "amber" | "indigo" | "slate" | "teal";

/** `config::VANILLA_PROFILE` and `config::DEFAULT_PROFILE`. */
export const VANILLA_PROFILE = "vanilla";
export const DEFAULT_PROFILE = "enhanced";

/** `config::WhilePlaying`. */
export type WhilePlaying = "keep" | "minimize" | "hide";

/** `config::Updates`. Changed only through the update commands (`set_update_preferences`, `toggle_pin_mod`,
 *  `skip_update_version`); a whole-config save keeps the launcher's copy. */
export interface UpdateSettings {
  keepTwoEngines: boolean;
  /** Install verified, non-breaking mod updates at start without asking. */
  autoUpdateMods: boolean;
  /** With `autoUpdateMods`: only mods the registry verified update on their own. */
  autoUpdateModsVerifiedOnly: boolean;
  /** Install signed, non-breaking engine updates at start without asking. */
  autoUpdateEngine: boolean;
  /** Install the launcher's own signed updates at start (they apply at the next start). */
  autoUpdateLauncher: boolean;
  /** Mod ids that never update on their own and are not offered at start. */
  pinnedMods: string[];
  skippedEngineVersion?: string;
  skippedLauncherVersion?: string;
  /** Mod id -> the version the player chose to skip. */
  skippedModVersions?: Record<string, string>;
}

/** `config::Resolution`: the display's size at launch, the size saved by the game, or `width` x `height`. */
export type Resolution = "auto" | "saved" | "custom";

/** `config::FpsHudMode`: the engine's frame-rate badge (`AVENUE_FPS_HUD`), for every profile. */
export type FpsHudMode = "off" | "fps" | "fps_time" | "advanced";

/** `config::Display`. */
export interface Display {
  windowMode: "windowed" | "fullscreen";
  resolution: Resolution;
  width: number | null;
  height: number | null;
  customResolution: boolean;
  vsync: boolean;
  maxFps: number;
  originalFpsCap: boolean;
  mute: boolean;
  skipIntro: boolean;
  fpsHud: FpsHudMode;
}

export interface EnvVar {
  key: string;
  value: string;
}

/** `config::LauncherConfig` (`avenue-launcher.toml`). The two error report consents are left out on purpose: the
 *  window never writes them through `save_launcher_config` (the backend keeps its own values); see
 *  `ErrorReportsStatus`. The registry URL is fixed at build time. */
export interface LauncherConfig {
  version: number;
  binaryPath: string | null;
  gameDataDir: string | null;
  modsDir: string | null;
  realUserDir: boolean;
  activeProfile: string;
  profiles: Profile[];
  display: Display;
  extraArgs: string;
  extraEnv: EnvVar[];
  /** A code of `src/i18n`, or "system". Missing or null until the player picks one: App shows the picker first. */
  language?: string | null;
  whilePlaying: WhilePlaying;
  updates: UpdateSettings;
}

/** `lib.rs` `Environment`. */
export interface Environment {
  os: string;
  arch: string;
  repoRoot: string | null;
  binary: { path: string | null; source: string | null; candidates: string[] };
  gameData: { path: string | null; valid: boolean; datFiles: string[]; candidates: string[]; fromEnv: boolean };
  modsDir: string;
  settingsDir: string;
  engineSettingsDir: string;
  regionsDir: string | null;
  pluginsDir: string | null;
  configPath: string | null;
  engineVersion: string | null;
  launcherVersion: string;
}

/** The texts every `mods::Field` has: the default label and description, and their translations by locale tag. */
interface FieldTexts {
  key: string;
  label: string;
  description?: string;
  labelI18n?: Record<string, string>;
  descriptionI18n?: Record<string, string>;
  /** A choice's option labels by locale tag, in option order (`locales/<lang>.toml` `choices`). */
  choicesI18n?: Record<string, string[]>;
}

/** `mods::Field` (`FieldKind` flattened with `type`). */
export type Field = FieldTexts &
  (
    | { type: "bool"; default: boolean }
    | { type: "int"; default: number; min: number; max: number }
    | { type: "float"; default: number; min: number; max: number }
    | { type: "text"; default: string; /** The longest text, in characters, when the manifest declares one. */ maxLen?: number }
    | { type: "choice"; default: number; options: string[] }
  );

export type SettingValue = boolean | number | string;
export type Values = Record<string, SettingValue>;

/** The badge of a mod (`mods::Manifest.access_kind`); `ui` is a content mod that changes the HUD. */
export type AccessKind = "content" | "wasm" | "ui" | "native";

/** The part of `mods::Manifest` that says what a mod is allowed to do. */
export interface PackageManifest {
  id: string;
  name: string;
  version: string;
  authors: string[];
  kind: "native" | "wasm" | "content" | string;
  accessKind: AccessKind;
  /** Empty: nothing is asked. `null`: not known (the browser preview of a live registry). */
  capabilities: string[] | null;
  hasSaveData: boolean;
  /** The mod's package and settings file, relative to the launcher's folders. */
  storageScope: string[];
  shaders?: { slot: string; file: string }[];
  /** `[settings.*]` as the manifest declares them, in file order; the values to edit are `ModInfo.schema`. */
  settings?: Field[];
  /** How many `[[ui.fragment]]` parts the mod adds to the HUD. */
  uiFragments?: number;
  dependencies: Record<string, string>;
  /** The dependencies the mod works without (`optional = true`): never reported missing. */
  optionalDependencies?: string[];
  /** Config each dependency is pinned to while this mod is on: dependency id -> key -> value. */
  pinned?: Record<string, Record<string, string>>;
  conflicts: string[];
  /** `id@version#sha256(sorted capabilities)`: what a confirmation is bound to. Absent in the browser preview. */
  consentKey?: string;
  /** `[compatibility] breaks_original_saves`: cities saved with this mod do not open in the original game. */
  breaksOriginalSaves?: boolean;
  /** `[compatibility] reason`, already cleaned and cut by the launcher. */
  compatibilityReason?: string;
  /** One-time token of `inspect_registry_mod`; `download_registry_mod` installs nothing without it. */
  inspectToken?: string;
  /** The mod's name by locale tag (`locales/<lang>.toml` `[mod] name`); absent when it has no translation. */
  nameI18n?: Record<string, string>;
  /** Its summary by locale tag (`[mod] summary`), falling back to `description`. */
  descriptionI18n?: Record<string, string>;
  /** `[native] build`: `"source"` is native code the launcher builds on this computer from published source. */
  nativeBuild?: string | null;
  /** What the backend could not read in the mod's `locales/*.toml` files; the mod itself is unaffected. */
  localeIssues?: string[];
}

/** `mods::Origin`: built into the engine, installed from the registry (reviewed or not), or a file from outside the store. */
export type ModOrigin = "builtIn" | "verified" | "unverified" | "local";

/** `mods::ModInfo` (the manifest is flattened in). */
export interface ModInfo extends PackageManifest {
  description: string;
  api: string;
  nativeBuild: string | null;
  source: { type: "linked" | "archive"; path: string };
  trustKey: string;
  /** The player confirmed exactly this package (id, version, capabilities). */
  consented: boolean;
  /** On, but its package changed since it was confirmed: turned off at the next launch. */
  consentMissing: boolean;
  enabled: boolean;
  trusted: boolean;
  needsTrust: boolean;
  /** `mods::Origin`: who vouches for the code. */
  origin: ModOrigin;
  /** Built in or reviewed by Avenue: turning it on trusts its native code at once. */
  curated: boolean;
  /** Turning it on asks first: native code Avenue did not review, or a package changed since it was confirmed. */
  needsConfirmation: boolean;
  /** The required dependencies not installed, or installed in a version the requirement does not take. */
  missingDependencies: MissingDependency[];
  buildOk: boolean | null;
  notBuilt: boolean;
  /** Where the local build of a source-published native mod stands; absent from backends without native builds. */
  buildState?: NativeBuildState;
  /** Why the profile's mods profile refuses this mod (WASM-only: native, or needs a native mod); absent when it may
   *  load. */
  incompatible?: string;
  schemaSource: "known" | "inferred" | "none" | string;
  schema: Field[];
  values: Values;
  settingsFile: string;
  settingsIssues: string[];
  package: string | null;
}

/** `mods::MissingDependency`: `installed` is the version present when it is the wrong one, `null` when none is. */
export interface MissingDependency {
  id: string;
  requirement: string;
  installed: string | null;
}

/** `deep_link::InstallLink`: an `avenue://install/<slug>[/<version>]` link; no version means the current one. */
export interface InstallLink {
  slug: string;
  version: string | null;
}

/** `mods::ModList`. */
export interface ModList {
  mods: ModInfo[];
  problems: { path: string; message: string }[];
  modsDir: string;
  settingsDir: string;
  choicesError: string | null;
  profileModsEnabled: boolean;
  /** `mods::ui_themes`: the HUD themes the profile's interface can pick. */
  uiThemes: UiTheme[];
  /** The classic `Plugins` folder every profile shares, when there is a documents folder. */
  pluginsDir: string | null;
  /** `mods::legacy_plugins`: classic plugins placed by hand in `Plugins/` (on) or `PluginsDisabled/` (off). */
  legacyPlugins: LegacyPlugin[];
  /** The profile's mods profile; absent from backends without one (`compatibility`). */
  modsProfile?: ModsProfile;
}

/** `mods::LegacyPlugin`: one file or folder at the top of `Plugins/` or `PluginsDisabled/`. */
export interface LegacyPlugin {
  name: string;
  path: string;
  isDir: boolean;
  /** Plugin files it holds: 1 for a file. */
  files: number;
  /** Total size of those files in bytes. */
  size: number;
  /** In `Plugins/`, where the game loads it. */
  enabled: boolean;
}

/** `mods::UiTheme`. */
export interface UiTheme {
  id: string;
  name: string;
  base: string;
  dir: string | null;
}

/** `launch::GameState`. */
export interface GameState {
  running: boolean;
  pid: number | null;
  exitCode: number | null;
  profileId: string | null;
  startedAt: number | null;
  command: string | null;
}

/** `logs::LogLevel`, from the least to the most serious. */
export type LogLevel = "debug" | "info" | "warn" | "error" | "danger";

/** `launch::LogLine`. `line` is the raw text; `message` is the same without its level tag and subsystem. */
export interface LogLine {
  stream: "stdout" | "stderr" | "launcher";
  line: string;
  ts: number;
  level: LogLevel;
  /** The subsystem: `engine`, `launcher`, or the line's leading `[name]` (`mods`, `radio`, ...). */
  target: string;
  message: string;
}

/** `lib.rs` `LaunchPreview`. `auto` is set when the resolution is Auto: the display size it resolves to now
 *  (`null` when no display was found and the game's saved size is used). */
export interface LaunchPreview {
  binary: string | null;
  args: string[];
  env: [string, string][];
  auto: { size: [number, number] | null } | null;
}

/** `error_reports::Report`, as `POST /api/v1/error-reports` takes it (snake_case on the wire). */
export interface ErrorReport {
  report_id: string;
  install_id: string;
  created_at: string;
  launcher_version: string;
  engine_version: string | null;
  os: string;
  arch: string;
  kind: "engine_crash" | "engine_panic" | "launcher_error";
  exit_code: number | null;
  signal: number | null;
  message: string;
  log_tail: string[];
  mods: { id: string; version: string }[];
  /** SHA-256 of this install's delete secret; the secret stays on the machine. */
  delete_key_sha256?: string | null;
}

/** `error_reports::SentEntry`. */
export interface SentReport {
  reportId: string;
  sentAt: string;
  kind: ErrorReport["kind"];
  summary: string;
}

export type ConsentState = "unanswered" | "denied" | "granted";
/** `error_reports::ConsentKind`; `both` is the first-start dialog. */
export type ConsentKind = "crash" | "launcher";

/** `lib.rs` `ConsentStatus`. Only `granted` sends anything of that kind. */
export interface ConsentStatus {
  state: ConsentState;
  answeredAt: string | null;
}

/** `lib.rs` `ErrorReportsStatus`. */
export interface ErrorReportsStatus {
  crash: ConsentStatus;
  launcher: ConsentStatus;
  noticeVersion: number;
  installId: string | null;
  queued: number;
  sent: SentReport[];
  /** Install ids whose server-side reports still wait for a delete that could not reach the server. */
  pendingDeletes: number;
  example: ErrorReport;
  endpoint: string;
}

/** `error_reports::DeleteOutcome`. */
export interface DeleteOutcome {
  deletedRemote: number;
  failedRemote: number;
  error: string | null;
}

/** `lib.rs` `UpdatesInfo`. */
export interface UpdatesInfo {
  engine: { current: string | null; configured: boolean };
  launcher: { current: string | null; configured: boolean };
}

/** `lib.rs` `UpdateOffer`: a newer, signed version. */
export interface UpdateOffer {
  version: string;
  notes: string;
  /** Why an engine release needs the player's explicit yes; always empty for the launcher. */
  breaking: EngineBreak[];
  /** "Update the Launcher first": this launcher cannot install the release. */
  blocked: string | null;
}

/** `updates::EngineBreak`: why an engine release never installs on its own. */
export type EngineBreak =
  | { kind: "breakingChange"; text: string }
  | { kind: "apiLineChanged"; from: string; to: string }
  | { kind: "newCapabilities"; capabilities: string[] };

/** `auto_update::ConfirmReason`: why a mod update waits for the player. */
export type ConfirmReason =
  | { kind: "autoUpdateDisabled" }
  | { kind: "newCapabilities"; capabilities: string[] }
  | { kind: "apiLineChanged"; from: string; to: string }
  | { kind: "unverifiedMod" }
  | { kind: "nativeMod" }
  | { kind: "breakingChange"; detail: string };

/** `auto_update::SkipReason`: why a newer mod version is not offered. */
export type SkipReason =
  | { kind: "pinned" }
  | { kind: "revoked"; reason: string }
  | { kind: "incompatibleApi"; required: string; supported: string[] }
  | { kind: "skippedVersion" };

/** `auto_update::ModUpdate`. */
export interface ModUpdate {
  id: string;
  slug: string;
  name: string;
  summary: string;
  fromVersion: string;
  toVersion: string;
  sha256: string;
  sizeBytes: number;
  verified: boolean;
  kind: string;
  apiFrom: string;
  apiTo: string;
  /** What the new version may touch, per the registry; `null` when it does not say. */
  capabilities: string[] | null;
  /** Capabilities the new version adds to the installed one's. */
  addedCapabilities: string[];
  /** Empty for an update that installs on its own. */
  reasons: ConfirmReason[];
}

/** `auto_update::SkippedUpdate`. */
export interface SkippedUpdate {
  id: string;
  name: string;
  fromVersion: string;
  toVersion: string;
  reason: SkipReason;
}

/** `auto_update::ModUpdatePlan`. */
export interface ModUpdatePlan {
  autoEligible: ModUpdate[];
  needsConfirmation: ModUpdate[];
  skipped: SkippedUpdate[];
}

/** `auto_update::AppliedMod`. */
export interface AppliedMod {
  id: string;
  name: string;
  fromVersion: string;
  toVersion: string;
  path: string;
  sha256: string;
  /** The player's confirmation moved to the new package (it stays on). */
  consentCarried: boolean;
}

/** `auto_update::UpdateFailure`. */
export interface UpdateFailure {
  part: "engine" | "launcher" | "mod" | string;
  id: string | null;
  error: string;
}

/** `auto_update::EngineUpdateInfo`: a signed engine release. */
export interface EngineUpdateInfo {
  version: string;
  notes: string;
  size: number;
  modApiLine: string | null;
  minLauncherVersion: string | null;
  breakingChanges: string[];
  requiredCapabilities: string[];
}

/** `auto_update::LauncherUpdateInfo`. */
export interface LauncherUpdateInfo {
  version: string;
  currentVersion: string;
  notes: string;
}

/** `auto_update::StartupUpdateSummary`: what the startup check found and did. */
export interface StartupUpdateSummary {
  currentEngineVersion: string | null;
  engineOffer: EngineUpdateInfo | null;
  /** Breaking changes, another mod API line, new capabilities or a newer launcher needed. */
  engineNeedsConfirm: boolean;
  engineBreakingReasons: EngineBreak[];
  engineBlocked: string | null;
  launcherOffer: LauncherUpdateInfo | null;
  modPlan: ModUpdatePlan;
  autoAppliedMods: AppliedMod[];
  autoAppliedEngine: string | null;
  autoAppliedLauncher: string | null;
  failures: UpdateFailure[];
  shouldShowModal: boolean;
  canRollbackEngine: boolean;
  previousEngineVersion: string | null;
  /** No engine is installed: the first-run install downloads it (`install_engine`), so no engine is offered here. */
  engineMissing: boolean;
  /** `engineOffer` installs on its own: the window runs `install_engine_update` at once, with its progress on Play. */
  engineAutoInstall: boolean;
}

/** `auto_update::EngineInstalled`: the engine now active, the versions removed, and the release's notes. */
export interface EngineInstalled {
  version: string;
  removed: string[];
  notes: string;
}

/** `auto_update::EngineInstallProgress`, sent as `avenue://engine-install` by `install_engine`: the download
 *  (`received` of `total` bytes, the release's signed size), then the check and the swap. */
export interface EngineInstallProgress {
  phase: "downloading" | "installing";
  received?: number;
  total?: number;
}

/** `lib.rs` `UpdateSelection`: what the startup dialog's "Update now" installs. */
export interface UpdateSelection {
  engine: boolean;
  launcher: boolean;
  mods: string[];
}

/** `lib.rs` `AppliedUpdates`. */
export interface AppliedUpdates {
  engine: { version: string; removed: string[] } | null;
  launcher: string | null;
  mods: AppliedMod[];
  failures: UpdateFailure[];
  list: ModList | null;
}

/** `updates::EngineStatus`. */
export interface EngineStatus {
  currentVersion: string | null;
  previousVersion: string | null;
  canRollback: boolean;
  /** The active version has not started successfully yet. */
  unverified: boolean;
}

/** `updates::Rollback` (the `avenue://engine-rollback` event after a failed first start). */
export interface EngineRollback {
  from: string;
  to: string;
}

/** Registry types (`website` `MOD_TYPES`) and formats. */
export const MOD_TYPES = ["textures", "buildings", "networks", "maps", "gameplay", "interface", "graphics", "libraries", "utilities"] as const;
export type ModFormat = "avenue" | "classic";

/** `registry::ModDependency`: a requirement and the config values pinned on the dependency (`key -> value`). */
export interface ModDependency {
  id: string;
  version: string;
  settings: Record<string, string>;
  /** The mod works without it. */
  optional?: boolean;
}

/** `registry::RegistryMod`. */
export interface RegistryMod {
  slug: string;
  id: string;
  name: string;
  summary: string;
  kind: "wasm" | "native" | "content" | string;
  runtime: string;
  /** Same as `type` (older frontends). */
  category: string;
  format: ModFormat | string;
  /** One of `MOD_TYPES`, or empty. */
  type: string;
  tags: string[];
  authors: string[];
  downloads: number;
  likes: number;
  featured: boolean;
  iconUrl: string | null;
  coverUrl: string | null;
  createdAt: string | null;
  version: string;
  sha256: string;
  sizeBytes: number;
  api: string;
  /** Same as `verified` (frontends written before the verified/unverified split). */
  audited: boolean;
  /** Reviewed by the Avenue team. Unverified mods still install only after their SHA-256 matches. */
  verified: boolean;
  auditStatus: "verified" | "unverified" | string;
  securityWarning: string | null;
  /** The archive of a published version can never be replaced. */
  immutable: boolean;
  creatorUsername: string | null;
  creatorDisplayName: string | null;
  creatorVerified: boolean;
  creatorAvatarUrl: string | null;
  /** `{registry}/u/{username}` unless the registry sends its own. */
  creatorProfileUrl: string | null;
  /** `{registry}/mods/{slug}`. */
  pageUrl: string;
  /** Set on mods indexed on behalf of their original creator. */
  curationStatus?: string | null;
  originalAuthor?: string | null;
  sourceUrl?: string | null;
  /** `{registry}/creator-requests/new?mod={slug}`: where the creator claims or asks to take it down. */
  creatorRequestUrl?: string;
  /** What the latest version needs; absent or empty on older registries. */
  dependencies?: ModDependency[];
  /** Mods that cannot be on together with this one. */
  conflicts?: string[];
  /** Only from registries that send them; the install confirmation reads the package. */
  capabilities?: string[] | null;
  updatedAt: string | null;
  downloadUrl: string;
  installedVersion: string | null;
  updateAvailable: boolean;
}

/** `registry::RegistryListing`, plus where the browser preview got it (`live` inside Tauri). */
export interface RegistryListing {
  registryUrl: string;
  count: number;
  mods: RegistryMod[];
  source?: "live" | "preview";
  offlineReason?: string;
}

/** `registry::InstalledPackage`. */
export interface InstalledPackage {
  id: string;
  name: string;
  version: string;
  kind: string;
  path: string;
  sha256: string;
  sizeBytes: number;
  replaced: string[];
}

/** `lib.rs` `RegistryInstall`. */
export interface RegistryInstall {
  installed: InstalledPackage;
  list: ModList;
  /** The mod was turned on in the active profile too. */
  enabled: boolean;
}

// --- Native mods built on this computer (src-tauri/src/native_build/) ------------------------------------------
// The commands and events of this part keep the field names their Rust structs serialize (snake_case).

/** `mods::NativeBuildState`: the build of one installed source-published native mod. */
export type NativeBuildState = "notNeeded" | "needsToolchain" | "needsBuild" | "building" | "ready" | "stale" | "failed";

/** `toolchain::ToolchainSource`: the launcher's own Rust, the player's rustup, or a `cargo` on PATH. */
export type ToolchainSource = "managed" | "rustup" | "path";

/** `toolchain::LinkerStatus`: the system linker rustc needs; the launcher never installs it. */
export type LinkerStatus =
  | { status: "ready" }
  | { status: "missing_msvc"; vswhere: boolean }
  | { status: "missing_xcode_clt" }
  | { status: "missing_cc" };

/** `native_toolchain_status` and `install_managed_toolchain`. */
export interface ToolchainStatus {
  /** `null`: no usable Rust compiler was found. */
  source: ToolchainSource | null;
  release: string | null;
  /** The target triple builds are made for. */
  host: string;
  linker: LinkerStatus;
  /** The version the managed install brings. */
  pinned: string;
  /** The oldest version that can build a mod. */
  min: string;
}

/** The `avenue://toolchain` event: one line of the managed install. */
export interface ToolchainProgress {
  line: string;
  done: boolean;
}

/** `inspect_native_source`: the downloaded source, its signature and policy checked, nothing built. */
export interface NativeSourceInspection {
  /** One-time token `start_native_build` takes. */
  token: string;
  /** The SHA-256 of the signed source package: what the player's consent is about. */
  sha256: string;
  trust: "official" | "reviewed";
  commit: string;
  repo_url: string;
  dependencies: number;
  build_scripts: number;
  proc_macros: number;
  /** Bytes of the source package. */
  size: number;
  /** A build of this source for this game version is already on disk. */
  cached: boolean;
}

/** `start_native_build`. A cached build starts nothing and sends no events. */
export interface BuildTicket {
  build_id: number;
  cached: boolean;
}

/** `native_build::FailReason`. */
export type BuildFailReason = "signature" | "policy" | "toolchain" | "compile" | "timeout" | "disk" | "io";

/** `native_build::Progress`, tagged by `phase`. */
export type NativeBuildProgress =
  | { phase: "verifying" }
  | { phase: "extracting" }
  | { phase: "resolving" }
  | { phase: "compiling"; done: number; total: number; unit: string }
  | { phase: "linking" }
  | { phase: "promoting" }
  | { phase: "done"; library: string; cached: boolean }
  | { phase: "failed"; reason: BuildFailReason; log_tail: string }
  | { phase: "cancelled" };

/** The `avenue://native-build` event (`native_build::BuildEvent`). */
export interface BuildEvent {
  build_id: number;
  mod_id: string;
  version: string;
  progress: NativeBuildProgress;
}

/** One entry of `list_native_builds`: the cache record of a built library. */
export interface NativeBuildSummary {
  /** The cache key's digest, which `remove_native_build` and `native_build_log` take. */
  digest: string;
  mod_id: string;
  version: string;
  target: string;
  api_line: string;
  toolchain: string;
  /** Unix seconds. */
  built_at: number;
}

export type FolderKind = "mods" | "settings" | "regions" | "gamedata" | "plugins" | "config" | "engine";

export type ViewId = "play" | "mods" | "discover" | "data" | "settings" | "console";
