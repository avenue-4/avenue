// What a mod may do, in the player's words: the confirmation asked before an install or an enable, and the compact
// badges and list on cards and rows. Capabilities limit sandboxed mods only; native code is never presented as
// limited. Native code that nobody verified (sideloaded, or unverified in the registry) carries one warning badge;
// built-in and verified native code carries a plain one.

import { safeText } from "@avenue/ui";
import type { ComponentChildren } from "preact";
import { ShieldCheck, TriangleAlert } from "./lucide";

import { useT, type Key } from "../i18n";
import type { AccessKind, ModDependency, ModOrigin, PackageManifest } from "../types";
import { ModRelations } from "./ModRelations";
import { ConfirmDialog, cx } from "./ui";

/** Package text made safe to show, and the badge of a registry mod: one copy, in `@avenue/ui`. */
export { accessKindOf, safeText } from "@avenue/ui";

/** `mods::CAPABILITIES`, each with its sentence. */
const CAPABILITY: Record<string, Key> = {
  funds: "perm.cap_funds",
  traffic: "perm.cap_traffic",
  "render-hints": "perm.cap_render_hints",
  persistence: "perm.cap_persistence",
  camera: "perm.cap_camera",
  shaders: "perm.cap_shaders",
  "sim-read": "perm.cap_sim_read",
  "sim-write": "perm.cap_sim_write",
  terrain: "perm.cap_terrain",
  lots: "perm.cap_lots",
  networks: "perm.cap_networks",
  disasters: "perm.cap_disasters",
  audio: "perm.cap_audio",
  ui: "perm.cap_ui",
  input: "perm.cap_input",
  cheats: "perm.cap_cheats",
  "world-write": "perm.cap_world_write",
  resources: "perm.cap_resources",
  export: "perm.cap_export",
  rules: "perm.cap_rules",
  "world-edit-bulk": "perm.cap_world_edit_bulk",
};

const BADGE: Record<AccessKind, Key> = { content: "perm.badge_content", wasm: "perm.badge_wasm", ui: "perm.badge_ui", native: "perm.badge_native" };

/** The longest mod title the confirmation shows. */
const TITLE_MAX = 120;
const REASON_MAX = 500;

/** The amber callout of a mod whose saved cities do not open in the original game, with the mod's own reason. */
export function CompatibilityWarning({ reason, className }: { reason?: string; className?: string }) {
  const { t } = useT();
  const why = safeText(reason, REASON_MAX);
  return (
    <div className={cx("flex gap-2 rounded-md border-2 border-warn bg-warn/10 p-3 text-xs font-semibold text-warn", className)} role="alert" data-compat-warning>
      <TriangleAlert className="mt-0.5 size-4 shrink-0" aria-hidden />
      <span>
        {t("perm.compat_body")}
        {why && <span className="mt-1 block font-normal">{t("perm.compat_reason", { reason: why })}</span>}
      </span>
    </div>
  );
}

/** What a required mod asks for, when it is known from an installed or staged package. */
export type DependencyAccess = { accessKind?: AccessKind; capabilities: string[] | null };

const TAG = "inline-block rounded-[3px] border px-1.5 py-px text-[11px] font-medium whitespace-nowrap";

/** What the mod runs. Native code nobody verified gets the single warning badge instead of the plain one. */
export function AccessBadge({ kind, curated }: { kind: AccessKind; curated: boolean }) {
  const { t } = useT();
  const unverified = kind === "native" && !curated;
  return (
    <span className={cx(TAG, unverified ? "border-warn/60 text-warn" : "border-line-2 text-ink-2")} data-access={kind} data-unverified={unverified || undefined}>
      {t(unverified ? "perm.badge_native_unverified" : BADGE[kind])}
    </span>
  );
}

/** The compact badges of an installed mod: what it runs, and Official or Verified when it is curated. */
export function ModBadges({ kind, origin, className }: { kind: AccessKind; origin: ModOrigin; className?: string }) {
  const { t } = useT();
  const curated = origin === "builtIn" || origin === "verified";
  return (
    <span className={cx("inline-flex flex-wrap items-center gap-1", className)} data-origin={origin}>
      <AccessBadge kind={kind} curated={curated} />
      {origin === "builtIn" && <span className={cx(TAG, "border-line-2 text-ink-2")}>{t("perm.badge_official")}</span>}
      {origin === "verified" && <span className={cx(TAG, "border-ok/50 text-ok")}>{t("perm.badge_verified")}</span>}
    </span>
  );
}

/** The badge of a classic plugin placed by hand in the Plugins folder. */
export function LegacyBadge({ className }: { className?: string }) {
  const { t } = useT();
  return (
    <span className={cx(TAG, "border-line-2 text-ink-3", className)} data-legacy-badge>
      {t("mods.legacy_badge")}
    </span>
  );
}

/** The sentence of one capability (`perm.cap_*`). */
export function capabilitySentence(capability: string, t: (k: Key) => string): string {
  return t(CAPABILITY[capability] ?? "perm.cap_other");
}

/** The sentences for what a mod asks. `null` capabilities: not known until the package is read. */
function permissionLines(kind: AccessKind, capabilities: string[] | null | undefined, t: (k: Key) => string): string[] {
  if (!capabilities) return [t("perm.unknown")];
  if (capabilities.length === 0) {
    if (kind === "native") return [];
    return [t(kind === "wasm" ? "perm.none_code" : "perm.none")];
  }
  return capabilities.map((c) => t(CAPABILITY[c] ?? "perm.cap_other"));
}

/** The badge and the permissions of one card or row. `curated`: built in, or verified by the registry. */
export function PermissionSummary({ kind, capabilities, curated, className }: { kind: AccessKind; capabilities?: string[] | null; curated: boolean; className?: string }) {
  const { t } = useT();
  const lines = permissionLines(kind, capabilities, t);
  return (
    <div className={cx("text-xs text-ink-3", className)} data-permissions>
      <AccessBadge kind={kind} curated={curated} />
      {lines.length > 0 && (
        <ul className="mt-1 list-inside list-disc">
          {lines.map((line, i) => (
            <li key={i}>{line}</li>
          ))}
        </ul>
      )}
    </div>
  );
}

function Heading({ children }: { children: ComponentChildren }) {
  return <h4 className="mt-4 mb-1 text-xs font-semibold text-ink">{children}</h4>;
}

export function PermissionDialog({
  manifest: m,
  author,
  linked,
  curated = !!linked,
  action,
  confirm,
  notice,
  details,
  dependencyAccess,
  onClose,
  onAllow,
}: {
  manifest: PackageManifest;
  author: string;
  /** Built into the engine: there is no package file of its own. */
  linked?: boolean;
  /** Built in, or verified by the registry: native code then asks without the red warning. */
  curated?: boolean;
  action: "install" | "enable";
  /** The confirm button, when it should say more than "Allow". */
  confirm?: string;
  /** Why to think twice, above the permissions. */
  notice?: ComponentChildren;
  /** Package facts, below everything else. */
  details?: ComponentChildren;
  /** What the required mods ask for, by id; a dependency not listed is not known yet. */
  dependencyAccess?: Record<string, DependencyAccess>;
  onClose: () => void;
  onAllow: () => void;
}) {
  const { t, rich } = useT();
  const native = m.accessKind === "native";
  const unverified = native && !curated;
  const lines = permissionLines(m.accessKind, m.capabilities, t);
  const dependencies: ModDependency[] = Object.entries(m.dependencies ?? {}).map(([id, version]) => ({ id: safeText(id, 64), version: safeText(version, 64), settings: m.pinned?.[id] ?? {} }));
  const name = safeText(m.name, TITLE_MAX) || m.id;
  return (
    <ConfirmDialog
      open
      caution
      wide
      danger={unverified}
      title={t(action === "install" ? "perm.title_install" : "perm.title_enable", { name })}
      confirm={confirm ?? t(action === "install" ? "perm.allow_install" : "perm.allow_enable")}
      onClose={onClose}
      onConfirm={onAllow}
      body={
        <div data-selectable>
          <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-ink-3">
            <AccessBadge kind={m.accessKind} curated={curated} />
            <span className="font-mono">{m.version}</span>
            <span>{t("mods.by", { authors: safeText(author, TITLE_MAX) || t("discover.unknown") })}</span>
          </div>
          {notice}
          {m.breaksOriginalSaves && <CompatibilityWarning reason={m.compatibilityReason} className="mt-3" />}
          {unverified && (
            <div className="mt-3 flex gap-2 rounded-md border-2 border-bad bg-bad/10 p-3 font-semibold text-bad" role="alert">
              <TriangleAlert className="mt-0.5 size-4 shrink-0" aria-hidden />
              <span>{t("perm.native_warning")}</span>
            </div>
          )}
          {lines.length > 0 && (
            <>
              <Heading>{t("perm.permissions")}</Heading>
              <ul className="list-inside list-disc text-xs">
                {lines.map((line, i) => (
                  <li key={i}>{line}</li>
                ))}
              </ul>
            </>
          )}
          <Heading>{t("perm.access")}</Heading>
          <p className="text-xs">{rich(linked ? "perm.scope_linked" : "perm.scope_package", { id: m.id })}</p>
          {m.hasSaveData && <p className="mt-1 text-xs">{t("perm.scope_save")}</p>}
          {native ? (
            <>
              <p className={cx("mt-1 text-xs", unverified ? "text-bad" : "text-ink-3")}>{t("perm.native_unlimited")}</p>
              {m.nativeBuild === "source" && (
                <p className="mt-1 text-xs text-ink-3" data-native-source>
                  {t("perm.native_source")}
                </p>
              )}
            </>
          ) : (
            <div className="mt-2 flex gap-2 rounded-md border border-ok/40 bg-ok/10 p-3 text-xs text-ok" data-sandbox>
              <ShieldCheck className="size-4 shrink-0" aria-hidden />
              <span>
                <strong className="block">{t("perm.sandbox_title")}</strong>
                {t("perm.sandbox_body")}
              </span>
            </div>
          )}
          {dependencies.length > 0 && (
            <>
              <Heading>{t("perm.deps_heading")}</Heading>
              <ul className="list-inside list-disc text-xs" data-dependency-permissions>
                {Object.keys(m.dependencies ?? {}).map((id) => {
                  const access = dependencyAccess?.[id];
                  const lines = access ? permissionLines(access.accessKind ?? "content", access.capabilities, t) : [t("perm.dep_unknown")];
                  return (
                    <li key={id}>
                      <span className="font-mono">{safeText(id, 64)}</span>: {lines.length > 0 ? lines.join("; ") : t("perm.none")}
                    </li>
                  );
                })}
              </ul>
            </>
          )}
          <ModRelations dependencies={dependencies} conflicts={m.conflicts ?? []} className="mt-4" />
          {details}
        </div>
      }
    />
  );
}
