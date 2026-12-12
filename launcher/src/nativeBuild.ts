// The install of a native mod published as source: check the source, ask the player, install the mod's package, find
// a compiler, build. Apart from the window that shows it: `reduceBuild` is the pure state machine, a session drives
// it through the backend (`BuildPorts`: the commands and events of `api.ts`), and the store keeps sessions alive
// while their dialog is closed. Nothing here imports Tauri or Preact.

import type {
  BuildEvent,
  BuildFailReason,
  BuildTicket,
  NativeBuildProgress,
  NativeBuildState,
  NativeSourceInspection,
  PackageManifest,
  RegistryMod,
  ToolchainProgress,
  ToolchainStatus,
} from "./types";

export type Stage = "verifying" | "needs-consent" | "toolchain-missing" | "provisioning" | "building" | "cached" | "ready" | "failed" | "cancelled";

/** What `verifying` and `building` are doing now. */
export type Step = "source" | "package" | "signature" | "extracting" | "resolving" | "compiling" | "linking" | "saving";

/** The mod being built, as the window knows it before the source is read. */
export interface BuildTargetInfo {
  id: string;
  version: string;
  name: string;
  publisher: string;
}

/** `command`: a command itself failed; its message is the backend's own. */
export type FailureReason = BuildFailReason | "command";

export interface BuildState {
  stage: Stage;
  step: Step;
  target: BuildTargetInfo;
  inspection: NativeSourceInspection | null;
  /** The mod's package, when this install also installs it. */
  manifest: PackageManifest | null;
  /** The source SHA-256 the player said yes to. */
  accepted: string | null;
  toolchain: ToolchainStatus | null;
  buildId: number | null;
  done: number;
  total: number;
  unit: string;
  /** The last crates compiled, or the last lines of the compiler's install. */
  log: string[];
  failure: { reason: FailureReason; detail: string } | null;
  cancelling: boolean;
}

export type BuildAction =
  | { type: "inspected"; inspection: NativeSourceInspection; manifest: PackageManifest | null }
  | { type: "accept" }
  | { type: "toolchain"; status: ToolchainStatus }
  | { type: "provision" }
  | { type: "toolchain-line"; line: string }
  | { type: "starting" }
  | { type: "ticket"; ticket: BuildTicket }
  | { type: "event"; event: BuildEvent }
  /** The player's cancel; at the question it is a no. */
  | { type: "cancel" }
  /** `killed`: false when the build had already ended. */
  | { type: "cancel-answered"; killed: boolean }
  | { type: "error"; message: string }
  | { type: "retry" };

const LOG_LINES = 8;

/** The order of the build's own phases: an event of an earlier one is late and ignored. */
const RANK: Record<Step, number> = { source: 0, package: 0, signature: 1, extracting: 2, resolving: 3, compiling: 4, linking: 5, saving: 6 };
const STEP_OF = { verifying: "signature", extracting: "extracting", resolving: "resolving", linking: "linking", promoting: "saving" } as const;

export const initialState = (target: BuildTargetInfo): BuildState => ({
  stage: "verifying",
  step: "source",
  target,
  inspection: null,
  manifest: null,
  accepted: null,
  toolchain: null,
  buildId: null,
  done: 0,
  total: 0,
  unit: "",
  log: [],
  failure: null,
  cancelling: false,
});

/** Over: nothing more happens unless the player retries. */
export const ended = (s: BuildState) => s.stage === "cached" || s.stage === "ready" || s.stage === "failed" || s.stage === "cancelled";

/** Work is under way without the player: closing the dialog leaves it going. */
export const running = (s: BuildState) => s.stage === "verifying" || s.stage === "provisioning" || s.stage === "building";

/** Whether Cancel stops what runs now. The package install and the compiler install have no way to be stopped. */
export const cancellable = (s: BuildState) => !s.cancelling && (s.stage === "building" || (s.stage === "verifying" && s.step !== "package"));

export const toolchainReady = (s: ToolchainStatus) => s.source !== null && s.linker.status === "ready";

export const canStart = (s: ToolchainStatus, consented: boolean) => consented && toolchainReady(s);

const tail = (log: string[], line: string) => (log[log.length - 1] === line ? log : [...log, line].slice(-LOG_LINES));

const failed = (s: BuildState, reason: FailureReason, detail: string): BuildState => ({ ...s, stage: "failed", cancelling: false, failure: { reason, detail } });

function applyProgress(s: BuildState, p: NativeBuildProgress): BuildState {
  switch (p.phase) {
    case "done":
      return { ...s, stage: p.cached ? "cached" : "ready", cancelling: false };
    case "failed":
      return failed(s, p.reason, p.log_tail.trimEnd());
    case "cancelled":
      return { ...s, stage: "cancelled", cancelling: false };
    case "compiling": {
      if (RANK[s.step] > RANK.compiling || (s.step === "compiling" && p.done < s.done)) return s;
      return { ...s, stage: "building", step: "compiling", done: p.done, total: p.total, unit: p.unit, log: tail(s.log, p.unit) };
    }
    default: {
      const step = STEP_OF[p.phase];
      if (RANK[step] <= RANK[s.step]) return s;
      return { ...s, step, stage: RANK[step] > RANK.compiling ? "building" : "verifying" };
    }
  }
}

/** The next state. An action that does not apply to the current state returns that same state. */
export function reduceBuild(s: BuildState, a: BuildAction): BuildState {
  switch (a.type) {
    case "inspected": {
      if (s.stage !== "verifying") return s;
      const next = { ...s, inspection: a.inspection, manifest: a.manifest };
      // The question is about one exact source: without its digest there is nothing to say yes to.
      if (!/^[0-9a-f]{64}$/.test(a.inspection.sha256 ?? "")) return failed(next, "signature", "");
      if (s.accepted !== a.inspection.sha256) return { ...next, stage: "needs-consent", accepted: null };
      return { ...next, step: a.manifest ? "package" : "signature" };
    }
    case "accept":
      if (s.stage !== "needs-consent") return s;
      return { ...s, stage: "verifying", step: s.manifest ? "package" : "signature", accepted: s.inspection!.sha256 };
    case "toolchain":
      if (s.buildId !== null || !(s.stage === "verifying" || s.stage === "toolchain-missing" || s.stage === "provisioning")) return s;
      return { ...s, toolchain: a.status, stage: toolchainReady(a.status) ? "verifying" : "toolchain-missing" };
    case "provision":
      return s.stage === "toolchain-missing" && s.toolchain?.source === null ? { ...s, stage: "provisioning", log: [] } : s;
    case "toolchain-line":
      return s.stage === "provisioning" ? { ...s, log: tail(s.log, a.line) } : s;
    case "starting":
      return s.stage === "verifying" ? { ...s, step: "signature", log: [] } : s;
    case "ticket":
      if (s.stage !== "verifying") return s;
      return { ...s, buildId: a.ticket.build_id, stage: a.ticket.cached ? "cached" : "verifying" };
    case "event": {
      const e = a.event;
      if (ended(s) || s.buildId === null || e.build_id !== s.buildId || e.mod_id !== s.target.id || e.version !== s.target.version) return s;
      return applyProgress(s, e.progress);
    }
    case "cancel":
      if (s.stage !== "needs-consent" && !cancellable(s)) return s;
      return s.buildId === null ? { ...s, stage: "cancelled" } : { ...s, cancelling: true };
    case "cancel-answered":
      if (!s.cancelling) return s;
      return a.killed ? { ...s, stage: "cancelled", cancelling: false } : { ...s, cancelling: false };
    case "error":
      return ended(s) ? s : failed(s, "command", a.message);
    case "retry":
      if (s.stage !== "failed" && s.stage !== "cancelled") return s;
      return { ...initialState(s.target), accepted: s.accepted };
  }
}

/** How far the build is, 0 to 1; `null` while that is not measurable. */
export function progressOf(s: BuildState): number | null {
  if (s.stage !== "building") return null;
  if (s.step !== "compiling") return 1;
  return s.total > 0 ? Math.min(1, s.done / s.total) : null;
}

// --- The session ------------------------------------------------------------------------------------------------

/** The backend as one build needs it (`api.ts`). */
export interface BuildPorts {
  inspect(id: string, version: string): Promise<NativeSourceInspection>;
  toolchain(): Promise<ToolchainStatus>;
  installToolchain(): Promise<ToolchainStatus>;
  start(token: string): Promise<BuildTicket>;
  cancel(buildId: number): Promise<boolean>;
  log(buildId: number): Promise<string>;
  onBuild(cb: (e: BuildEvent) => void): Promise<() => void>;
  onToolchain(cb: (p: ToolchainProgress) => void): Promise<() => void>;
  /** Left out for a mod already installed. Otherwise reads the mod's package, calls `ask` with its manifest and
   *  installs it only on a yes (`installWithConsent`); resolves whether it installed. */
  install?(ask: (manifest: PackageManifest) => Promise<boolean>): Promise<boolean>;
  /** A library is ready: the installed mods changed. */
  finished?(): void;
}

export interface BuildSession {
  state(): BuildState;
  subscribe(listener: () => void): () => void;
  start(): void;
  accept(): void;
  refuse(): void;
  provision(): void;
  checkToolchain(): void;
  cancel(): Promise<void>;
  retry(): void;
  fullLog(): Promise<string>;
  /** Stops listening. An unanswered question becomes a no. */
  dispose(): void;
}

const message = (e: unknown) => (typeof e === "string" ? e : e instanceof Error ? e.message : JSON.stringify(e));

export function createBuildSession(target: BuildTargetInfo, ports: BuildPorts): BuildSession {
  let state = initialState(target);
  const listeners = new Set<() => void>();
  /** A newer run (a retry, a cancel before there is a ticket) voids what an older one still gets back. */
  let run = 0;
  let answer: ((allowed: boolean) => void) | null = null;
  let installed = false;
  /** Events that arrive while `start` has not answered: which build is ours is not known yet. */
  let early: BuildEvent[] | null = null;
  let listening: Promise<(() => void)[]> | null = null;

  function dispatch(action: BuildAction) {
    const next = reduceBuild(state, action);
    if (next === state) return;
    const was = state.stage;
    state = next;
    if (was !== next.stage && (next.stage === "ready" || next.stage === "cached")) ports.finished?.();
    listeners.forEach((l) => l());
  }

  const listen = () =>
    (listening ??= Promise.all([
      ports.onBuild((event) => (early ? void early.push(event) : dispatch({ type: "event", event }))),
      ports.onToolchain((p) => dispatch({ type: "toolchain-line", line: p.line })),
    ]));

  const respond = (allowed: boolean) => {
    const waiting = answer;
    answer = null;
    waiting?.(allowed);
  };

  /** Shows the question unless this exact source was already accepted. */
  function consent(mine: number, inspection: NativeSourceInspection, manifest: PackageManifest | null): Promise<boolean> {
    if (mine !== run) return Promise.resolve(false);
    dispatch({ type: "inspected", inspection, manifest });
    if (state.stage === "needs-consent") return new Promise((resolve) => (answer = resolve));
    return Promise.resolve(state.stage === "verifying");
  }

  /** Runs one step; a failure of it shows unless a newer run took over. */
  async function guarded(mine: number, step: () => Promise<void>) {
    try {
      await step();
    } catch (e) {
      if (mine === run) dispatch({ type: "error", message: message(e) });
    }
  }

  const flow = (mine: number) =>
    guarded(mine, async () => {
      await listen();
      const inspection = await ports.inspect(target.id, target.version);
      if (mine !== run) return;
      if (ports.install && !installed) {
        if (!(await ports.install((manifest) => consent(mine, inspection, manifest)))) return;
        installed = true;
      } else if (!(await consent(mine, inspection, null))) return;
      if (mine !== run || state.accepted !== inspection.sha256) return;
      if (!inspection.cached) {
        const status = await ports.toolchain();
        if (mine !== run) return;
        dispatch({ type: "toolchain", status });
        if (state.stage !== "verifying") return;
      }
      await build(mine);
    });

  async function build(mine: number) {
    dispatch({ type: "starting" });
    const buffer: BuildEvent[] = [];
    early = buffer;
    let ticket: BuildTicket;
    try {
      ticket = await ports.start(state.inspection!.token);
    } finally {
      if (early === buffer) early = null;
    }
    if (mine !== run) {
      // Cancelled before the build had an id.
      if (!ticket.cached) await ports.cancel(ticket.build_id).catch(() => false);
      return;
    }
    dispatch({ type: "ticket", ticket });
    for (const event of buffer) dispatch({ type: "event", event });
  }

  /** Takes a new toolchain status while the player is at the compiler step, and builds when it is complete. */
  async function useToolchain(mine: number, status: ToolchainStatus) {
    if (mine !== run || (state.stage !== "toolchain-missing" && state.stage !== "provisioning")) return;
    dispatch({ type: "toolchain", status });
    if (toolchainReady(status)) await build(mine);
  }

  return {
    state: () => state,
    subscribe(listener) {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },
    start: () => void flow(run),
    accept() {
      if (state.stage !== "needs-consent") return;
      dispatch({ type: "accept" });
      respond(true);
    },
    refuse() {
      if (state.stage !== "needs-consent") return;
      dispatch({ type: "cancel" });
      respond(false);
    },
    provision() {
      const mine = run;
      const before = state;
      dispatch({ type: "provision" });
      if (state !== before) void guarded(mine, async () => useToolchain(mine, await ports.installToolchain()));
    },
    checkToolchain() {
      const mine = run;
      if (state.stage === "toolchain-missing") void guarded(mine, async () => useToolchain(mine, await ports.toolchain()));
    },
    async cancel() {
      if (state.stage === "needs-consent") return this.refuse();
      if (!cancellable(state)) return;
      const id = state.buildId;
      if (id === null) run++;
      dispatch({ type: "cancel" });
      if (id === null) return;
      const killed = await ports.cancel(id).catch(() => false);
      if (state.buildId === id) dispatch({ type: "cancel-answered", killed });
    },
    retry() {
      const before = state;
      dispatch({ type: "retry" });
      if (state !== before) void flow(++run);
    },
    fullLog: async () => (state.buildId === null ? "" : ports.log(state.buildId)),
    dispose() {
      run++;
      respond(false);
      listeners.clear();
      void listening?.then((offs) => offs.forEach((off) => off()));
    },
  };
}

// --- The store --------------------------------------------------------------------------------------------------

export interface BuildStore {
  /** Shows the build of `target.id`, starting one unless one is under way (or failed and not yet closed). */
  open(target: BuildTargetInfo, ports: BuildPorts): void;
  /** The dialog was closed: running work goes on out of sight, anything waiting or over is dropped. */
  close(): void;
  shown(): BuildSession | null;
  get(id: string): BuildSession | null;
  subscribe(listener: () => void): () => void;
}

export function createBuildStore(): BuildStore {
  const sessions = new Map<string, { session: BuildSession; off: () => void }>();
  const listeners = new Set<() => void>();
  let shown: string | null = null;
  const changed = () => listeners.forEach((l) => l());

  function forget(id: string) {
    const entry = sessions.get(id);
    if (!entry) return;
    sessions.delete(id);
    entry.off();
    entry.session.dispose();
  }

  const get = (id: string) => sessions.get(id)?.session ?? null;

  return {
    open(target, ports) {
      const old = get(target.id)?.state();
      const keep = old && (running(old) || (old.target.version === target.version && (!ended(old) || old.stage === "failed")));
      shown = target.id;
      if (!keep) {
        forget(target.id);
        const session = createBuildSession(target, ports);
        sessions.set(target.id, { session, off: session.subscribe(changed) });
        session.start();
      }
      changed();
    },
    close() {
      const id = shown;
      if (id === null) return;
      shown = null;
      const session = get(id);
      if (session && !running(session.state())) forget(id);
      changed();
    },
    shown: () => (shown === null ? null : get(shown)),
    get,
    subscribe(listener) {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },
  };
}

// --- Which mods are built here ---------------------------------------------------------------------------------

/** The registry serves native mods of the Avenue format as source only, so each one is built on this computer. */
export const builtHere = (m: { kind: string; format?: string }) => m.kind === "native" && m.format !== "classic";

/** `base` with the installs and updates of native mods going to `openNative` instead. */
export function gateInstaller<I extends { request(m: RegistryMod): Promise<void> }>(base: I, openNative: (m: RegistryMod) => void): I {
  return { ...base, request: async (m: RegistryMod) => (builtHere(m) ? openNative(m) : base.request(m)) };
}

/** The build key an installed mod shows. `here`: this window is building it now. */
export function buildAction(m: { buildState?: NativeBuildState; incompatible?: string }, here: boolean): "build" | "rebuild" | "progress" | null {
  // Refused by the profile (WASM-only): never built, so no compiler is asked for.
  if (m.incompatible) return null;
  if (here || m.buildState === "building") return "progress";
  switch (m.buildState) {
    case "needsBuild":
    case "needsToolchain":
    case "failed":
      return "build";
    case "stale":
      return "rebuild";
    default:
      return null;
  }
}
