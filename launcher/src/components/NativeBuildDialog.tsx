// The window of a native mod built on this computer: the question about its exact source, the Rust compiler it
// needs, the build's progress and its end. `nativeBuild.ts` holds the state machine and the sessions; this file only
// shows a session and turns the player's keys into its methods. The store lives as long as the window, so a build
// keeps going while its dialog is closed and the Mods and Discover pages show the same one.

import type { ComponentChildren } from "preact";
import { useEffect, useState } from "preact/hooks";

import { api, errText } from "../api";
import { useT, type I18n, type Key } from "../i18n";
import { installWithConsent } from "../installFlow";
import {
  cancellable,
  createBuildStore,
  ended,
  gateInstaller,
  progressOf,
  toolchainReady,
  type BuildPorts,
  type BuildSession,
  type BuildState,
  type BuildStore,
  type BuildTargetInfo,
  type FailureReason,
  type Step,
} from "../nativeBuild";
import type { RegistryInstaller } from "../registryInstall";
import { formatBytes, useLauncher } from "../state";
import type { LinkerStatus, ModInfo, RegistryMod } from "../types";
import { AccessBadge, PermissionSummary, safeText } from "./Permissions";
import { TriangleAlert } from "./lucide";
import { Button, Dialog, Status, cx } from "./ui";

export const apiPorts = (): BuildPorts => ({
  inspect: api.inspectNativeSource,
  toolchain: api.nativeToolchainStatus,
  installToolchain: api.installManagedToolchain,
  start: api.startNativeBuild,
  cancel: api.cancelNativeBuild,
  log: (buildId) => api.nativeBuildLog({ buildId }),
  onBuild: api.onNativeBuild,
  onToolchain: api.onToolchain,
});

/** The builds of this window. */
export const nativeBuilds: BuildStore = createBuildStore();

// --- What the player can do ------------------------------------------------------------------------------------

/** A key of the dialog. `hide` closes it while the work goes on; `close` closes it when there is nothing running. */
export type DialogAction = "accept" | "refuse" | "install-rust" | "check-toolchain" | "cancel" | "hide" | "close" | "retry" | "show-log";

/** The keys of the dialog in `s`, in the order they show (the main one last). */
export function actionsOf(s: BuildState): DialogAction[] {
  switch (s.stage) {
    case "needs-consent":
      return ["refuse", "accept"];
    case "verifying":
      return cancellable(s) ? ["cancel", "hide"] : ["hide"];
    case "toolchain-missing":
      return s.toolchain?.source === null ? ["close", "check-toolchain", "install-rust"] : ["close", "check-toolchain"];
    case "provisioning":
      return ["hide"];
    case "building":
      return cancellable(s) ? ["cancel", "hide"] : ["hide"];
    case "cached":
      return ["close"];
    case "ready":
      return ["show-log", "close"];
    case "failed":
      return s.buildId === null ? ["close", "retry"] : ["show-log", "close", "retry"];
    case "cancelled":
      return ["close", "retry"];
  }
}

/** What Escape and the backdrop do: never a yes, never a cancel of running work. At the question it is a no;
 *  while work runs the dialog only hides. */
export const escapeAction = (s: BuildState): DialogAction => (s.stage === "needs-consent" ? "refuse" : actionsOf(s).includes("hide") ? "hide" : "close");

/** Runs `a` on the session; `onClose` closes the dialog. `show-log` resolves the full log. */
export async function runAction(session: BuildSession, a: DialogAction, onClose: () => void): Promise<string | null> {
  switch (a) {
    case "accept":
      session.accept();
      break;
    case "refuse":
      session.refuse();
      onClose();
      break;
    case "install-rust":
      session.provision();
      break;
    case "check-toolchain":
      session.checkToolchain();
      break;
    case "cancel":
      await session.cancel();
      break;
    case "retry":
      session.retry();
      break;
    case "show-log":
      return session.fullLog();
    case "hide":
    case "close":
      onClose();
      break;
  }
  return null;
}

// --- The labels ---------------------------------------------------------------------------------------------------

const STEP_LABEL: Record<Exclude<Step, "compiling">, Key> = {
  source: "native.build.phase_source",
  package: "native.build.phase_package",
  signature: "native.build.phase_verifying",
  extracting: "native.build.phase_extracting",
  resolving: "native.build.phase_resolving",
  linking: "native.build.phase_linking",
  saving: "native.build.phase_promoting",
};

const FAILURE: Record<FailureReason, Key> = {
  signature: "native.build.err_signature",
  policy: "native.build.err_policy",
  toolchain: "native.build.err_toolchain",
  compile: "native.build.err_compile",
  timeout: "native.build.err_timeout",
  disk: "native.build.err_disk",
  io: "native.build.err_io",
  command: "native.build.err_command",
};

/** The sentence of what runs now. */
export function stepText(s: BuildState, t: I18n["t"]): string {
  if (s.step === "compiling") return t("native.build.phase_compiling", { done: s.done, total: s.total, unit: s.unit });
  return t(STEP_LABEL[s.step]);
}

/** The command that installs a missing linker, where there is one to type. */
const LINKER_FIX: Partial<Record<LinkerStatus["status"], string>> = {
  missing_msvc: 'winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"',
  missing_xcode_clt: "xcode-select --install",
};

const LINKER_TEXT: Record<Exclude<LinkerStatus["status"], "ready">, Key> = {
  missing_msvc: "native.toolchain.msvc_missing",
  missing_xcode_clt: "native.toolchain.xcode_missing",
  missing_cc: "native.toolchain.cc_missing",
};

function actionLabel(a: DialogAction, s: BuildState, t: I18n["t"]): string {
  switch (a) {
    case "accept":
      return t("native.build.consent_accept");
    case "refuse":
    case "cancel":
      return t("common.cancel");
    case "install-rust":
      return t("native.toolchain.install_managed", { version: s.toolchain?.pinned ?? "" });
    case "check-toolchain":
      return t("native.toolchain.check_again");
    case "hide":
      return t("native.build.background");
    case "close":
      return t("native.build.close");
    case "retry":
      return t("native.build.retry");
    case "show-log":
      return t("native.build.show_log");
  }
}

// --- The dialog -----------------------------------------------------------------------------------------------------

const TITLE_ID = "native-build-title";
const PRE = "max-h-48 overflow-auto rounded-md border border-line bg-bg p-2.5 font-mono text-[11px] leading-snug whitespace-pre-wrap text-ink-2";

/** One build as the dialog shows it. `fullLog`: the whole log once the player asked for it. */
export function NativeBuildPanel({ state: s, fullLog, onAction }: { state: BuildState; fullLog: string | null; onAction: (a: DialogAction) => void }) {
  const { t } = useT();
  const name = safeText(s.target.name, 120) || s.target.id;
  const actions = actionsOf(s);
  const main = actions[actions.length - 1];
  return (
    <Dialog
      open
      onClose={() => onAction(escapeAction(s))}
      labelledBy={TITLE_ID}
      alert={s.stage === "needs-consent"}
      className="flex max-h-[85vh] w-[520px] flex-col rounded-md border border-line-2 bg-raised p-5"
      data-native-build={s.target.id}
      data-stage={s.stage}
    >
      <h3 id={TITLE_ID} className="text-[15px] font-semibold text-ink">
        {t("native.build.title", { mod: name })}
      </h3>
      <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-1 text-xs text-ink-3">
        {/* Only a source signed by an Avenue key is ever built: it is reviewed code. */}
        <AccessBadge kind="native" curated />
        <span className="font-mono">{s.target.version}</span>
        {s.target.publisher && <span>{t("mods.by", { authors: safeText(s.target.publisher, 120) })}</span>}
      </div>
      <div className="mt-3 min-h-0 overflow-y-auto text-[13px] leading-relaxed text-ink-2" data-selectable>
        <Body s={s} name={name} />
        {fullLog !== null && (
          <pre className={cx(PRE, "mt-3 max-h-72")} data-full-log>
            {fullLog || t("native.build.log_empty")}
          </pre>
        )}
      </div>
      <div className="mt-5 flex flex-wrap justify-end gap-2">
        {actions.map((a) => (
          <Button
            key={a}
            variant={a === main && a !== "close" && a !== "hide" ? "primary" : "ghost"}
            disabled={a === "show-log" && fullLog !== null}
            data-autofocus={a === (s.stage === "needs-consent" ? "refuse" : main) ? "" : undefined}
            data-action={a}
            onClick={() => onAction(a)}
          >
            {actionLabel(a, s, t)}
          </Button>
        ))}
      </div>
    </Dialog>
  );
}

function Body({ s, name }: { s: BuildState; name: string }) {
  const { t } = useT();
  switch (s.stage) {
    case "needs-consent":
      return <Consent s={s} name={name} />;
    case "toolchain-missing":
      return <ToolchainMissing s={s} />;
    case "provisioning":
      return (
        <div data-provisioning>
          <p aria-live="polite">{t("native.toolchain.installing")}</p>
          {s.log.length > 0 && <pre className={cx(PRE, "mt-2")}>{s.log.join("\n")}</pre>}
        </div>
      );
    case "verifying":
      return <p aria-live="polite">{stepText(s, t)}</p>;
    case "building":
      return <Building s={s} />;
    case "cached":
      return <Status tone="ok">{t("native.build.cached")}</Status>;
    case "ready":
      return <Status tone="ok">{t("native.build.done", { mod: name })}</Status>;
    case "cancelled":
      return <Status tone="muted">{t("native.build.cancelled")}</Status>;
    case "failed": {
      const f = s.failure ?? { reason: "command" as const, detail: "" };
      return (
        <div data-failure={f.reason}>
          <p className="font-semibold text-bad" role="alert">
            {t(FAILURE[f.reason])}
          </p>
          {f.detail && (
            <pre className={cx(PRE, "mt-2")} data-log-tail>
              {f.detail}
            </pre>
          )}
        </div>
      );
    }
  }
}

function Fact({ label, children }: { label: string; children: ComponentChildren }) {
  return (
    <>
      <dt>{label}</dt>
      <dd className="min-w-0 truncate font-mono text-ink-2">{children}</dd>
    </>
  );
}

/** The question: what is built, from where, and that it runs without the sandbox. Nothing runs before the yes. */
function Consent({ s, name }: { s: BuildState; name: string }) {
  const { t, tn } = useT();
  const i = s.inspection!;
  return (
    <div data-consent>
      <p>{t("native.build.consent_body", { mod: name, commit: i.commit.slice(0, 12) })}</p>
      <div className="mt-3 flex gap-2 rounded-md border-2 border-bad bg-bad/10 p-3 text-xs font-semibold text-bad" role="alert" data-unsandboxed>
        <TriangleAlert className="mt-0.5 size-4 shrink-0" aria-hidden />
        <span>{t("native.build.consent_unsandboxed")}</span>
      </div>
      <p className="mt-3 text-xs text-ok" data-trust={i.trust}>
        {t(i.trust === "official" ? "native.build.trust_official" : "native.build.trust_reviewed")}
      </p>
      <ul className="mt-2 list-inside list-disc text-xs">
        <li>{tn("native.build.consent_deps", i.dependencies)}</li>
        {i.build_scripts > 0 && <li data-build-scripts>{tn("native.build.consent_scripts", i.build_scripts)}</li>}
        {i.proc_macros > 0 && <li data-proc-macros>{tn("native.build.consent_macros", i.proc_macros)}</li>}
      </ul>
      {s.manifest && <PermissionSummary kind={s.manifest.accessKind} capabilities={s.manifest.capabilities} curated className="mt-3" />}
      <dl className="mt-3 grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 text-xs text-ink-3">
        <Fact label={t("native.build.source")}>
          <span title={i.repo_url}>{safeText(i.repo_url, 200)}</span>
        </Fact>
        <Fact label={t("native.build.commit")}>
          <span title={i.commit}>{i.commit}</span>
        </Fact>
        <Fact label="SHA-256">
          <span title={i.sha256}>{i.sha256}</span>
        </Fact>
        <Fact label={t("native.build.size")}>{formatBytes(i.size)}</Fact>
      </dl>
    </div>
  );
}

/** Rust or the system linker is missing: Avenue installs the first only when asked, and never the second. */
function ToolchainMissing({ s }: { s: BuildState }) {
  const { t } = useT();
  const tc = s.toolchain!;
  const fix = LINKER_FIX[tc.linker.status];
  return (
    <div data-toolchain={tc.source === null ? "rust" : tc.linker.status}>
      <h4 className="text-xs font-semibold text-ink">{t("native.toolchain.title")}</h4>
      {tc.source === null ? (
        <>
          <p className="mt-1">{t("native.toolchain.missing", { min: tc.min })}</p>
          <p className="mt-1 text-xs text-ink-3">{t("native.toolchain.managed_note")}</p>
        </>
      ) : (
        <>
          {tc.release && <p className="mt-1 text-xs text-ok">{t("native.toolchain.ready", { version: tc.release })}</p>}
          {tc.linker.status !== "ready" && <p className="mt-1">{t(LINKER_TEXT[tc.linker.status])}</p>}
          {fix && (
            <pre className={cx(PRE, "mt-2")} data-linker-fix>
              {fix}
            </pre>
          )}
        </>
      )}
    </div>
  );
}

function Building({ s }: { s: BuildState }) {
  const { t } = useT();
  const p = progressOf(s);
  return (
    <div data-building>
      {s.toolchain && toolchainReady(s.toolchain) && s.toolchain.release && <p className="text-xs text-ink-3">{t("native.toolchain.ready", { version: s.toolchain.release })}</p>}
      <p className="mt-1" aria-live="polite">
        {s.cancelling ? t("native.build.cancelling") : stepText(s, t)}
      </p>
      <div
        className="mt-2 h-1.5 overflow-hidden rounded-full bg-raised-2"
        role="progressbar"
        aria-label={t("native.build.progress")}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={p === null ? undefined : Math.round(p * 100)}
      >
        <div className={cx("h-full bg-brand transition-[width]", p === null && "w-1/3 animate-pulse")} style={p === null ? undefined : { width: `${Math.round(p * 100)}%` }} />
      </div>
      {s.log.length > 0 && <pre className={cx(PRE, "mt-3")}>{s.log.join("\n")}</pre>}
    </div>
  );
}

// --- Wiring ---------------------------------------------------------------------------------------------------------

/** A function that renders the component again. */
function useRerender(): () => void {
  const [, set] = useState(0);
  return () => set((n) => n + 1);
}

/** Re-renders on every change of `store` (a session opened, closed, or moved on). */
export function useBuildStore(store: BuildStore = nativeBuilds): BuildStore {
  const changed = useRerender();
  useEffect(() => store.subscribe(changed), [store]);
  return store;
}

/** One session in its dialog, the full log kept while the dialog is open. */
export function NativeBuildDialog({ session, onClose }: { session: BuildSession; onClose: () => void }) {
  const changed = useRerender();
  const [fullLog, setFullLog] = useState<string | null>(null);
  useEffect(() => session.subscribe(changed), [session]);
  const s = session.state();
  // A new run has its own log.
  useEffect(() => setFullLog(null), [s.buildId]);
  const onAction = (a: DialogAction) =>
    void runAction(session, a, onClose).then(
      (log) => a === "show-log" && setFullLog(log ?? ""),
      (e) => a === "show-log" && setFullLog(errText(e)),
    );
  return <NativeBuildPanel state={s} fullLog={ended(s) ? fullLog : null} onAction={onAction} />;
}

/** The dialog of the build the store shows, if any. Each page that starts builds renders one. */
export function NativeBuildHost({ store = nativeBuilds }: { store?: BuildStore }) {
  useBuildStore(store);
  const session = store.shown();
  if (!session) return null;
  return <NativeBuildDialog key={session.state().target.id} session={session} onClose={() => store.close()} />;
}

/** The build target of an installed mod. */
export const targetOfMod = (m: ModInfo): BuildTargetInfo => ({ id: m.id, version: m.version, name: m.name, publisher: m.authors.join(", ") });

/** The installer of a page with native mods going to the build dialog: their package is installed by the same
 *  question that accepts the build, unless this version is already installed. */
export function useNativeInstall(base: RegistryInstaller, store: BuildStore = nativeBuilds): { installer: RegistryInstaller; build: (m: ModInfo) => void } {
  const { mods, setMods, refreshMods } = useLauncher();
  useBuildStore(store);
  const finished = () => void refreshMods();
  const openNative = (m: RegistryMod) => {
    const installed = mods?.mods.some((x) => x.id === m.id && x.version === m.version) ?? false;
    const install: BuildPorts["install"] = (ask) =>
      installWithConsent(m, {
        inspect: (mod) => api.inspectRegistryMod(mod),
        ask: (_mod, manifest) => ask(manifest),
        install: async (mod, token) => setMods((await api.downloadRegistryMod(mod, token)).list),
      });
    const publisher = m.creatorDisplayName ?? m.creatorUsername ?? "";
    store.open({ id: m.id, version: m.version, name: m.name, publisher }, { ...apiPorts(), ...(installed ? {} : { install }), finished });
  };
  return {
    installer: gateInstaller(base, openNative),
    build: (m) => store.open(targetOfMod(m), { ...apiPorts(), finished }),
  };
}
