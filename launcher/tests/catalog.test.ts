// Behaviour: Discover's results area says what the registry answered. Until a listing arrives: "the registry did not
// answer" (with Try again) after a failure, nothing while loading. A registry with no published mod says so, whatever
// filter is set; a search or a filter without a hit says "no mod matches". The loader keeps only the latest
// request's answer, keeps the last listing on screen when a refresh fails, and drops the error once the registry
// answers again.
// Why: an empty registry shown as "No mod matches. Try another search or kind." sends the player hunting for a
// search that cannot exist; a listing replaced by an older, slower answer shows results of a search they left.

import "./setup";

import assert from "node:assert/strict";
import { afterEach, test } from "node:test";

import { clearMocks } from "@tauri-apps/api/mocks";

import { api } from "../src/api";
import { catalogLoader, catalogView, type CatalogState } from "../src/catalog";
import type { RegistryListing, RegistryMod } from "../src/types";
import { LISTED, recordIpc } from "./ipc";
import { launcherFile } from "./source";

afterEach(() => clearMocks());

const listing = (mods: RegistryMod[]): RegistryListing => ({ registryUrl: "https://registry.test", count: mods.length, mods });
const EMPTY = listing([]);
const ONE = listing([LISTED]);

test("an empty registry is not a search without hits", () => {
  assert.equal(catalogView(EMPTY, null, 0, ""), "empty");
  assert.equal(catalogView(EMPTY, null, 0, "  "), "empty", "blank search text is no search");
  assert.equal(catalogView(EMPTY, null, 0, "lens"), "no_match", "the registry searched and found nothing");
  assert.equal(catalogView(ONE, null, 0, ""), "no_match", "mods exist; the filters hide them");
  assert.equal(catalogView(ONE, null, 1, ""), "results");
});

test("before a listing: unreachable after a failure, blank while loading; a kept listing wins over a later error", () => {
  assert.equal(catalogView(null, "connection refused", 0, ""), "unreachable");
  assert.equal(catalogView(null, null, 0, ""), "loading");
  assert.equal(catalogView(ONE, "connection refused", 1, ""), "results");
  assert.equal(catalogView(EMPTY, "connection refused", 0, ""), "empty");
});

test("the registry offline, then back: the error stays until it answers, then the listing replaces it", async () => {
  let online = false;
  const seen = recordIpc({
    fetch_registry_mods: () => {
      if (!online) throw "https://registry.test/api/v1/mods: connection refused";
      return { ...ONE };
    },
  });
  const state: CatalogState = { listing: null, error: null, loading: false };
  const load = catalogLoader(api.fetchRegistryMods, (patch) => Object.assign(state, patch));
  // Read through a call: an assertion on `state` must not narrow what the next answer changes.
  const now = (): CatalogState => state;

  await load("");
  assert.deepEqual(now(), { listing: null, error: "https://registry.test/api/v1/mods: connection refused", loading: false });
  assert.equal(catalogView(state.listing, state.error, 0, ""), "unreachable");

  online = true;
  const retry = load("");
  assert.equal(now().loading, true, "Try again shows the request running");
  await retry;
  assert.equal(now().error, null);
  assert.deepEqual(now().listing?.mods, [LISTED]);
  assert.equal(now().listing?.source, "live");
  assert.equal(now().loading, false);

  online = false;
  await load("");
  assert.deepEqual(now().listing?.mods, [LISTED], "a failed refresh keeps the last listing");
  assert.match(now().error ?? "", /connection refused/);
  assert.deepEqual(
    seen.map((c) => c.args),
    [{ query: null }, { query: null }, { query: null }],
  );
});

test("only the latest request's answer is kept, however the answers arrive", async () => {
  const answers = new Map<string, () => void>();
  recordIpc({
    fetch_registry_mods: (args: unknown) => {
      const q = (args as { query: string | null }).query ?? "";
      return new Promise((resolve) => answers.set(q, () => resolve(q === "lens" ? { ...ONE } : { ...EMPTY })));
    },
  });
  const state: CatalogState = { listing: null, error: null, loading: false };
  const load = catalogLoader(api.fetchRegistryMods, (patch) => Object.assign(state, patch));
  const older = load("le");
  const latest = load("lens");
  await new Promise((r) => setTimeout(r, 5));
  answers.get("lens")!();
  await latest;
  answers.get("le")!();
  await older;
  assert.deepEqual(state.listing?.mods, [LISTED], "the older, slower answer is dropped");
  assert.equal(state.loading, false);
});

test("Discover shows the empty-registry state and loads through the loader", () => {
  const view = launcherFile("src/views/DiscoverView.tsx");
  assert.match(view, /catalogLoader\(/);
  assert.match(view, /catalogView\(/);
  assert.match(view, /discover\.empty_catalog/);
});
