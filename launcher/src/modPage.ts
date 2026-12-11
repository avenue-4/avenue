// The launcher's mod page: one model for any mod, whatever it was opened from. An installed mod brings its own
// manifest (texts in the player's language, settings with their current values, what it asks for, its relations);
// a registry mod brings the listing (creator, tags, downloads, stars, the verified seal) and its own page
// (`GET /api/v1/mods/<slug>`: the settings the latest version declares, its licence). A mod that is both shows the
// installed copy's texts and values with the registry's facts. What no source has stays out: the page hides that
// section instead of showing something else in its place.

import { installedDependencies } from "./components/ModRelations";
import { accessKindOf } from "./components/Permissions";
import { semverGt } from "./mock";
import { choiceLabels, localized, modName, modSummary } from "./modText";
import type { AccessKind, Field, ModDependency, ModInfo, RegistryMod, SettingValue, Values } from "./types";

/** A label or description as the registry sends it: a plain string, or the default text and its translations. */
type WireText = string | { default?: string; translations?: Record<string, string> } | null | undefined;

/** One `settings_schema` entry of `GET /api/v1/mods/<slug>` (website `registry._check_setting`). */
export interface WireSetting {
  key?: unknown;
  type?: unknown;
  default?: unknown;
  label?: WireText;
  description?: WireText;
  min?: unknown;
  max?: unknown;
  options?: unknown;
  max_len?: unknown;
}

/** What a mod's registry page adds to the listing (`registry::WireModDetail`, snake_case as the registry sends it):
 *  its settings, licence and compatibility, and the website's tabs (README, quality, stats, versions). */
export interface WireModDetail {
  slug?: string;
  id?: string;
  latest_version?: string;
  settings_schema?: unknown;
  license?: string | null;
  breaks_original_saves?: boolean;
  compatibility_reason?: string | null;
  readme?: unknown;
  quality?: unknown;
  quality_checklist?: unknown;
  stats?: unknown;
  versions?: unknown;
}

/** One row of the Quality Score checklist (website `views/mods.py` `quality_checklist`). */
export interface QualityRow {
  key: string;
  state: "pass" | "partial" | "fail" | "unknown";
  earned: number;
  max: number;
  /** False for a publishing requirement, which earns no points. */
  points: boolean;
}

/** One public version, newest first. */
export interface PageVersion {
  version: string;
  verified: boolean;
  createdAt: string | null;
  sizeBytes: number | null;
  sha256: string | null;
  downloads: number | null;
}

/** The Stats tab's numbers: the page's views and one value per UTC day for the last 30 days. */
export interface PageStats {
  views: number | null;
  days: string[];
  downloads: number[];
  stars: number[];
}

/** The registry page of one mod, read. */
export interface RegistryModDetail {
  version: string | null;
  settings: WireSetting[];
  license: string | null;
  breaksOriginalSaves: boolean;
  compatibilityReason: string | null;
  /** Markdown by locale; empty when the mod has no README. */
  readme: Record<string, string>;
  quality: { score: number; max: number; good: boolean } | null;
  checklist: QualityRow[];
  stats: PageStats | null;
  versions: PageVersion[];
}

const obj = (v: unknown): Record<string, unknown> | null => (v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : null);
const count = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) && v >= 0 ? v : null);
const text = (v: unknown): string | null => (typeof v === "string" && v.trim() ? v.trim() : null);
const STATES = ["pass", "partial", "fail", "unknown"] as const;

function readStats(v: unknown): PageStats | null {
  const s = obj(v);
  const series = obj(s?.series_30d);
  if (!s || !series || !Array.isArray(series.days)) return null;
  const days = series.days.filter((d): d is string => typeof d === "string");
  const values = (k: string) => days.map((_, i) => (Array.isArray(series[k]) ? (count((series[k] as unknown[])[i]) ?? 0) : 0));
  return { views: count(s.views), days, downloads: values("downloads"), stars: values("stars") };
}

export function readModDetail(w: WireModDetail): RegistryModDetail {
  const readme: Record<string, string> = {};
  for (const [lang, md] of Object.entries(obj(w.readme) ?? {})) if (typeof md === "string" && md.trim()) readme[lang] = md;
  const q = obj(w.quality);
  const checklist: QualityRow[] = Array.isArray(w.quality_checklist)
    ? w.quality_checklist.flatMap((r) => {
        const row = obj(r);
        if (!row || typeof row.key !== "string") return [];
        const state = (STATES as readonly unknown[]).includes(row.state) ? (row.state as QualityRow["state"]) : "unknown";
        return [{ key: row.key, state, earned: count(row.earned) ?? 0, max: count(row.max) ?? 0, points: row.points === true }];
      })
    : [];
  const versions: PageVersion[] = Array.isArray(w.versions)
    ? w.versions.flatMap((r) => {
        const v = obj(r);
        const version = text(v?.version);
        if (!v || !version) return [];
        return [{ version, verified: v.verified === true, createdAt: text(v.created_at), sizeBytes: count(v.size_bytes), sha256: text(v.sha256), downloads: count(v.downloads) }];
      })
    : [];
  return {
    version: w.latest_version?.trim() || null,
    settings: Array.isArray(w.settings_schema) ? (w.settings_schema.filter((s) => s && typeof s === "object") as WireSetting[]) : [],
    license: w.license?.trim() || null,
    breaksOriginalSaves: w.breaks_original_saves === true,
    compatibilityReason: w.compatibility_reason?.trim() || null,
    readme,
    quality: q && count(q.score) !== null ? { score: count(q.score)!, max: count(q.max) ?? 100, good: q.good_code_quality === true } : null,
    checklist,
    stats: readStats(w.stats),
    versions,
  };
}

/** The README in the player's language: theirs, else its base language (`pt` for `pt-BR`), else English, else the
 *  first one written. */
export function pickReadme(readme: Record<string, string>, lang: string): { lang: string; text: string } | null {
  const langs = Object.keys(readme);
  if (!langs.length) return null;
  const base = lang.split("-")[0];
  const at = langs.find((l) => l === lang) ?? langs.find((l) => l.split("-")[0] === base) ?? langs.find((l) => l === "en") ?? langs[0];
  return { lang: at, text: readme[at] };
}

/** One setting as the page shows it: its texts in the player's language, its default and bounds, and, for an
 *  installed mod, the value saved for the profile. A choice's default and value are the option itself. */
export interface PageSetting {
  key: string;
  label: string;
  description: string;
  type: "bool" | "int" | "float" | "choice" | "text";
  default: SettingValue;
  min?: number;
  max?: number;
  /** A choice's options in order, each with its label in the player's language. */
  options?: { value: string; label: string }[];
  maxLen?: number;
  /** The saved value; absent for a mod that is not installed. */
  value?: SettingValue;
}

const finite = (v: unknown): number | undefined => (typeof v === "number" && Number.isFinite(v) ? v : undefined);

function wireText(t: WireText, lang: string): string {
  if (typeof t === "string") return t;
  if (!t || typeof t !== "object") return "";
  return localized(t.translations, lang, t.default ?? "");
}

/** The settings a registry mod declares, as the page shows them. An entry the launcher cannot read is left out. */
export function settingsFromWire(wire: WireSetting[], lang: string): PageSetting[] {
  const out: PageSetting[] = [];
  for (const s of wire) {
    if (typeof s.key !== "string" || !s.key) continue;
    const texts = { key: s.key, label: wireText(s.label, lang) || s.key, description: wireText(s.description, lang) };
    switch (s.type) {
      case "bool":
        if (typeof s.default === "boolean") out.push({ ...texts, type: "bool", default: s.default });
        break;
      case "int":
      case "float":
        if (finite(s.default) !== undefined) out.push({ ...texts, type: s.type, default: s.default as number, min: finite(s.min), max: finite(s.max) });
        break;
      case "string":
      case "text":
        if (typeof s.default === "string") out.push({ ...texts, type: "text", default: s.default, maxLen: finite(s.max_len) });
        break;
      case "choice": {
        const options = Array.isArray(s.options) ? s.options.filter((o): o is string => typeof o === "string") : [];
        const def = typeof s.default === "number" ? options[s.default] : typeof s.default === "string" ? s.default : undefined;
        if (options.length && def !== undefined && options.includes(def))
          out.push({ ...texts, type: "choice", default: def, options: options.map((o) => ({ value: o, label: o })) });
        break;
      }
    }
  }
  return out;
}

/** The registry's declared settings as an installed mod's schema, for the browser preview: a browser cannot open
 *  the package it installs, so the preview gives the mod what its registry page declares. An entry the launcher
 *  cannot read is left out, like `settingsFromWire`. */
export function fieldsFromWire(wire: WireSetting[]): Field[] {
  const texts = (s: WireSetting & { key: string }) => {
    const label = s.label && typeof s.label === "object" ? s.label : { default: s.label ?? "" };
    const description = s.description && typeof s.description === "object" ? s.description : { default: s.description ?? "" };
    return {
      key: s.key,
      label: label.default || s.key,
      description: description.default ?? "",
      ...(label.translations ? { labelI18n: label.translations } : {}),
      ...(description.translations ? { descriptionI18n: description.translations } : {}),
    };
  };
  const out: Field[] = [];
  for (const read of settingsFromWire(wire, "")) {
    const s = wire.find((w) => w.key === read.key)! as WireSetting & { key: string };
    const t = texts(s);
    if (read.type === "bool") out.push({ ...t, type: "bool", default: read.default as boolean });
    else if (read.type === "int" || read.type === "float")
      out.push({ ...t, type: read.type, default: read.default as number, min: read.min ?? Number.MIN_SAFE_INTEGER, max: read.max ?? Number.MAX_SAFE_INTEGER });
    else if (read.type === "text") out.push({ ...t, type: "text", default: read.default as string, ...(read.maxLen !== undefined ? { maxLen: read.maxLen } : {}) });
    else {
      const options = read.options!.map((o) => o.value);
      out.push({ ...t, type: "choice", default: options.indexOf(read.default as string), options });
    }
  }
  return out;
}

/** A schema field's default as it is saved (a choice saves its option). */
export const fieldDefault = (f: Field): SettingValue => (f.type === "choice" ? f.options[f.default] : f.default);

/** An installed mod's settings, with the values saved for the profile when `values` is given. */
export function settingsFromSchema(schema: Field[], values: Values | null, lang: string): PageSetting[] {
  return schema.map((f) => {
    const texts = { key: f.key, label: localized(f.labelI18n, lang, f.label) || f.key, description: localized(f.descriptionI18n, lang, f.description ?? "") };
    const value = values ? (values[f.key] ?? fieldDefault(f)) : undefined;
    switch (f.type) {
      case "bool":
        return { ...texts, type: "bool", default: f.default, value };
      case "int":
      case "float":
        return { ...texts, type: f.type, default: f.default, min: f.min, max: f.max, value };
      case "text":
        return { ...texts, type: "text", default: f.default, maxLen: f.maxLen, value };
      case "choice": {
        const labels = choiceLabels(f, lang);
        return { ...texts, type: "choice", default: fieldDefault(f), options: f.options.map((o, i) => ({ value: o, label: labels[i] })), value };
      }
    }
  });
}

/** A setting's value in words: On or Off for a switch, a choice's label, a number or text as it is. */
export function settingText(s: Pick<PageSetting, "type" | "options">, v: SettingValue, onOff: (on: boolean) => string): string {
  if (s.type === "bool" || typeof v === "boolean") return onOff(v === true);
  if (s.type === "choice") return s.options?.find((o) => o.value === v)?.label ?? String(v);
  return String(v);
}

/** Who made the mod, as the registry knows them. */
export interface PageCreator {
  name: string;
  avatarUrl: string | null;
  profileUrl: string | null;
  verified: boolean;
}

export interface ModPageModel {
  id: string;
  slug: string | null;
  name: string;
  /** The longer text of the About section: the installed manifest's description, else the registry's summary. */
  description: string;
  /** The installed version, else the registry's latest. */
  version: string;
  /** The registry's latest version when it is newer than the installed one. */
  update: string | null;
  iconUrl: string | null;
  creator: PageCreator | null;
  authors: string[];
  /** Verified by the Avenue team (the registry's audit, or a built-in or verified install). */
  verified: boolean;
  /** Built into the engine. */
  builtIn: boolean;
  tags: string[];
  type: string | null;
  format: string | null;
  kind: string;
  accessKind: AccessKind;
  /** `null`: not known until the package is read. */
  capabilities: string[] | null;
  downloads: number | null;
  likes: number | null;
  updatedAt: string | null;
  license: string | null;
  sizeBytes: number | null;
  api: string | null;
  dependencies: ModDependency[];
  conflicts: string[];
  breaksOriginalSaves: boolean;
  compatibilityReason: string | null;
  /** `null`: not known (the registry page did not answer, or has not yet). */
  settings: PageSetting[] | null;
  pageUrl: string | null;
  installed: ModInfo | null;
  remote: RegistryMod | null;
}

/** The page of a mod from what is known of it: the installed copy, the registry's listing entry and its page. */
export function modPageModel({
  installed,
  remote,
  detail,
  lang,
  icon,
}: {
  installed: ModInfo | null;
  remote: RegistryMod | null;
  /** The registry page; `undefined` while it loads, `null` when it did not answer. */
  detail?: RegistryModDetail | null;
  lang: string;
  /** An installed mod's icon remembered from an earlier listing. */
  icon?: string | null;
}): ModPageModel {
  const i = installed;
  const r = remote;
  if (!i && !r) throw new Error("a mod page needs an installed mod or a registry entry");
  const creatorName = r ? r.creatorDisplayName || r.creatorUsername || r.authors.join(", ") : "";
  const capabilities = i ? i.capabilities : (r?.capabilities ?? null);
  const remoteSettings = detail ? settingsFromWire(detail.settings, lang) : null;
  return {
    id: i?.id ?? r!.id,
    slug: r?.slug ?? null,
    name: i ? modName(i, lang) : r!.name,
    description: (i ? modSummary(i, lang) : "") || r?.summary || "",
    version: i?.version ?? r!.version,
    update: i && r && semverGt(r.version, i.version) ? r.version : null,
    iconUrl: r?.iconUrl ?? icon ?? null,
    creator: r && creatorName ? { name: creatorName, avatarUrl: r.creatorAvatarUrl, profileUrl: r.creatorProfileUrl, verified: r.creatorVerified } : null,
    authors: i?.authors ?? r!.authors,
    verified: !!r?.verified || i?.origin === "verified" || i?.origin === "builtIn",
    builtIn: i?.origin === "builtIn",
    tags: r?.tags ?? [],
    type: r?.type || null,
    format: r?.format ?? (i ? "avenue" : null),
    kind: i?.kind ?? r!.kind,
    accessKind: i ? i.accessKind : accessKindOf(r!.kind, capabilities),
    capabilities,
    downloads: r ? r.downloads : null,
    likes: r ? r.likes : null,
    updatedAt: r?.updatedAt ?? null,
    license: detail?.license ?? null,
    sizeBytes: r?.sizeBytes || null,
    api: i?.api || r?.api || null,
    dependencies: i ? installedDependencies(i) : (r!.dependencies ?? []),
    conflicts: i?.conflicts ?? r?.conflicts ?? [],
    breaksOriginalSaves: i ? !!i.breaksOriginalSaves : !!detail?.breaksOriginalSaves,
    compatibilityReason: (i ? i.compatibilityReason : detail?.compatibilityReason) || null,
    // The installed copy's own schema and saved values win; a registry mod shows what its latest version declares.
    settings: i ? settingsFromSchema(i.schema, i.values, lang) : remoteSettings,
    pageUrl: r?.pageUrl ?? null,
    installed: i,
    remote: r,
  };
}

/** The host of a page address, for "Open on avenue4.dev". */
export function hostOf(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url.replace(/^https?:\/\//, "").split("/")[0];
  }
}
