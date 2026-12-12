// Behaviour: native mods are published as source and built on the player's computer. The window talks to the build
// backend only through the commands and events of the frozen contract; nothing is installed, built or provisioned
// before the player's explicit yes to native code; a cached build skips compiling; a build can be cancelled and a
// failed one retried; progress never goes backwards and events of other builds change nothing.
// Why: the library runs unsandboxed in the game, so the consent has to be about the exact source that is built, and
// a window that mixes up events would report another mod's build as this one's.

import "./setup";

import assert from "node:assert/strict";
import { afterEach, test } from "node:test";

import { emit } from "@tauri-apps/api/event";
import { clearMocks } from "@tauri-apps/api/mocks";

import { api } from "../src/api";
import { apiPorts } from "../src/components/NativeBuildDialog";
import { installWithConsent } from "../src/installFlow";
import { createNativeMock, type NativeScenario } from "../src/mock";
import { buildAction, builtHere, canStart, createBuildSession, createBuildStore, gateInstaller, progressOf, toolchainReady, type BuildPorts, type BuildSession, type BuildState, type Stage } from "../src/nativeBuild";
import type { BuildEvent, NativeBuildProgress, NativeSourceInspection, PackageManifest, RegistryMod, ToolchainProgress, ToolchainStatus } from "../src/types";
import { recordIpc } from "./ipc";
import { launcherFile, registeredCommands } from "./source";

afterEach(() => clearMocks());

/** Runs everything already queued (promise chains included), without waiting for time to pass. */
const settled = () => new Promise<void>((r) => setImmediate(r));

// --- The commands and events ----------------------------------------------------------------------------------

test("each native build command is invoked by its contract name with its contract arguments", async () => {
  const seen = recordIpc();
  await api.nativeToolchainStatus();
  await api.installManagedToolchain();
  await api.inspectNativeSource("hello_native", "0.1.0");
  await api.startNativeBuild("tok-1");
  await api.cancelNativeBuild(7);
  await api.nativeBuildLog({ buildId: 7 });
  await api.nativeBuildLog({ digest: "ab12" });
  await api.listNativeBuilds();
  await api.removeNativeBuild("ab12");
  assert.deepEqual(seen, [
    { cmd: "native_toolchain_status", args: {} },
    { cmd: "install_managed_toolchain", args: {} },
    { cmd: "inspect_native_source", args: { id: "hello_native", version: "0.1.0" } },
    { cmd: "start_native_build", args: { token: "tok-1" } },
    { cmd: "cancel_native_build", args: { buildId: 7 } },
    { cmd: "native_build_log", args: { buildId: 7, digest: null } },
    { cmd: "native_build_log", args: { buildId: null, digest: "ab12" } },
    { cmd: "list_native_builds", args: {} },
    { cmd: "remove_native_build", args: { digest: "ab12" } },
  ]);
});

test("the build and toolchain events reach their listeners until they stop listening", async () => {
  recordIpc();
  const builds: unknown[] = [];
  const lines: unknown[] = [];
  const offBuild = await api.onNativeBuild((e) => builds.push(e));
  const offTool = await api.onToolchain((p) => lines.push(p));
  const event = { build_id: 1, mod_id: "m", version: "1.0.0", progress: { phase: "linking" } };
  await emit("avenue://native-build", event);
  await emit("avenue://toolchain", { line: "info: downloading", done: false });
  assert.deepEqual(builds, [event]);
  assert.deepEqual(lines, [{ line: "info: downloading", done: false }]);
  offBuild();
  offTool();
});

test("a command goes around the registry check of invoke.test.ts only while lib.rs does not have it", () => {
  const registered = registeredCommands(launcherFile("src-tauri/src/lib.rs"));
  const unwired = [...launcherFile("src/api.ts").matchAll(/\binvokeUnwired(?:<[^(]*?>)?\(\s*"([a-z_]+)"/g)].map((m) => m[1]);
  assert.deepEqual(
    unwired.filter((c) => registered.includes(c)),
    [],
    "lib.rs registers these: call them with invoke() in api.ts, so invoke.test.ts checks their arguments",
  );
});

// --- The state machine ----------------------------------------------------------------------------------------

const TARGET = { id: "hello_native", version: "0.1.0", name: "Hello Native", publisher: "Mira K." };
const SHA = "ab".repeat(32);

const inspection = (over: Partial<NativeSourceInspection> = {}): NativeSourceInspection => ({
  token: "tok-1",
  sha256: SHA,
  trust: "reviewed",
  commit: "0123456789abcdef0123456789abcdef01234567",
  repo_url: "https://github.com/mira/hello-native",
  dependencies: 12,
  build_scripts: 1,
  proc_macros: 2,
  size: 48_000,
  cached: false,
  ...over,
});

const READY: ToolchainStatus = { source: "rustup", release: "1.99.1", host: "aarch64-apple-darwin", linker: { status: "ready" }, pinned: "1.99.1", min: "1.85.0" };
const NO_RUST: ToolchainStatus = { ...READY, source: null, release: null };
const NO_LINKER: ToolchainStatus = { ...READY, linker: { status: "missing_xcode_clt" } };

/** The backend as the session sees it: each call is recorded, each answer can be replaced, events are sent by hand. */
function backend(over: Partial<BuildPorts> = {}) {
  const calls: string[] = [];
  let build: (e: BuildEvent) => void = () => {};
  let tool: (p: ToolchainProgress) => void = () => {};
  let listening = 0;
  let nextBuild = 1;
  const ports: BuildPorts = {
    inspect: async (id, version) => (calls.push(`inspect ${id}@${version}`), inspection()),
    toolchain: async () => (calls.push("toolchain"), READY),
    installToolchain: async () => (calls.push("installToolchain"), READY),
    start: async (token) => (calls.push(`start ${token}`), { build_id: nextBuild++, cached: false }),
    cancel: async (id) => (calls.push(`cancel ${id}`), true),
    log: async (id) => (calls.push(`log ${id}`), "the whole log"),
    onBuild: async (cb) => ((build = cb), listening++, () => void listening--),
    onToolchain: async (cb) => ((tool = cb), listening++, () => void listening--),
    finished: () => void calls.push("finished"),
    ...over,
  };
  const send = (progress: NativeBuildProgress, over: Partial<BuildEvent> = {}) =>
    build({ build_id: 1, mod_id: TARGET.id, version: TARGET.version, progress, ...over });
  return { ports, calls, send, line: (line: string) => tool({ line, done: false }), listeners: () => listening };
}

/** The state once it reaches `stage`; fails (instead of hanging) when nothing queued gets it there. */
async function reach(s: BuildSession, stage: Stage): Promise<BuildState> {
  for (let i = 0; i < 100; i++) {
    if (s.state().stage === stage) return s.state();
    await settled();
  }
  return assert.fail(`stayed in ${s.state().stage}/${s.state().step}, never reached ${stage}`);
}

function open(b = backend()) {
  const s = createBuildSession(TARGET, b.ports);
  s.start();
  return { s, ...b };
}

/** A session accepted and with its build ticket (build 1). */
async function building(b = backend()) {
  const o = open(b);
  await reach(o.s, "needs-consent");
  o.s.accept();
  for (let i = 0; i < 25 && o.s.state().buildId === null; i++) await settled();
  assert.equal(o.s.state().buildId, 1);
  return o;
}

const compiling = (done: number, unit = `crate-${done}`, total = 10): NativeBuildProgress => ({ phase: "compiling", done, total, unit });

/** The package steps of a registry install, through the same `installWithConsent` the window uses. */
function registryPackage(calls: string[]): NonNullable<BuildPorts["install"]> {
  const manifest = { id: TARGET.id, inspectToken: "pkg-7" } as PackageManifest;
  return (ask) =>
    installWithConsent({ id: TARGET.id } as RegistryMod, {
      inspect: async () => (calls.push("inspect package"), manifest),
      ask: (_m, shown) => ask(shown),
      install: async (_m, token) => void calls.push(`install package ${token}`),
    });
}

test("opening checks the source and asks; nothing is installed, built or provisioned before the answer", async () => {
  const calls: string[] = [];
  const b = backend({ install: registryPackage(calls) });
  const { s } = open(b);
  const st = await reach(s, "needs-consent");
  assert.equal(st.inspection?.sha256, SHA);
  assert.equal(st.manifest?.id, TARGET.id, "the question shows the package's own manifest too");
  await settled();
  assert.deepEqual(b.calls, [`inspect ${TARGET.id}@${TARGET.version}`]);
  assert.deepEqual(calls, ["inspect package"]);
});

test("consent refused installs nothing", async () => {
  const calls: string[] = [];
  const b = backend({ install: registryPackage(calls) });
  const { s } = open(b);
  await reach(s, "needs-consent");
  s.refuse();
  await reach(s, "cancelled");
  await settled();
  s.accept(); // a late press changes nothing
  await settled();
  assert.deepEqual(calls, ["inspect package"], "the package is never installed");
  assert.deepEqual(b.calls, [`inspect ${TARGET.id}@${TARGET.version}`], "no toolchain, no build");
  assert.equal(s.state().stage, "cancelled");
});

test("a yes installs the package, then builds through to ready", async () => {
  const calls: string[] = [];
  const { s, send, calls: seen } = await building(backend({ install: registryPackage(calls) }));
  assert.deepEqual(calls, ["inspect package", "install package pkg-7"]);
  assert.deepEqual(seen, [`inspect ${TARGET.id}@${TARGET.version}`, "toolchain", "start tok-1"]);
  send({ phase: "verifying" });
  assert.deepEqual([s.state().stage, s.state().step], ["verifying", "signature"]);
  send({ phase: "extracting" });
  assert.equal(s.state().step, "extracting");
  send({ phase: "resolving" });
  assert.equal(s.state().step, "resolving");
  send(compiling(3, "serde"));
  assert.deepEqual([s.state().stage, s.state().done, s.state().total, s.state().unit], ["building", 3, 10, "serde"]);
  assert.equal(progressOf(s.state()), 0.3);
  send({ phase: "linking" });
  assert.deepEqual([s.state().step, progressOf(s.state())], ["linking", 1]);
  send({ phase: "promoting" });
  assert.equal(s.state().step, "saving");
  send({ phase: "done", library: "/cache/libhello.dylib", cached: false });
  assert.equal(s.state().stage, "ready");
  assert.equal(seen.at(-1), "finished");
});

test("a cache hit skips the build and needs no compiler", async () => {
  const b = backend({
    inspect: async () => inspection({ cached: true }),
    start: async () => ({ build_id: 1, cached: true }),
    toolchain: async () => assert.fail("a cached build needs no toolchain"),
  });
  const { s } = open(b);
  const stages: Stage[] = [];
  s.subscribe(() => stages.push(s.state().stage));
  await reach(s, "needs-consent");
  s.accept();
  await reach(s, "cached");
  assert.ok(!stages.includes("building"), `compiled anyway: ${stages}`);
  assert.deepEqual(b.calls, ["finished"]);
});

test("a build the backend finds cached ends as cached, not as a fresh build", async () => {
  const { s, send } = await building();
  send({ phase: "done", library: "/cache/lib", cached: true });
  assert.equal(s.state().stage, "cached");
});

test("without Rust the player is asked before the managed install, which then builds", async () => {
  let finish!: (s: ToolchainStatus) => void;
  const b = backend({ toolchain: async () => NO_RUST, installToolchain: () => new Promise((r) => (finish = r)) });
  const { s } = open(b);
  await reach(s, "needs-consent");
  s.accept();
  await reach(s, "toolchain-missing");
  await settled();
  assert.ok(!b.calls.includes("start tok-1"), "nothing builds without a compiler");
  b.line("ignored: not provisioning yet");
  s.provision();
  await reach(s, "provisioning");
  b.line("info: downloading rustc");
  b.line("info: installing cargo");
  assert.deepEqual(s.state().log, ["info: downloading rustc", "info: installing cargo"]);
  await s.cancel();
  assert.equal(s.state().stage, "provisioning", "the contract has no way to stop the install, so cancel does not claim to");
  finish(READY);
  for (let i = 0; i < 25 && s.state().buildId === null; i++) await settled();
  assert.deepEqual(b.calls.filter((c) => c.startsWith("start")), ["start tok-1"]);
  assert.deepEqual(s.state().log, [], "the build's log starts empty");
});

test("a missing system linker cannot be installed by the launcher: check again after installing it", async () => {
  const statuses = [NO_LINKER, NO_LINKER, READY];
  const b = backend({ toolchain: async () => statuses.shift()! });
  const { s } = open(b);
  await reach(s, "needs-consent");
  s.accept();
  await reach(s, "toolchain-missing");
  s.provision();
  await settled();
  assert.equal(s.state().stage, "toolchain-missing");
  assert.ok(!b.calls.includes("installToolchain"), "rustup cannot supply a linker");
  s.checkToolchain();
  await settled();
  assert.equal(s.state().stage, "toolchain-missing", "still missing");
  s.checkToolchain();
  for (let i = 0; i < 25 && s.state().buildId === null; i++) await settled();
  assert.equal(s.state().buildId, 1);
});

test("a failed managed install is a failure the player can retry", async () => {
  const b = backend({ toolchain: async () => NO_RUST, installToolchain: async () => Promise.reject("the download of rustup-init failed") });
  const { s } = open(b);
  await reach(s, "needs-consent");
  s.accept();
  await reach(s, "toolchain-missing");
  s.provision();
  const st = await reach(s, "failed");
  assert.deepEqual(st.failure, { reason: "command", detail: "the download of rustup-init failed" });
  s.retry();
  await reach(s, "toolchain-missing");
});

test("a failed build keeps its reason and log; retry takes a fresh token and does not ask twice", async () => {
  let n = 0;
  const b = backend({ inspect: async () => inspection({ token: `tok-${++n}` }) });
  const { s, send } = await building(b);
  send(compiling(2));
  send({ phase: "failed", reason: "compile", log_tail: "error[E0308]: mismatched types\n --> src/lib.rs:3\n" });
  const st = s.state();
  assert.equal(st.stage, "failed");
  assert.deepEqual(st.failure, { reason: "compile", detail: "error[E0308]: mismatched types\n --> src/lib.rs:3" });
  send(compiling(9)); // late: the build is over
  assert.equal(s.state(), st);
  s.retry();
  const asked: Stage[] = [];
  s.subscribe(() => asked.push(s.state().stage));
  for (let i = 0; i < 25 && s.state().buildId !== 2; i++) await settled();
  assert.deepEqual(b.calls.filter((c) => c.startsWith("start")), ["start tok-1", "start tok-2"]);
  assert.ok(!asked.includes("needs-consent"), "the same source was already accepted");
  assert.deepEqual([s.state().failure, s.state().done, s.state().total], [null, 0, 0], "the old build's trace is gone");
  send({ phase: "done", library: "/l", cached: false }, { build_id: 1 });
  assert.notEqual(s.state().stage, "ready", "the old build's events no longer count");
});

test("retry asks again when the source is not the one that was accepted", async () => {
  let sha = SHA;
  const b = backend({ inspect: async () => inspection({ sha256: sha }) });
  const { s, send } = await building(b);
  send({ phase: "failed", reason: "io", log_tail: "" });
  sha = "cd".repeat(32);
  s.retry();
  const st = await reach(s, "needs-consent");
  assert.equal(st.inspection?.sha256, sha);
  assert.equal(b.calls.filter((c) => c.startsWith("start")).length, 1);
});

test("a retry after the package is installed does not install it again", async () => {
  const calls: string[] = [];
  const { s, send } = await building(backend({ install: registryPackage(calls) }));
  send({ phase: "failed", reason: "compile", log_tail: "x" });
  s.retry();
  for (let i = 0; i < 25 && s.state().buildId !== 2; i++) await settled();
  assert.equal(s.state().buildId, 2);
  assert.deepEqual(calls, ["inspect package", "install package pkg-7"]);
});

test("a package that does not install is a failure and nothing is built", async () => {
  const b = backend({
    install: async (ask) => {
      await ask({} as PackageManifest);
      throw "SHA-256 mismatch: nothing was installed";
    },
  });
  const { s } = open(b);
  await reach(s, "needs-consent");
  s.accept();
  const st = await reach(s, "failed");
  assert.equal(st.failure?.detail, "SHA-256 mismatch: nothing was installed");
  assert.ok(!b.calls.some((c) => c.startsWith("start")));
});

test("a command that fails shows its message as a clean failure", async () => {
  const { s } = open(backend({ inspect: async () => Promise.reject(new Error("the signature does not match")) }));
  const st = await reach(s, "failed");
  assert.deepEqual(st.failure, { reason: "command", detail: "the signature does not match" });
});

test("a source without a SHA-256 to consent to is refused", async () => {
  for (const sha256 of ["", "abc", undefined as unknown as string]) {
    const b = backend({ inspect: async () => inspection({ sha256 }) });
    const { s } = open(b);
    const st = await reach(s, "failed");
    assert.equal(st.failure?.reason, "signature", String(sha256));
    s.accept();
    await settled();
    assert.ok(!b.calls.some((c) => c.startsWith("start")));
  }
});

test("cancel mid-build stops that build and ignores what it still sends", async () => {
  const { s, send, calls } = await building();
  send(compiling(4));
  await s.cancel();
  assert.deepEqual(calls.filter((c) => c.startsWith("cancel")), ["cancel 1"]);
  assert.equal(s.state().stage, "cancelled");
  send({ phase: "done", library: "/l", cached: false });
  send({ phase: "cancelled" });
  assert.equal(s.state().stage, "cancelled");
  assert.ok(!calls.includes("finished"));
});

test("a cancelled event from the backend ends the build", async () => {
  const { s, send } = await building();
  send({ phase: "cancelled" });
  assert.equal(s.state().stage, "cancelled");
});

test("cancel of a build that already ended waits for its real outcome", async () => {
  let answer!: (killed: boolean) => void;
  const b = backend({ cancel: () => new Promise((r) => (answer = r)) });
  const { s, send } = await building(b);
  send(compiling(9));
  const pending = s.cancel();
  assert.equal(s.state().cancelling, true);
  answer(false);
  await pending;
  assert.deepEqual([s.state().stage, s.state().cancelling], ["building", false]);
  send({ phase: "done", library: "/l", cached: false });
  assert.equal(s.state().stage, "ready");
});

test("cancel pressed before the ticket arrives cancels that build once it has an id", async () => {
  let ticket!: () => void;
  const b = backend({ start: () => new Promise((r) => (ticket = () => r({ build_id: 5, cached: false }))) });
  const { s } = open(b);
  await reach(s, "needs-consent");
  s.accept();
  for (let i = 0; i < 25 && !ticket; i++) await settled();
  await s.cancel();
  assert.equal(s.state().stage, "cancelled");
  ticket();
  await settled();
  assert.deepEqual(b.calls.filter((c) => c.startsWith("cancel")), ["cancel 5"]);
  assert.equal(s.state().stage, "cancelled");
});

test("progress never goes backwards", async () => {
  const { s, send } = await building();
  const seen: number[] = [];
  s.subscribe(() => seen.push(progressOf(s.state()) ?? -1));
  send(compiling(5, "five"));
  send(compiling(3, "three"));
  send({ phase: "resolving" });
  assert.deepEqual([s.state().stage, s.state().done, s.state().unit], ["building", 5, "five"]);
  send(compiling(7));
  send({ phase: "linking" });
  send(compiling(8));
  assert.deepEqual([s.state().step, s.state().done], ["linking", 7]);
  assert.deepEqual(seen, [...seen].sort((a, b) => a - b), `went back: ${seen}`);
});

test("the log tail names the crates compiled, once each, and stays short", async () => {
  const { s, send } = await building();
  for (let i = 1; i <= 20; i++) {
    send(compiling(i, `c${i}`, 20));
    send(compiling(i, `c${i}`, 20));
  }
  assert.deepEqual(s.state().log, ["c13", "c14", "c15", "c16", "c17", "c18", "c19", "c20"]);
});

test("events of another mod, version or build change nothing", async () => {
  const { s, send, calls } = await building();
  const before = s.state();
  send({ phase: "failed", reason: "compile", log_tail: "x" }, { mod_id: "other_mod" });
  send({ phase: "done", library: "/l", cached: false }, { version: "9.9.9" });
  send({ phase: "cancelled" }, { build_id: 77 });
  assert.equal(s.state(), before);
  assert.ok(!calls.includes("finished"));
});

test("events that arrive before the ticket are applied once it does", async () => {
  let send!: ReturnType<typeof backend>["send"];
  const b = backend({
    start: async () => {
      send({ phase: "cancelled" }, { build_id: 3 }); // an older build of the same mod
      send(compiling(1));
      send({ phase: "done", library: "/l", cached: false });
      return { build_id: 1, cached: false };
    },
  });
  send = b.send;
  const { s } = open(b);
  await reach(s, "needs-consent");
  s.accept();
  await reach(s, "ready");
});

test("the full log is the backend's, for the session's own build", async () => {
  const { s, calls } = await building();
  assert.equal(await s.fullLog(), "the whole log");
  assert.equal(calls.at(-1), "log 1");
});

// --- The store: sessions outlive their dialog ------------------------------------------------------------------

test("closing the dialog of a running build hides it and the build goes on", async () => {
  const b = backend();
  const store = createBuildStore();
  store.open(TARGET, b.ports);
  const s = store.shown()!;
  await reach(s, "needs-consent");
  s.accept();
  for (let i = 0; i < 25 && s.state().buildId === null; i++) await settled();
  store.close();
  assert.equal(store.shown(), null);
  assert.equal(store.get(TARGET.id), s);
  b.send(compiling(2));
  assert.equal(s.state().done, 2, "still listening");
  store.open(TARGET, b.ports);
  assert.equal(store.shown(), s, "the same build comes back");
  assert.equal(b.calls.filter((c) => c.startsWith("start")).length, 1);
});

test("closing the question refuses it and forgets the session", async () => {
  const calls: string[] = [];
  const b = backend({ install: registryPackage(calls) });
  const store = createBuildStore();
  store.open(TARGET, b.ports);
  await reach(store.shown()!, "needs-consent");
  store.close();
  await settled();
  assert.deepEqual([store.shown(), store.get(TARGET.id)], [null, null]);
  assert.deepEqual(calls, ["inspect package"]);
  assert.equal(b.listeners(), 0, "stopped listening");
});

test("a closed finished build is forgotten; a hidden failed one comes back with its error", async () => {
  const b = backend();
  const store = createBuildStore();
  let changes = 0;
  store.subscribe(() => changes++);
  store.open(TARGET, b.ports);
  const s = store.shown()!;
  await reach(s, "needs-consent");
  s.accept();
  for (let i = 0; i < 25 && s.state().buildId === null; i++) await settled();
  store.close();
  const hidden = changes;
  b.send({ phase: "failed", reason: "compile", log_tail: "boom" });
  assert.ok(changes > hidden, "the rows hear about a hidden build");
  store.open(TARGET, b.ports);
  assert.equal(store.shown(), s);
  store.close();
  assert.equal(store.get(TARGET.id), null);
  await settled();
  assert.equal(b.listeners(), 0);

  store.open(TARGET, b.ports);
  const again = store.shown()!;
  assert.notEqual(again, s, "a fresh build");
  await reach(again, "needs-consent");
  again.accept();
  for (let i = 0; i < 25 && again.state().buildId === null; i++) await settled();
  b.send({ phase: "done", library: "/l", cached: false }, { build_id: again.state().buildId! });
  assert.equal(again.state().stage, "ready");
  store.close();
  assert.equal(store.get(TARGET.id), null, "a finished build is not kept");
});

// --- Small rules ---------------------------------------------------------------------------------------------

test("a build starts only with a compiler, a linker and the player's yes", () => {
  assert.equal(toolchainReady(READY), true);
  assert.equal(toolchainReady(NO_RUST), false);
  assert.equal(toolchainReady(NO_LINKER), false);
  assert.equal(canStart(READY, true), true);
  assert.equal(canStart(READY, false), false);
  assert.equal(canStart(NO_RUST, true), false);
});

test("only native mods of the Avenue format are built on this computer", () => {
  assert.equal(builtHere({ kind: "native", format: "avenue" }), true);
  assert.equal(builtHere({ kind: "wasm", format: "avenue" }), false);
  assert.equal(builtHere({ kind: "content", format: "avenue" }), false);
  assert.equal(builtHere({ kind: "native", format: "classic" }), false);
});

test("installing or updating a native mod opens the build dialog instead of the plain install", async () => {
  const plain: string[] = [];
  const native: string[] = [];
  const gated = gateInstaller({ request: async (m: RegistryMod) => void plain.push(m.id), other: 1 }, (m) => native.push(m.id));
  await gated.request({ id: "a", kind: "native", format: "avenue" } as RegistryMod);
  await gated.request({ id: "b", kind: "wasm", format: "avenue" } as RegistryMod);
  assert.deepEqual([native, plain, gated.other], [["a"], ["b"], 1]);
});

test("an installed mod offers Build, Rebuild or its progress by its build state", () => {
  assert.equal(buildAction({}, false), null, "a backend without native builds offers nothing");
  assert.equal(buildAction({ buildState: "notNeeded" }, false), null);
  assert.equal(buildAction({ buildState: "ready" }, false), null);
  assert.equal(buildAction({ buildState: "needsBuild" }, false), "build");
  assert.equal(buildAction({ buildState: "needsToolchain" }, false), "build");
  assert.equal(buildAction({ buildState: "failed" }, false), "build");
  assert.equal(buildAction({ buildState: "stale" }, false), "rebuild");
  assert.equal(buildAction({ buildState: "building" }, false), "progress");
  assert.equal(buildAction({ buildState: "needsBuild" }, true), "progress", "this window is building it now");
});

// Behaviour: a mod the profile refuses (WASM-only: native, or needing a native mod) offers no build, whatever its
// build state says. Why: a WASM-only profile never asks for a compiler.
test("a mod incompatible with the profile offers no build", () => {
  const incompatible = "incompatible with WASM-only: it is a native package";
  assert.equal(buildAction({ buildState: "needsBuild", incompatible }, false), null);
  assert.equal(buildAction({ buildState: "stale", incompatible }, false), null);
  assert.equal(buildAction({ buildState: "needsToolchain", incompatible }, true), null);
});

// --- The preview backend, through the window's own ports -------------------------------------------------------

/** The commands answered by the preview's native backend, its events sent as the desktop app sends them. */
function preview(scenario: NativeScenario, step: () => Promise<void> = async () => {}) {
  const sent: BuildEvent[] = [];
  const handlers = createNativeMock({
    emit: (event, payload) => {
      if (event === "avenue://native-build") sent.push(payload as BuildEvent);
      void emit(event, payload);
    },
    scenario: () => scenario,
    step,
  });
  recordIpc(handlers);
  const s = createBuildSession(TARGET, apiPorts());
  s.start();
  return { s, sent, handlers };
}

const accepted = async (p: ReturnType<typeof preview>) => {
  const st = await reach(p.s, "needs-consent");
  p.s.accept();
  return st;
};

test("preview: a build runs every phase to ready, and the same source is then cached", async () => {
  const p = preview("build");
  const asked = await accepted(p);
  assert.match(asked.inspection!.sha256, /^[0-9a-f]{64}$/);
  await reach(p.s, "ready");
  assert.deepEqual([...new Set(p.sent.map((e) => e.progress.phase))], ["verifying", "extracting", "resolving", "compiling", "linking", "promoting", "done"]);

  const again = createBuildSession(TARGET, apiPorts());
  again.start();
  const st = await reach(again, "needs-consent");
  assert.equal(st.inspection!.cached, true);
  again.accept();
  await reach(again, "cached");
});

test("preview: a missing compiler is installed with progress lines, then the build runs", async () => {
  const p = preview("toolchain-missing");
  await accepted(p);
  assert.equal((await reach(p.s, "toolchain-missing")).toolchain?.source, null);
  const lines: string[] = [];
  p.s.subscribe(() => p.s.state().stage === "provisioning" && lines.push(...p.s.state().log));
  p.s.provision();
  await reach(p.s, "ready");
  assert.ok(lines.length > 0, "the install reports what it does");
});

test("preview: a missing linker is reported with its kind", async () => {
  const p = preview("linker-missing");
  await accepted(p);
  assert.deepEqual((await reach(p.s, "toolchain-missing")).toolchain?.linker, { status: "missing_xcode_clt" });
});

test("preview: a cache hit sends no build events", async () => {
  const p = preview("cache-hit");
  await accepted(p);
  await reach(p.s, "cached");
  assert.deepEqual(p.sent, []);
});

test("preview: a compile error ends in a failure with the compiler's words, also on retry", async () => {
  const p = preview("error");
  await accepted(p);
  const first = await reach(p.s, "failed");
  assert.equal(first.failure?.reason, "compile");
  assert.match(first.failure!.detail, /error\[E0308\]/);
  assert.match(await p.s.fullLog(), /error\[E0308\]/);
  p.s.retry();
  await reach(p.s, "failed");
  assert.ok(p.s.state().buildId! > first.buildId!, "a new build");
});

test("preview: cancel mid-build stops the events", async () => {
  const queue: (() => void)[] = [];
  const p = preview("build", () => new Promise<void>((r) => queue.push(r)));
  const release = async () => {
    queue.splice(0).forEach((r) => r());
    await settled();
  };
  await accepted(p);
  for (let i = 0; i < 100 && p.s.state().stage !== "building"; i++) await release();
  assert.equal(p.s.state().stage, "building");
  await p.s.cancel();
  await reach(p.s, "cancelled");
  const n = p.sent.length;
  for (let i = 0; i < 20; i++) await release();
  assert.equal(p.sent.length, n, "nothing after the cancelled event");
  assert.equal(p.sent.at(-1)?.progress.phase, "cancelled");
});

test("preview: a token starts one build only", async () => {
  const { s, handlers } = preview("build", () => new Promise(() => {})); // the build never gets past its first step
  await reach(s, "needs-consent");
  const i = (await handlers.inspect_native_source({ id: "x", version: "1.0.0" })) as NativeSourceInspection;
  await handlers.start_native_build({ token: i.token });
  await assert.rejects(async () => handlers.start_native_build({ token: i.token }));
});
