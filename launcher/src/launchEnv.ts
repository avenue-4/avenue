// The environment variables the Display settings and the profile's own switches add to a launch, as `launch.rs`
// `command_line` sets them. The browser preview shows this list; the desktop app asks the backend.

import type { Display, Profile } from "./types";

/** `AVENUE_MUTE`, the frame-rate flags and `AVENUE_FPS_HUD`, in the order the backend adds them. VSync is always
 *  explicit (`1` or `0`): told nothing, the engine turns it on by itself on macOS for any cap up to 120. With no cap
 *  at all (no maximum, no original pacing, VSync off) it is also told `AVENUE_MAX_FPS=0`, else it paces its loop at
 *  the display's rate. `src-tauri/tests/fixtures/launch_env.json` pins the same table on both sides. */
export function displayEnv(d: Display): [string, string][] {
  const env: [string, string][] = [];
  if (d.mute) env.push(["AVENUE_MUTE", "1"]);
  env.push(["AVENUE_VSYNC", d.vsync ? "1" : "0"]);
  if (d.originalFpsCap) env.push(["AVENUE_ORIGINAL_FPS_CAP", "1"]);
  if (d.maxFps > 0) env.push(["AVENUE_MAX_FPS", String(d.maxFps)]);
  else if (!d.vsync && !d.originalFpsCap) env.push(["AVENUE_MAX_FPS", "0"]);
  env.push(["AVENUE_FPS_HUD", d.fpsHud]);
  return env;
}

/** `mods_profile::PROFILE_ENV`. */
export const MODS_PROFILE_ENV = "AVENUE_MODS_PROFILE";

/** `launch::WIN32_PARITY_ENV`. */
export const WIN32_PARITY_ENV = "AVENUE_WIN32_PARITY";

/** The variables a profile's own switches add, after the display flags and before the player's extra variables, as
 *  `launch.rs` `command_line` adds them: `AVENUE_WIN32_PARITY=1` only when Windows 32-bit parity is on, then
 *  `AVENUE_MODS_PROFILE=wasm-only` only for a WASM-only profile. */
export function profileEnv(p: Profile): [string, string][] {
  const env: [string, string][] = p.win32Parity === true ? [[WIN32_PARITY_ENV, "1"]] : [];
  if (p.modsProfile === "wasm-only") env.push([MODS_PROFILE_ENV, "wasm-only"]);
  return env;
}
