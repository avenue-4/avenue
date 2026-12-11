// Behaviour: a registry install reads the package first, asks the player, and invokes `download_registry_mod`
// only after a yes, with the token of that inspection; a no, or a package that fails its check, downloads nothing.
// Every registry install of the window (Discover's cards, the mod page) goes through `useRegistryInstall`, which
// follows this order, and nowhere else.
// Why: the permissions the player confirms are those of the checked package; installing first and asking after
// would run a mod the player never allowed.

import "./setup";

import assert from "node:assert/strict";
import { afterEach, test } from "node:test";

import { clearMocks } from "@tauri-apps/api/mocks";

import { api } from "../src/api";
import { installWithConsent, type InstallSteps } from "../src/installFlow";
import type { PackageManifest } from "../src/types";
import { LISTED, recordIpc } from "./ipc";
import { launcherFile } from "./source";

afterEach(() => clearMocks());

const ANSWERS = { inspect_registry_mod: { id: "city_lens", inspectToken: "tok-7" }, download_registry_mod: { enabled: true } };

function steps(ask: InstallSteps["ask"]): InstallSteps {
  return {
    inspect: (m) => api.inspectRegistryMod(m),
    ask,
    install: (m, token) => api.downloadRegistryMod(m, token),
  };
}

const tick = () => new Promise((r) => setTimeout(r, 5));

test("nothing is downloaded while the question is open, and a yes installs the inspected package", async () => {
  const seen = recordIpc(ANSWERS);
  let asked: PackageManifest | null = null;
  let answer!: (allowed: boolean) => void;
  const run = installWithConsent(
    LISTED,
    steps((_m, manifest) => {
      asked = manifest;
      return new Promise((r) => (answer = r));
    }),
  );
  for (let i = 0; i < 100 && !asked; i++) await tick();
  assert.deepEqual(asked, ANSWERS.inspect_registry_mod, "the player is asked about the checked package");
  await tick();
  assert.deepEqual(seen.map((c) => c.cmd), ["inspect_registry_mod"]);
  answer(true);
  assert.equal(await run, true);
  assert.deepEqual(seen.map((c) => c.cmd), ["inspect_registry_mod", "download_registry_mod"]);
  assert.equal((seen[1].args as { inspectToken?: string }).inspectToken, "tok-7");
});

test("a no downloads nothing", async () => {
  const seen = recordIpc(ANSWERS);
  assert.equal(await installWithConsent(LISTED, steps(async () => false)), false);
  assert.deepEqual(seen.map((c) => c.cmd), ["inspect_registry_mod"]);
});

test("a package that fails its check is never asked about or installed", async () => {
  const seen = recordIpc({
    inspect_registry_mod: () => {
      throw "SHA-256 mismatch: nothing was installed";
    },
  });
  let asked = false;
  const run = installWithConsent(LISTED, steps(async () => (asked = true)));
  await assert.rejects(run, (e) => e === "SHA-256 mismatch: nothing was installed");
  assert.equal(asked, false);
  assert.deepEqual(seen.map((c) => c.cmd), ["inspect_registry_mod"]);
});

test("registry installs go only through installWithConsent", () => {
  const view = launcherFile("src/registryInstall.tsx");
  const install = view.indexOf("async function install(");
  assert.ok(install > 0);
  const downloads = [...view.matchAll(/api\.downloadRegistryMod\(/g)].map((m) => m.index);
  assert.equal(downloads.length, 1, "one download call");
  assert.ok(downloads[0] > install && downloads[0] < view.indexOf("\n  }\n", install), "inside install()");
  assert.deepEqual([...view.matchAll(/\binstall\(/g)].map((m) => m.index), [install + "async function ".length], "install() is never called directly");
  assert.match(view, /installWithConsent\(m, \{[\s\S]*?\binstall,\s*\}\)/);
  for (const f of ["src/App.tsx", "src/views/DiscoverView.tsx", "src/views/ModsView.tsx", "src/components/ModPage.tsx", "src/views/PlayView.tsx", "src/views/SettingsView.tsx"]) {
    assert.doesNotMatch(launcherFile(f), /downloadRegistryMod|download_registry_mod/, f);
  }
});
