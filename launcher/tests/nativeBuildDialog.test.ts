// Behaviour: the build dialog of a native mod shows the question about its exact source (commit, SHA-256, what
// runs while it builds, that it runs without the sandbox) and starts nothing before "Build and trust"; Escape at the
// question is a no and never a yes. A missing Rust compiler offers the managed install, a missing system linker
// shows the command that installs it. A running build shows its phase, a progress bar and Cancel, which stops that
// build in the backend. A failed build names its reason and shows the compiler's output and the full log; a cached
// one says nothing was compiled. Discover sends native installs to the dialog, the Mods page offers Build and
// Rebuild, and every text the dialog shows is in the six languages.
// Why: the library runs with the game's own access to the computer, so the player must see what they accept and a
// stray key must not accept it; a build nobody can stop or whose failure says nothing leaves the player stuck.

import "./setup";

import assert from "node:assert/strict";
import { afterEach, test } from "node:test";

import { emit } from "@tauri-apps/api/event";
import { clearMocks } from "@tauri-apps/api/mocks";
import { h } from "preact";
import { render } from "preact-render-to-string";

import { NativeBuildHost, NativeBuildPanel, apiPorts, escapeAction, runAction, useNativeInstall, type DialogAction } from "../src/components/NativeBuildDialog";
import { de } from "../src/i18n/de";
import { en } from "../src/i18n/en";
import { es } from "../src/i18n/es";
import { ptBR } from "../src/i18n/pt-BR";
import { ru } from "../src/i18n/ru";
import { zhCN } from "../src/i18n/zh-CN";
import { createNativeMock, type NativeScenario } from "../src/mock";
import { createBuildSession, createBuildStore, initialState, type BuildSession, type BuildState, type Stage } from "../src/nativeBuild";
import { PermissionDialog } from "../src/components/Permissions";
import type { RegistryInstaller } from "../src/registryInstall";
import { LauncherCtx, type Launcher } from "../src/state";
import type { ModInfo, ModList, PackageManifest, RegistryMod, ToolchainStatus } from "../src/types";
import { ModsView } from "../src/views/ModsView";
import { recordIpc, type Call } from "./ipc";
import { launcherFile } from "./source";

afterEach(() => clearMocks());

const settled = () => new Promise<void>((r) => setImmediate(r));

const TARGET = { id: "hello_native", version: "0.1.0", name: "Hello Native", publisher: "Mira K." };
const SHA = "ab".repeat(32);
const COMMIT = "0123456789abcdef0123456789abcdef01234567";

const INSPECTION = {
  token: "tok-1",
  sha256: SHA,
  trust: "reviewed" as const,
  commit: COMMIT,
  repo_url: "https://github.com/mira/hello-native",
  dependencies: 12,
  build_scripts: 1,
  proc_macros: 2,
  size: 48_000,
  cached: false,
};

const READY: ToolchainStatus = { source: "rustup", release: "1.99.1", host: "aarch64-apple-darwin", linker: { status: "ready" }, pinned: "1.99.1", min: "1.85.0" };

const state = (over: Partial<BuildState>): BuildState => ({ ...initialState(TARGET), inspection: INSPECTION, ...over });

const panel = (s: BuildState, fullLog: string | null = null) => render(h(NativeBuildPanel, { state: s, fullLog, onAction: () => {} }));

/** The `data-action` keys a rendered dialog shows, in order. */
const keys = (html: string) => [...html.matchAll(/data-action="([a-z-]+)"/g)].map((m) => m[1]);

// --- The preview backend, paused between each thing a build reports -------------------------------------------

/** The commands of the preview's native backend; each build step waits for `advance`. */
function backend(scenario: NativeScenario) {
  const waiting: (() => void)[] = [];
  const handlers = createNativeMock({ emit: (event, payload) => void emit(event, payload), scenario: () => scenario, step: () => new Promise<void>((r) => waiting.push(r)) });
  const seen = recordIpc(handlers);
  /** Lets the backend report `n` more things. */
  const advance = async (n = 1) => {
    for (let i = 0; i < n; i++) {
      for (let j = 0; j < 50 && waiting.length === 0; j++) await settled();
      waiting.shift()?.();
      await settled();
      await settled();
    }
  };
  return { seen, advance };
}

async function reach(s: BuildSession, stage: Stage): Promise<BuildState> {
  for (let i = 0; i < 100; i++) {
    if (s.state().stage === stage) return s.state();
    await settled();
  }
  return assert.fail(`stayed in ${s.state().stage}/${s.state().step}, never reached ${stage}`);
}

const commands = (seen: Call[]) => seen.map((c) => c.cmd);

// --- The question ---------------------------------------------------------------------------------------------

test("the question shows the exact source and that it runs outside the sandbox, with Cancel focused", () => {
  const html = panel(state({ stage: "needs-consent" }));
  assert.match(html, /role="alertdialog" aria-modal="true" aria-labelledby="native-build-title"/);
  assert.match(html, /id="native-build-title"[^>]*>Build Hello Native</);
  assert.match(html, /Hello Native is native code\. Avenue builds it on this computer from the source published at commit 0123456789ab,/);
  assert.match(html, /data-unsandboxed[^>]*>.*Native code runs outside the sandbox/s);
  assert.ok(html.includes(SHA), "the SHA-256 the yes is about");
  assert.ok(html.includes(COMMIT));
  assert.ok(html.includes("https://github.com/mira/hello-native"));
  assert.match(html, /12 dependencies are downloaded and built with it\./);
  assert.match(html, /1 build script runs on this computer while it builds\./);
  assert.match(html, /2 procedural macros run on this computer while it builds\./);
  assert.match(html, /data-trust="reviewed"[^>]*>Source reviewed and signed by the Avenue registry/);
  assert.deepEqual(keys(html), ["refuse", "accept"]);
  assert.match(html, /data-autofocus(?:="")? data-action="refuse"/, "Enter on the open dialog is not a yes");
  assert.doesNotMatch(html, /data-unverified/, "only signed source is built: it is not shown as unverified code");
  assert.match(html, />Build and trust</);
});

test("Escape and the backdrop never accept: at the question they refuse, while work runs they only hide", () => {
  assert.equal(escapeAction(state({ stage: "needs-consent" })), "refuse");
  assert.equal(escapeAction(state({ stage: "building", step: "compiling", buildId: 3 })), "hide");
  assert.equal(escapeAction(state({ stage: "provisioning" })), "hide");
  assert.equal(escapeAction(state({ stage: "failed", failure: { reason: "compile", detail: "" } })), "close");
  for (const stage of ["verifying", "needs-consent", "toolchain-missing", "provisioning", "building", "cached", "ready", "failed", "cancelled"] as Stage[]) {
    const a = escapeAction(state({ stage }));
    assert.ok(!["accept", "cancel", "install-rust", "retry"].includes(a), `${stage}: Escape does ${a}`);
  }
});

test("nothing is built before the yes, a no builds nothing and closes, and the yes builds that source", async () => {
  const { seen, advance } = backend("build");
  const s = createBuildSession(TARGET, apiPorts());
  s.start();
  await reach(s, "needs-consent");
  assert.ok(!commands(seen).includes("start_native_build"));
  assert.ok(!commands(seen).includes("native_toolchain_status"), "not even the compiler is looked for");

  let closed = 0;
  await runAction(s, escapeAction(s.state()), () => closed++);
  assert.equal(s.state().stage, "cancelled");
  assert.equal(closed, 1);
  await settled();
  assert.ok(!commands(seen).includes("start_native_build"), "a no starts no build");

  const yes = createBuildSession(TARGET, apiPorts());
  yes.start();
  const asked = await reach(yes, "needs-consent");
  await runAction(yes, "accept", () => assert.fail("a yes does not close the dialog"));
  for (let i = 0; i < 20 && yes.state().buildId === null; i++) await settled();
  const start = seen.find((c) => c.cmd === "start_native_build");
  assert.deepEqual(start?.args, { token: asked.inspection!.token }, "the build is of the inspected source");
  await advance();
  s.dispose();
  yes.dispose();
});

// --- The compiler -----------------------------------------------------------------------------------------------

test("without Rust the dialog offers the managed install of the pinned version, and checking again", () => {
  const html = panel(state({ stage: "toolchain-missing", toolchain: { ...READY, source: null, release: null } }));
  assert.match(html, /data-toolchain="rust"/);
  assert.match(html, /Building native mods needs Rust 1\.85\.0 or newer/);
  assert.deepEqual(keys(html), ["close", "check-toolchain", "install-rust"]);
  assert.match(html, /data-action="install-rust"[^>]*>(?:<span[^>]*>)?Install Rust 1\.99\.1 for Avenue \(about 300 MB\)</);
});

test("a missing system linker is explained with the command that installs it; Avenue does not install it", () => {
  const mac = panel(state({ stage: "toolchain-missing", toolchain: { ...READY, linker: { status: "missing_xcode_clt" } } }));
  assert.match(mac, /data-toolchain="missing_xcode_clt"/);
  assert.match(mac, /Xcode Command Line Tools/);
  assert.match(mac, /data-linker-fix(?:="true")?>xcode-select --install</);
  assert.deepEqual(keys(mac), ["close", "check-toolchain"], "no install key for the linker");

  const win = panel(state({ stage: "toolchain-missing", toolchain: { ...READY, host: "x86_64-pc-windows-msvc", linker: { status: "missing_msvc", vswhere: true } } }));
  assert.match(win, /Microsoft C\+\+ Build Tools/);
  assert.match(win, /data-linker-fix(?:="true")?>winget install Microsoft\.VisualStudio\.2022\.BuildTools/);

  const linux = panel(state({ stage: "toolchain-missing", toolchain: { ...READY, host: "x86_64-unknown-linux-gnu", linker: { status: "missing_cc" } } }));
  assert.match(linux, /needs a C linker \(cc\)/);
  assert.doesNotMatch(linux, /data-linker-fix/);
});

test("the install key installs Rust with its progress lines, then the build runs", async () => {
  const { seen, advance } = backend("toolchain-missing");
  const s = createBuildSession(TARGET, apiPorts());
  s.start();
  await reach(s, "needs-consent");
  s.accept();
  await reach(s, "toolchain-missing");
  await runAction(s, "install-rust", () => assert.fail("the install does not close the dialog"));
  assert.equal(s.state().stage, "provisioning");
  await advance(2);
  const html = panel(s.state());
  assert.match(html, /data-provisioning/);
  assert.match(html, /Installing Rust for Avenue/);
  assert.match(html, /info: installing rustc 1\.99\.1/);
  assert.deepEqual(keys(html), ["hide"], "the install cannot be stopped, so there is no Cancel");
  await advance(3);
  for (let i = 0; i < 20 && !commands(seen).includes("start_native_build"); i++) await settled();
  assert.ok(commands(seen).includes("start_native_build"));
  s.dispose();
});

// --- The build ----------------------------------------------------------------------------------------------------

test("a running build shows its phase, a progress bar and Cancel, which stops that build", async () => {
  const { seen, advance } = backend("build");
  const s = createBuildSession(TARGET, apiPorts());
  s.start();
  await reach(s, "needs-consent");
  s.accept();
  await advance(4); // verifying, extracting, resolving, the first crate
  const at = await reach(s, "building");
  const html = panel(at);
  assert.match(html, /data-stage="building"/);
  assert.match(html, /Compiling 1 of 4: mod-api v0\.2\.0/);
  assert.match(html, /role="progressbar" aria-label="Build progress" aria-valuemin="0" aria-valuemax="100" aria-valuenow="25"/);
  assert.match(html, /width:\s*25%/);
  assert.match(html, /Rust 1\.99\.1 ready/);
  assert.deepEqual(keys(html), ["cancel", "hide"]);

  await runAction(s, "cancel", () => assert.fail("Cancel does not close the dialog"));
  const cancel = seen.find((c) => c.cmd === "cancel_native_build");
  assert.deepEqual(cancel?.args, { buildId: at.buildId }, "the backend is told to stop this build");
  assert.equal((await reach(s, "cancelled")).stage, "cancelled");
  const after = panel(s.state());
  assert.match(after, /The build was cancelled/);
  assert.deepEqual(keys(after), ["close", "retry"]);
  s.dispose();
});

test("while a cancel is under way the dialog says so and offers no second Cancel", () => {
  const html = panel(state({ stage: "building", step: "compiling", buildId: 4, done: 2, total: 4, unit: "serde", cancelling: true }));
  assert.match(html, /Cancelling…/);
  assert.deepEqual(keys(html), ["hide"]);
});

test("a compile failure names its reason, shows the compiler's output, and the full log on request", async () => {
  const { advance } = backend("error");
  const s = createBuildSession(TARGET, apiPorts());
  s.start();
  await reach(s, "needs-consent");
  s.accept();
  await advance(7);
  const failed = await reach(s, "failed");
  assert.equal(failed.failure?.reason, "compile");
  const html = panel(failed);
  assert.match(html, /data-failure="compile"/);
  assert.match(html, /role="alert">The source did not compile\.</);
  assert.match(html, /data-log-tail(?:="true")?>error\[E0308\]: mismatched types/);
  assert.deepEqual(keys(html), ["show-log", "close", "retry"]);

  const log = await runAction(s, "show-log", () => assert.fail("showing the log does not close the dialog"));
  assert.match(log ?? "", /Compiling serde v1\.0\.228/);
  assert.match(log ?? "", /expected `u32`, found `&str`/);
  const shown = panel(failed, log);
  assert.match(shown, /data-full-log(?:="true")?>[^<]*Compiling mod-api v0\.2\.0/);
  assert.match(shown, /disabled[^>]*data-action="show-log"|data-action="show-log"[^>]*disabled/, "the log is shown once");
  s.dispose();
});

test("every failure reason has its own sentence", () => {
  const seen = new Set<string>();
  for (const reason of ["signature", "policy", "toolchain", "compile", "timeout", "disk", "io", "command"] as const) {
    const html = panel(state({ stage: "failed", failure: { reason, detail: "" } }));
    const text = /role="alert">([^<]+)</.exec(html)?.[1];
    assert.ok(text, `${reason} has a sentence`);
    seen.add(text);
  }
  assert.equal(seen.size, 8);
});

test("a cached build says nothing was compiled and offers only Close", async () => {
  const { seen } = backend("cache-hit");
  const s = createBuildSession(TARGET, apiPorts());
  s.start();
  await reach(s, "needs-consent");
  s.accept();
  const cached = await reach(s, "cached");
  const html = panel(cached);
  assert.match(html, /already built for this game on this computer\. Nothing to compile\./);
  assert.deepEqual(keys(html), ["close"]);
  assert.ok(!commands(seen).includes("native_toolchain_status"), "a cache hit needs no compiler");
  s.dispose();
});

test("a finished build says the game loads it next time", () => {
  const html = panel(state({ stage: "ready", buildId: 2 }));
  assert.match(html, /Hello Native is built\. The game loads it the next time you play\./);
  assert.deepEqual(keys(html), ["show-log", "close"]);
});

test("the keys of each stage run the session method they are named for", async () => {
  const calls: string[] = [];
  const session = {
    accept: () => calls.push("accept"),
    refuse: () => calls.push("refuse"),
    provision: () => calls.push("provision"),
    checkToolchain: () => calls.push("checkToolchain"),
    cancel: async () => void calls.push("cancel"),
    retry: () => calls.push("retry"),
    fullLog: async () => (calls.push("fullLog"), "log"),
  } as unknown as BuildSession;
  const want: Record<DialogAction, string[]> = {
    accept: ["accept"],
    refuse: ["refuse", "close"],
    "install-rust": ["provision"],
    "check-toolchain": ["checkToolchain"],
    cancel: ["cancel"],
    hide: ["close"],
    close: ["close"],
    retry: ["retry"],
    "show-log": ["fullLog"],
  };
  for (const [a, expected] of Object.entries(want)) {
    calls.length = 0;
    await runAction(session, a as DialogAction, () => calls.push("close"));
    assert.deepEqual(calls, expected, a);
  }
});

// --- The pages ----------------------------------------------------------------------------------------------------

const MOD = (over: Partial<ModInfo>) =>
  ({
    id: "hello_native",
    name: "Hello Native",
    version: "0.1.0",
    authors: ["Mira K."],
    kind: "native",
    accessKind: "native",
    nativeBuild: "source",
    capabilities: [],
    origin: "verified",
    curated: true,
    enabled: true,
    consented: true,
    consentMissing: false,
    trusted: true,
    needsConfirmation: false,
    dependencies: {},
    conflicts: [],
    missingDependencies: [],
    buildOk: null,
    notBuilt: true,
    settingsIssues: [],
    schema: [],
    values: {},
    description: "",
    source: { type: "archive", path: "/mods/hello_native.citymod" },
    ...over,
  }) as unknown as ModInfo;

const launcher = (mods: ModInfo[], over: Partial<Launcher> = {}) =>
  ({
    mods: { mods, problems: [], legacyPlugins: [], profileModsEnabled: true, modsDir: "/mods", settingsDir: "/settings" } as unknown as ModList,
    config: { profiles: [{ id: "default", name: "Default" }], updates: { pinnedMods: [] } },
    game: { running: false },
    modsProfile: "default",
    updates: null,
    setMods: () => {},
    refreshMods: async () => {},
    ...over,
  }) as unknown as Launcher;

test("the Mods page offers Build, Rebuild or the running build by the mod's build state", () => {
  const html = render(
    h(
      LauncherCtx.Provider,
      { value: launcher([MOD({ id: "a", buildState: "needsBuild" }), MOD({ id: "b", buildState: "stale" }), MOD({ id: "c", buildState: "ready", notBuilt: false }), MOD({ id: "d", buildState: "building" })]) },
      h(ModsView, {}),
    ),
  );
  const keyOf = (id: string) => new RegExp(`data-mod-row="${id}"`).test(html) && /data-build-key="([a-z]+)"/.exec(html.split(`data-mod-row="${id}"`)[1].split("data-mod-row=")[0])?.[1];
  assert.equal(keyOf("a"), "build");
  assert.equal(keyOf("b"), "rebuild");
  assert.equal(keyOf("c"), undefined, "a ready build has no key");
  assert.equal(keyOf("d"), "progress");
  assert.match(html, /Native code that is not built yet: build it to play with it/);
  assert.match(html, /Built for another game version: rebuild it/);
});

test("Discover sends a native mod to the build dialog, with its package installed by the same question", async () => {
  const store = createBuildStore();
  const plain: string[] = [];
  const base = { phase: () => undefined, failed: () => undefined, request: async (m: RegistryMod) => void plain.push(m.id), dialog: null } as RegistryInstaller;
  let installer: RegistryInstaller | null = null;
  let build: ((m: ModInfo) => void) | null = null;
  function Probe() {
    ({ installer, build } = useNativeInstall(base, store));
    return null;
  }
  const seen = recordIpc({ ...createNativeMock({ emit: () => {}, scenario: () => "build", step: async () => {} }), inspect_registry_mod: { id: "hello_native", accessKind: "native", capabilities: [], inspectToken: "pkg-1" } });
  render(h(LauncherCtx.Provider, { value: launcher([]) }, h(Probe, {})));

  await installer!.request({ id: "lens", kind: "wasm", format: "avenue" } as RegistryMod);
  assert.deepEqual(plain, ["lens"], "a sandboxed mod installs as before");

  await installer!.request({ id: "hello_native", slug: "hello-native", version: "0.1.0", name: "Hello Native", kind: "native", format: "avenue", creatorDisplayName: "Mira K." } as RegistryMod);
  assert.deepEqual(plain, ["lens"], "a native mod does not take the plain install");
  const session = store.shown();
  assert.ok(session);
  assert.deepEqual(session.state().target, TARGET);
  const asked = await reach(session, "needs-consent");
  assert.equal(asked.manifest?.inspectToken, "pkg-1", "the question carries the package's permissions too");
  assert.ok(!commands(seen).includes("download_registry_mod"), "nothing is installed before the yes");

  const host = render(h(NativeBuildHost, { store }));
  assert.match(host, /data-native-build="hello_native" data-stage="needs-consent"/);
  store.close();
  assert.equal(store.shown(), null);
  assert.equal(render(h(NativeBuildHost, { store })), "");

  build!(MOD({ buildState: "stale" }));
  assert.deepEqual(store.shown()?.state().target, TARGET, "Rebuild on the Mods page opens the same dialog");
  store.close();
});

test("the views render the build dialog and send native installs through it", () => {
  for (const view of ["src/views/DiscoverView.tsx", "src/views/ModsView.tsx"]) {
    const src = launcherFile(view);
    assert.match(src, /useNativeInstall\(/, `${view} gates its installer`);
    assert.match(src, /<NativeBuildHost \/>/, `${view} renders the dialog`);
  }
});

test("the permission question of a native mod built from source says it is compiled here from signed source", () => {
  const ask = (nativeBuild: string | null) =>
    render(
      h(PermissionDialog, {
        manifest: { id: "hello_native", name: "Hello Native", version: "0.1.0", authors: [], accessKind: "native", kind: "native", capabilities: [], nativeBuild } as unknown as PackageManifest,
        author: "Mira K.",
        curated: true,
        action: "install",
        onClose: () => {},
        onAllow: () => {},
      }),
    );
  assert.match(ask("source"), /data-native-source[^>]*>Native code built on this computer from its signed source</);
  assert.doesNotMatch(ask(null), /data-native-source/, "a prebuilt library says nothing about a build");
});

// --- The six languages ------------------------------------------------------------------------------------------

test("every text of the build dialog is in the six languages, translated", () => {
  const used = new Set<string>();
  for (const file of ["src/components/NativeBuildDialog.tsx", "src/views/ModsView.tsx", "src/components/Permissions.tsx"]) {
    for (const m of launcherFile(file).matchAll(/"((?:native\.(?:build|toolchain)|perm\.native_source)[a-z_.]*)"/g)) used.add(m[1]);
  }
  assert.ok(used.size >= 40, `the dialog's keys are found (${used.size})`);
  const catalogs: Record<string, Record<string, unknown>> = { "pt-BR": ptBR, es, de, ru, "zh-CN": zhCN };
  for (const key of used) assert.ok(key in en, `en has ${key}`);
  for (const [lang, catalog] of Object.entries(catalogs)) {
    const same = [...used].filter((k) => JSON.stringify(catalog[k]) === JSON.stringify((en as Record<string, unknown>)[k]));
    for (const key of used) assert.ok(key in catalog, `${lang} has ${key}`);
    assert.ok(same.every((k) => k === "native.build.commit"), `${lang} leaves ${same.join(", ")} in English`);
  }
});
