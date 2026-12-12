// The built-in profiles and the rules `config.rs` `LauncherConfig::normalize` keeps them to, for the browser
// preview (the desktop app reads the backend's config).

import type { Key } from "./i18n";
import { DEFAULT_PROFILE, VANILLA_PROFILE, type Profile } from "./types";

/** `mods::CLASSIC_THEME`: the original game's own panels. */
export const CLASSIC_THEME = "classic";
/** `mods::DEFAULT_THEME`: Avenue's HUD theme. */
export const DEFAULT_UI_THEME = "default";
/** `mods::CONSOLE_ALIAS`: what older launchers called the default theme. */
export const CONSOLE_ALIAS = "console";
/** `mods::ENHANCED_PRESET`: the official mods a fresh Enhanced profile starts with. */
export const ENHANCED_PRESET: readonly string[] = ["autosave", "community_fixes", "visual_clarity"];

/** `LauncherConfig::default().profiles`. */
export function defaultProfiles(): Profile[] {
  return [
    { id: VANILLA_PROFILE, name: "Vanilla 1:1", description: "The original game, no mods. Behaviour identical to SimCity 4 Deluxe.", modsEnabled: false, accent: "slate", uiTheme: CLASSIC_THEME, win32Parity: false, modsProfile: "compatibility" },
    { id: DEFAULT_PROFILE, name: "Enhanced", description: "Your mod set, shared with the in-game Mods screen.", modsEnabled: true, accent: "amber", uiTheme: DEFAULT_UI_THEME, win32Parity: false, modsProfile: "compatibility" },
    { id: "custom", name: "Custom", description: "A separate mod set with its own choices and settings.", modsEnabled: true, accent: "indigo", uiTheme: CLASSIC_THEME, win32Parity: false, modsProfile: "compatibility" },
  ];
}

/** `config.rs` `sanitize_id`: one character (code point) at a time, ASCII letters lower-cased, digits, `-` and `_`
 *  kept, any other character one `-`. Unicode lower-casing first would turn the Kelvin sign into `k`. */
const sanitize = (id: string) =>
  id ? Array.from(id, (c) => (/^[A-Za-z0-9_-]$/.test(c) ? c.toLowerCase() : "-")).join("") : "profile";

/** The profiles part of `LauncherConfig::normalize`: unique folder-name ids, a Vanilla profile with its mods off on
 *  the classic UI, every other one with its mods on, and Windows 32-bit parity off unless a profile turned it on. Returns the active profile id, kept only when it names a
 *  profile. */
export function normalizeProfiles(profiles: Profile[], active: string): { profiles: Profile[]; active: string } {
  const out = profiles.length ? profiles : defaultProfiles();
  const seen = new Set<string>();
  for (const p of out) {
    p.id = sanitize(p.id);
    const base = p.id;
    for (let n = 2; seen.has(p.id); n++) p.id = `${base}-${n}`;
    seen.add(p.id);
    p.modsEnabled = p.id !== VANILLA_PROFILE;
    // Off unless turned on: a config saved before the switch existed has no field, and only `true` turns it on.
    p.win32Parity = p.win32Parity === true;
    // `config.rs` `ModsProfile`: compatibility unless the profile chose WASM-only.
    p.modsProfile = p.modsProfile === "wasm-only" ? "wasm-only" : "compatibility";
    if (!p.name.trim()) p.name = p.id;
    // The classic UI is the original game's only one, so Vanilla always uses it; Enhanced starts on the default HUD
    // theme also when its file never named one, and an older launcher's `console` is that theme.
    if (p.id === VANILLA_PROFILE) p.uiTheme = CLASSIC_THEME;
    else if (!p.uiTheme?.trim()) p.uiTheme = p.id === DEFAULT_PROFILE ? DEFAULT_UI_THEME : CLASSIC_THEME;
    else if (p.uiTheme.trim() === CONSOLE_ALIAS) p.uiTheme = DEFAULT_UI_THEME;
    if (p.id === VANILLA_PROFILE || (typeof p.uiThemeDir === "string" && !p.uiThemeDir.trim())) delete p.uiThemeDir;
  }
  if (!out.some((p) => p.id === VANILLA_PROFILE)) out.unshift(defaultProfiles()[0]);
  return { profiles: out, active: out.some((p) => p.id === active) ? active : out[0].id };
}

/** `Profile::mod_preset`: the mods a profile starts with. */
export const modPreset = (p: Profile): readonly string[] => (p.modsEnabled && p.id === DEFAULT_PROFILE ? ENHANCED_PRESET : []);

/** What a profile card offers now. */
export interface ProfileActions {
  deleteDisabled: boolean;
  /** Why Delete is off, as a message key (shown on the menu item). */
  deleteReason: Key | null;
}

/** Delete is off for Vanilla and Enhanced (they always exist), for the profile in use (deleting it would switch
 *  the launcher to Vanilla without a word) and for every profile while the game runs. */
export function profileActions(p: Profile, now: { active: boolean; running: boolean }): ProfileActions {
  const off = (deleteReason: Key): ProfileActions => ({ deleteDisabled: true, deleteReason });
  if (p.id === VANILLA_PROFILE) return off("data.no_delete_vanilla");
  if (p.id === DEFAULT_PROFILE) return off("data.no_delete");
  if (now.running) return off("data.no_delete_running");
  if (now.active) return off("data.no_delete_active");
  return { deleteDisabled: false, deleteReason: null };
}
