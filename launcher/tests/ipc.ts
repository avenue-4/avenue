// Records the commands the app's code invokes, answering each from a table, in place of `src-tauri/src/lib.rs`.

import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";

import type { RegistryMod } from "../src/types";

export interface Call {
  cmd: string;
  args: unknown;
}

/** Starts answering `invoke`: a function in `answers` is called (it may throw), any other value is returned. */
export function recordIpc(answers: Record<string, unknown> = {}): Call[] {
  clearMocks();
  const seen: Call[] = [];
  mockIPC(
    (cmd, args) => {
      seen.push({ cmd, args });
      const a = answers[cmd];
      return typeof a === "function" ? (a as (args: unknown) => unknown)(args) : (a ?? null);
    },
    { shouldMockEvents: true },
  );
  return seen;
}

/** The registry entry the player picked (only the fields the commands read). */
export const LISTED = {
  slug: "city-lens",
  id: "city_lens",
  version: "0.1.0",
  sha256: "ab".repeat(32),
} as RegistryMod;
