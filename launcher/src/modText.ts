// A mod's texts in the player's language: the translations come from its `mod.toml` (inline) and its
// `locales/<lang>.toml` files, read by the backend; whatever a language leaves out shows the `mod.toml` text.

import type { Field, PackageManifest } from "./types";

/** A manifest text in the player's language: the exact locale tag, then the same language (`pt` for `pt-BR`), then
 * the manifest's default text (its plain string, English, or its first translation). */
export function localized(byLocale: Record<string, string> | undefined, lang: string, fallback: string): string {
  if (!byLocale) return fallback;
  const tags = Object.keys(byLocale);
  const base = (tag: string) => tag.toLowerCase().split(/[-_]/)[0];
  const hit = tags.find((k) => k.toLowerCase() === lang.toLowerCase()) ?? tags.find((k) => base(k) === base(lang));
  return hit ? byLocale[hit] : fallback;
}

/** The mod's name in the player's language (`[mod] name` of a locale file), else its `mod.toml` name. */
export const modName = (m: Pick<PackageManifest, "name" | "nameI18n">, lang: string): string => localized(m.nameI18n, lang, m.name);

/** The mod's summary in the player's language (`[mod] summary`), else its `mod.toml` description. */
export const modSummary = (m: { description: string; descriptionI18n?: Record<string, string> }, lang: string): string =>
  localized(m.descriptionI18n, lang, m.description);

/** The label of each option of a choice setting, in option order; the value saved stays the option itself. A
 *  translation with another number of labels than options is not used. */
export function choiceLabels(f: Field & { type: "choice" }, lang: string): string[] {
  const tags: Record<string, string> = {};
  for (const [tag, labels] of Object.entries(f.choicesI18n ?? {})) if (labels.length === f.options.length) tags[tag] = tag;
  const tag = localized(tags, lang, "");
  return tag ? f.choicesI18n![tag] : f.options;
}
