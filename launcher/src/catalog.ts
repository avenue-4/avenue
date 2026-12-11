// Discover's registry listing: loading it (the latest request wins) and what its results area shows.

import { errText } from "./api";
import type { RegistryListing } from "./types";

/** What Discover holds of the registry. */
export interface CatalogState {
  listing: RegistryListing | null;
  error: string | null;
  loading: boolean;
}

/** The results area: the registry did not answer (no listing yet), loading, the cards, a registry with no published
 *  mod, or a search or filter without a hit. */
export type CatalogView = "unreachable" | "loading" | "results" | "empty" | "no_match";

/** What the results area shows for `listing` (the last one received), the last `error`, the number of cards the
 *  filters let through and the search text. A failed refresh keeps the last listing on screen. */
export function catalogView(listing: RegistryListing | null, error: string | null, shown: number, query: string): CatalogView {
  if (!listing) return error ? "unreachable" : "loading";
  if (shown > 0) return "results";
  // The registry searches server-side: no mod without a search text means none is published.
  return listing.mods.length === 0 && !query.trim() ? "empty" : "no_match";
}

/** Loads the registry's listing for a search text through `fetch`, reporting each change to `update`. Only the
 *  latest request's answer (or error) is kept; an older one arriving later is dropped. A failure keeps the listing
 *  already shown; an answer clears the error. */
export function catalogLoader(
  fetch: (query: string) => Promise<RegistryListing>,
  update: (patch: Partial<CatalogState>) => void,
): (query: string) => Promise<void> {
  let latest = 0;
  return async (query: string) => {
    const n = ++latest;
    update({ loading: true });
    try {
      const listing = await fetch(query);
      if (n === latest) update({ listing, error: null });
    } catch (e) {
      if (n === latest) update({ error: errText(e) });
    } finally {
      if (n === latest) update({ loading: false });
    }
  };
}

// --- Discover's saved preferences and the registry's dates ------------------------------------------------------

export type Audit = "all" | "verified" | "unverified";
export type Sort = "downloads" | "likes" | "updated" | "newest" | "name";
export type Layout = "grid" | "list";

/** website/app/browse.py SORTS, PER_PAGE, VERIFICATIONS. */
export const SORTS: Sort[] = ["downloads", "likes", "updated", "newest", "name"];
export const PAGE_SIZES = [12, 24, 48];
export const AUDITS: Audit[] = ["all", "verified", "unverified"];
export const LAYOUTS: Layout[] = ["grid", "list"];

/** Where Discover keeps the player's sort, page size, layout and audit filter. */
export const PREFS_KEY = "avenue-discover-prefs";

export interface DiscoverPrefs {
  sort: Sort;
  perPage: number;
  layout: Layout;
  audit: Audit;
}

export const PREFS_DEFAULT: DiscoverPrefs = { sort: "downloads", perPage: 24, layout: "grid", audit: "all" };

/** The saved preferences as they are read back, field by field: a value Discover does not offer (left by another
 *  version, or edited by hand) falls back to that field's default. */
export function sanitizePrefs(raw: unknown): DiscoverPrefs {
  const r = (raw && typeof raw === "object" && !Array.isArray(raw) ? raw : {}) as Record<string, unknown>;
  const pick = <T>(value: unknown, allowed: readonly T[], fallback: T): T => (allowed.includes(value as T) ? (value as T) : fallback);
  return {
    sort: pick(r.sort, SORTS, PREFS_DEFAULT.sort),
    perPage: pick(r.perPage, PAGE_SIZES, PREFS_DEFAULT.perPage),
    layout: pick(r.layout, LAYOUTS, PREFS_DEFAULT.layout),
    audit: pick(r.audit, AUDITS, PREFS_DEFAULT.audit),
  };
}

/** The saved preferences, or the defaults when there are none or they do not parse. */
export function loadPrefs(): DiscoverPrefs {
  try {
    return sanitizePrefs(JSON.parse(localStorage.getItem(PREFS_KEY) || "{}"));
  } catch {
    return PREFS_DEFAULT;
  }
}

/** Saves `prefs`; when storage is unavailable the choice lasts until the window closes. */
export function savePrefs(prefs: DiscoverPrefs) {
  try {
    localStorage.setItem(PREFS_KEY, JSON.stringify(prefs));
  } catch {
    /* kept in memory only */
  }
}

/** The site's `date` filter (website/app/i18n.py): the registry's UTC day in the medium form of `lang` ("Jan 2,
 *  2026"), or with `form` "short" only the day and month ("Jan 2", the stats chart's axis), as the site prints it, not
 *  shifted to the local zone. A date-only string ("2026-01-02") is that UTC day. A date that does not parse prints as
 *  nothing: the registry's dates are free-form strings, and formatting an invalid date throws. */
export function registryDay(s: string, lang?: string, form: "medium" | "short" = "medium"): string {
  const when = new Date(s);
  if (Number.isNaN(when.getTime())) return "";
  const options: Intl.DateTimeFormatOptions = form === "short" ? { day: "numeric", month: "short" } : { dateStyle: "medium" };
  return new Intl.DateTimeFormat(lang, { ...options, timeZone: "UTC" }).format(when);
}
