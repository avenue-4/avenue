// The Mods page's legacy plugins, apart from their drawing: which ones a filter and a search show, and when a
// toggle may move one between `Plugins/` and `PluginsDisabled/`.

import type { LegacyPlugin } from "./types";

/** The Mods page filter pills (`ModsView`). */
export type ModsFilter = "all" | "enabled" | "attention" | "native" | "wasm" | "content" | "legacy";

/** The legacy plugins shown under `filter` whose name holds `query` (any case): only the All and Legacy pills
 *  list them. */
export function visibleLegacy(plugins: readonly LegacyPlugin[], filter: ModsFilter, query: string): LegacyPlugin[] {
  if (filter !== "all" && filter !== "legacy") return [];
  const needle = query.trim().toLowerCase();
  return plugins.filter((p) => !needle || p.name.toLowerCase().includes(needle));
}

/** Why a legacy plugin's toggle is held: the game is running (it reads `Plugins/` while it plays), or a move of
 *  that plugin is already under way. */
export type LegacyBlock = "gameRunning" | "busy";

export function legacyToggleBlock(gameRunning: boolean, busy: boolean): LegacyBlock | null {
  if (gameRunning) return "gameRunning";
  return busy ? "busy" : null;
}

/** Moves `p` on or off through `move` unless [`legacyToggleBlock`] holds it; `null` when nothing was sent. */
export async function toggleLegacy<T>(
  p: LegacyPlugin,
  on: boolean,
  state: { gameRunning: boolean; busy: boolean },
  move: (name: string, on: boolean) => Promise<T>,
): Promise<T | null> {
  if (legacyToggleBlock(state.gameRunning, state.busy)) return null;
  return move(p.name, on);
}
