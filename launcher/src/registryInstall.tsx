// A registry install as a window shows it: several can run at once, each with its phase or its failure; every one
// reads the package first and asks the player about what it can do (`installWithConsent`), one question at a time.
// Discover's cards and the mod page install through it.

import type { JSX } from "preact";
import { useState } from "preact/hooks";

import { api, errText, type InstallPhase } from "./api";
import { Ico } from "./components/avenue-ui";
import { PermissionDialog } from "./components/Permissions";
import { cx, useToast } from "./components/ui";
import { useT } from "./i18n";
import { installWithConsent } from "./installFlow";
import { useLauncher } from "./state";
import type { PackageManifest, RegistryInstall, RegistryMod } from "./types";

export interface RegistryInstaller {
  /** The phase of a running install of `m` (reading the package and the question count as downloading). */
  phase: (m: RegistryMod) => InstallPhase | undefined;
  /** Why the last install of `m` failed, if it did. */
  failed: (m: RegistryMod) => string | undefined;
  /** Reads the package, asks the player, then installs it. */
  request: (m: RegistryMod) => Promise<void>;
  /** The permission question waiting for the player, to render once. */
  dialog: JSX.Element | null;
}

/** `onInstalled` runs after each install, with the registry entry and what the backend installed. */
export function useRegistryInstall(onInstalled?: (m: RegistryMod, r: RegistryInstall) => void): RegistryInstaller {
  const { mods: installedMods, setMods } = useLauncher();
  const toast = useToast();
  const { t } = useT();
  /** The installs running now, by slug: several can run at once, each card shows its own phase. */
  const [installing, setInstalling] = useState<Record<string, InstallPhase>>({});
  const [failed, setFailed] = useState<Record<string, string>>({});
  /** Packages being read before their permissions can be asked. */
  const [inspecting, setInspecting] = useState<Record<string, boolean>>({});
  /** Permission questions in arrival order: one never replaces another under the player's cursor. */
  const [asking, setAsking] = useState<{ mod: RegistryMod; manifest: PackageManifest; answer: (allowed: boolean) => void }[]>([]);

  function refused(m: RegistryMod, e: unknown) {
    const msg = errText(e);
    setFailed((f) => ({ ...f, [m.slug]: msg }));
    toast("bad", msg.includes("SHA-256") ? t("discover.sha_refused") : t("discover.install_failed"), msg);
  }

  async function install(m: RegistryMod, inspectToken?: string) {
    if (installing[m.slug]) return;
    const phase = (p: InstallPhase) => setInstalling((s) => ({ ...s, [m.slug]: p }));
    phase("downloading");
    setFailed((f) => ({ ...f, [m.slug]: "" }));
    try {
      const r = await api.downloadRegistryMod(m, inspectToken, phase);
      setMods(r.list);
      onInstalled?.(m, r);
      toast(
        "ok",
        t("discover.installed_toast", { name: r.installed.name, version: r.installed.version }),
        t("discover.installed_body", { sha: r.installed.sha256.slice(0, 16), path: r.installed.path }) + (r.enabled ? ` ${t("discover.turned_on")}` : ""),
      );
    } catch (e) {
      refused(m, e);
    } finally {
      setInstalling(({ [m.slug]: _, ...rest }) => rest);
    }
  }

  async function request(m: RegistryMod) {
    setInspecting((s) => ({ ...s, [m.slug]: true }));
    setFailed((f) => ({ ...f, [m.slug]: "" }));
    try {
      await installWithConsent(m, {
        inspect: (mod) => api.inspectRegistryMod(mod).finally(() => setInspecting(({ [mod.slug]: _, ...rest }) => rest)),
        // One question per mod: a second request while it is open is a "no".
        ask: (mod, manifest) =>
          new Promise<boolean>((answer) =>
            setAsking((q) => (q.some((x) => x.mod.slug === mod.slug) ? (answer(false), q) : [...q, { mod, manifest, answer }])),
          ),
        install,
      });
    } catch (e) {
      refused(m, e);
    }
  }

  const q = asking[0];
  const dialog = q ? (
    <PermissionDialog
      key={q.mod.slug}
      manifest={q.manifest}
      author={q.mod.creatorUsername ? `@${q.mod.creatorUsername}` : q.manifest.authors.join(", ")}
      curated={q.mod.verified}
      action="install"
      onClose={() => {
        q.answer(false);
        setAsking((rest) => rest.slice(1));
      }}
      dependencyAccess={Object.fromEntries((installedMods?.mods ?? []).map((x) => [x.id, { accessKind: x.accessKind, capabilities: x.capabilities }]))}
      onAllow={() => q.answer(true)}
      notice={
        !q.mod.verified && (
          <div className="mt-3 text-xs text-warn">
            <p>{t("discover.confirm_body")}</p>
            {q.mod.securityWarning && <p className="mt-1">{q.mod.securityWarning}</p>}
          </div>
        )
      }
      details={
        <dl className="mt-4 grid grid-cols-[auto_1fr] gap-x-3 text-xs text-ink-3">
          <dt>SHA-256</dt>
          <dd className="truncate font-mono text-ink-2" title={q.mod.sha256}>
            {q.mod.sha256.slice(0, 24)}…
          </dd>
        </dl>
      }
    />
  ) : null;

  return {
    phase: (m) => installing[m.slug] ?? (inspecting[m.slug] || asking.some((x) => x.mod.slug === m.slug) ? "downloading" : undefined),
    failed: (m) => failed[m.slug] || undefined,
    request,
    dialog,
  };
}

/** Install, Update, Installed, a running install's phase, or View page for a classic plugin. */
export function InstallAction({ mod: m, phase, onInstall, onPage }: { mod: RegistryMod; phase?: InstallPhase; onInstall: () => void; onPage: () => void }) {
  const { t } = useT();
  if (phase) return <InstallProgress phase={phase} />;
  if (m.format === "classic")
    return (
      <button type="button" className="btn btn-sm" onClick={onPage} title={t("discover.classic_tip")}>
        <span className="btn-face">
          {t("discover.view_page")}
          <Ico name="external" size={14} />
        </span>
      </button>
    );
  if (m.installedVersion !== null && !m.updateAvailable)
    return (
      <span className="mod-installed">
        <Ico name="check" size={14} />
        {t("discover.installed")}
      </span>
    );
  return (
    <button
      type="button"
      className={cx("btn btn-sm", m.updateAvailable && "btn-brand")}
      onClick={onInstall}
      disabled={!m.sha256}
      title={m.updateAvailable ? t("discover.installed_version", { version: m.installedVersion ?? "" }) : m.verified ? undefined : t("discover.confirm_tip")}
    >
      <span className="btn-face">{m.updateAvailable ? t("discover.update") : m.verified ? t("discover.install") : t("discover.install_confirm")}</span>
    </button>
  );
}

/** A running install: the phase in words and a bar (indeterminate while downloading, nearly full while the
 *  SHA-256 is checked and the package copied). */
export function InstallProgress({ phase }: { phase: InstallPhase }) {
  const { t } = useT();
  return (
    <div className="flex w-28 flex-col items-end gap-1.5" role="status" aria-live="polite">
      <span className="text-xs text-ink-2">{phase === "downloading" ? t("discover.downloading") : t("discover.installing")}</span>
      <span className="relative h-1 w-full overflow-hidden rounded-full bg-white/[0.06]">
        {phase === "downloading" ? (
          <span className="absolute inset-y-0 w-2/5 animate-[indeterminate_1.1s_ease-in-out_infinite] rounded-full bg-brand" />
        ) : (
          <span className="absolute inset-y-0 left-0 w-[85%] rounded-full bg-brand transition-[width] duration-500" />
        )}
      </span>
    </div>
  );
}
