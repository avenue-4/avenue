// Behaviour: every `invoke` of `src/api.ts` names a command `generate_handler!` registers and sends exactly the
// arguments its Rust function takes (camelCase, as Tauri expects); the calls made at run time carry those names.
// Why: a misspelt command or argument is only an error message at run time, in the one window that hits it.

import "./setup";

import assert from "node:assert/strict";
import { afterEach, test } from "node:test";

import { clearMocks } from "@tauri-apps/api/mocks";

import { api } from "../src/api";
import { LISTED, recordIpc } from "./ipc";
import { invokeCalls, launcherFile, registeredCommands, rustCommands } from "./source";

afterEach(() => clearMocks());

const lib = launcherFile("src-tauri/src/lib.rs");
const commands = rustCommands(lib);
const registered = registeredCommands(lib);
const calls = invokeCalls(launcherFile("src/api.ts"));

test("every invoked command is registered and gets exactly the arguments its function takes", () => {
  // Both ways: a command the window never invokes is dead code the backend still exposes, and a count alone
  // ("at least 35 calls") passed with a command dropped from api.ts.
  assert.deepEqual([...new Set(calls.map((c) => c.command))].sort(), [...registered].sort(), "the commands api.ts invokes are the registered ones");
  const problems: string[] = [];
  for (const c of calls) {
    const rust = commands.get(c.command);
    if (!registered.includes(c.command)) problems.push(`api.ts:${c.line}: ${c.command} is not registered`);
    if (!rust) {
      problems.push(`api.ts:${c.line}: there is no #[tauri::command] fn ${c.command}`);
      continue;
    }
    const sent = c.keys ?? [];
    for (const k of sent) if (!rust.args.has(k)) problems.push(`api.ts:${c.line}: ${c.command} has no argument ${k}`);
    for (const [k, a] of rust.args) if (!a.optional && !sent.includes(k)) problems.push(`api.ts:${c.line}: ${c.command} needs ${k}`);
  }
  for (const r of registered) if (!commands.has(r)) problems.push(`${r} is registered but is not a #[tauri::command]`);
  assert.deepEqual(problems, []);
});

test("the reader of this test sees a wrong name or a missing argument", () => {
  const wrong = invokeCalls('invoke<X>("open_ulr", { url }); invoke("inspect_registry_mod", { slug, expected_sha256 });');
  assert.deepEqual(wrong.map((c) => [c.command, c.keys]), [["open_ulr", ["url"]], ["inspect_registry_mod", ["slug", "expected_sha256"]]]);
  assert.ok(!registered.includes("open_ulr"));
  const inspect = commands.get("inspect_registry_mod")!;
  assert.deepEqual([...inspect.args.keys()], ["slug", "id", "version", "expectedSha256"]);
  assert.ok(!inspect.args.has("expected_sha256"));
});

test("a registry install sends the audited listing, and only with its inspection token", async () => {
  const seen = recordIpc({ inspect_registry_mod: { id: "city_lens", inspectToken: "tok-1" } });
  const listing = { slug: "city-lens", id: "city_lens", version: "0.1.0", expectedSha256: "ab".repeat(32) };
  await api.inspectRegistryMod(LISTED);
  assert.deepEqual(seen, [{ cmd: "inspect_registry_mod", args: listing }]);

  seen.length = 0;
  await assert.rejects(api.downloadRegistryMod(LISTED, undefined), (e) => e === "this package was not inspected: ask again");
  assert.deepEqual(seen, [], "nothing is invoked without the token");
  await api.downloadRegistryMod(LISTED, "tok-1");
  assert.deepEqual(seen, [{ cmd: "download_registry_mod", args: { ...listing, inspectToken: "tok-1" } }]);
});

test("optional arguments are sent as null", async () => {
  const seen = recordIpc({ fetch_registry_mods: { registryUrl: "https://mods.example", count: 0, mods: [] } });
  await api.togglePinMod("city_lens");
  await api.skipUpdateVersion("engine", "0.2.0");
  await api.fetchRegistryMods("");
  assert.deepEqual(seen, [
    { cmd: "toggle_pin_mod", args: { id: "city_lens", pinned: null } },
    { cmd: "skip_update_version", args: { kind: "engine", version: "0.2.0", id: null } },
    { cmd: "fetch_registry_mods", args: { query: null } },
  ]);
});
