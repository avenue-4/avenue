// The launcher's languages: the catalogs, the player's language and the `useT()` hook every view uses.
//
// `en.ts` is the source. Each other catalog is typed `Messages`, so a missing or extra key fails `tsc`. A value is a
// string, or plural forms (`one`, `few`, `many`, `other`) where English has them, picked with Intl.PluralRules.
// `{name}` marks a placeholder; `<code>…</code>` style tags mark spans `rich()` renders as elements.
// The choice lives in the launcher config (`language`, config.rs); until it is set App shows the LanguagePicker.
// Not translated: user content (mod names, descriptions, profile names), and errors from the backend.

import { createContext, Fragment, type ComponentChildren } from "preact";
import { useCallback, useContext, useEffect, useMemo, useState } from "preact/hooks";

import { withMod } from "../platform";

import { de } from "./de";
import { en } from "./en";
import { es } from "./es";
import { ptBR } from "./pt-BR";
import { ru } from "./ru";
import { zhCN } from "./zh-CN";

export type Plural = { zero?: string; one?: string; two?: string; few?: string; many?: string; other: string };
type Source = typeof en;
export type Key = keyof Source;
/** A translation: every key of `en`, a string where English has a string, plural forms where English has them. */
export type Messages = { [K in Key]: Source[K] extends string ? string : Plural };

/** The order is the picker's. `flag` names a drawing of `components/Flag.tsx`. */
export const LANGUAGES = [
  { code: "en", name: "English", flag: "us" },
  { code: "es", name: "Español", flag: "es" },
  { code: "pt-BR", name: "Português (Brasil)", flag: "br" },
  { code: "ru", name: "Русский", flag: "ru" },
  { code: "zh-CN", name: "简体中文", flag: "cn" },
  { code: "de", name: "Deutsch", flag: "de" },
] as const;
export type Lang = (typeof LANGUAGES)[number]["code"];

const CATALOGS: Record<Lang, Messages> = { en, es, "pt-BR": ptBR, ru, "zh-CN": zhCN, de };

/** One language tag (`pt-PT`, `zh-Hant-TW`, `de_AT`) to a language the launcher has, or null. */
export function matchLanguage(tag: string | null | undefined): Lang | null {
  if (!tag) return null;
  const t = tag.trim().replace(/_/g, "-").toLowerCase();
  const exact = LANGUAGES.find((l) => l.code.toLowerCase() === t);
  if (exact) return exact.code;
  const base = t.split("-")[0];
  return ({ en: "en", es: "es", pt: "pt-BR", ru: "ru", zh: "zh-CN", de: "de" } as Record<string, Lang>)[base] ?? null;
}

/** The computer's language, from the system locale the webview reports; English when the launcher lacks it. */
export function detectLanguage(): Lang {
  const tags = typeof navigator === "undefined" ? [] : navigator.languages?.length ? navigator.languages : [navigator.language];
  for (const tag of tags) {
    const hit = matchLanguage(tag);
    if (hit) return hit;
  }
  return "en";
}

export type Vars = Record<string, string | number>;
type Tags = Record<string, (chunk: string) => ComponentChildren>;

const DEFAULT_TAGS: Tags = {
  code: (c) => <code className="font-mono text-[0.92em]">{c}</code>,
  b: (c) => <strong className="font-medium text-ink">{c}</strong>,
};

export interface I18n {
  lang: Lang;
  setLang: (lang: Lang) => void;
  /** A message with `{placeholders}` filled; numbers are formatted for the language. */
  t: (key: Key, vars?: Vars) => string;
  /** A plural message: the form for `n`, with `{n}` filled. */
  tn: (key: Key, n: number, vars?: Vars) => string;
  /** A message whose `<tag>…</tag>` spans become elements (`code` and `b` by default). */
  rich: (key: Key, vars?: Vars, tags?: Tags) => ComponentChildren;
  number: (n: number) => string;
  /** A date and time in the language's short form. */
  dateTime: (when: number | string | Date) => string;
  date: (when: number | string | Date) => string;
}

/** The message for `key` in `lang`, else in English, else the key itself: keys built at runtime from data (a saved
 *  sort, a registry type) may name no message, and a missing message must not take the page down. */
function lookup(lang: Lang, key: Key): string | Plural {
  const raw = (CATALOGS[lang][key] ?? en[key]) as string | Plural | undefined;
  if (raw !== undefined) return raw;
  if (import.meta.env.DEV) console.warn(`i18n: no message ${key}`);
  return key;
}

/** `format(new Date(when))`, or nothing for a date that does not parse (formatting an invalid date throws). */
function safeDate(format: Intl.DateTimeFormat, when: number | string | Date): string {
  const d = new Date(when);
  return Number.isNaN(d.getTime()) ? "" : format.format(d);
}

function fill(text: string, vars: Vars | undefined, fmt: Intl.NumberFormat): string {
  if (!vars) return text;
  return text.replace(/\{(\w+)\}/g, (m, name: string) => {
    const v = vars[name];
    return v === undefined ? m : typeof v === "number" ? fmt.format(v) : v;
  });
}

function richText(text: string, tags: Tags): ComponentChildren[] {
  const out: ComponentChildren[] = [];
  const re = /<(\w+)>([\s\S]*?)<\/\1>/g;
  let last = 0;
  let m: RegExpExecArray | null;
  while ((m = re.exec(text))) {
    if (m.index > last) out.push(text.slice(last, m.index));
    const render = tags[m[1]];
    out.push(<Fragment key={m.index}>{render ? render(m[2]) : m[2]}</Fragment>);
    last = re.lastIndex;
  }
  if (last < text.length) out.push(text.slice(last));
  return out;
}

export function makeI18n(lang: Lang, setLang: (l: Lang) => void): I18n {
  const fmt = new Intl.NumberFormat(lang);
  const plural = new Intl.PluralRules(lang);
  const dtf = new Intl.DateTimeFormat(lang, { dateStyle: "medium", timeStyle: "short" });
  const df = new Intl.DateTimeFormat(lang, { dateStyle: "medium" });
  const t = (key: Key, vars?: Vars) => {
    const raw = lookup(lang, key);
    return withMod(fill(typeof raw === "string" ? raw : raw.other, vars, fmt));
  };
  const tn = (key: Key, n: number, vars?: Vars) => {
    const raw = lookup(lang, key);
    // Portuguese (CLDR) counts 0 as "one" ("0 mod ligado"); players read zero as plural ("0 mods ligados").
    const form = plural.select(n) === "one" && n === 0 ? "other" : (plural.select(n) as keyof Plural);
    const text = typeof raw === "string" ? raw : (raw[form] ?? raw.other);
    return withMod(fill(text, { n, ...vars }, fmt));
  };
  return {
    lang,
    setLang,
    t,
    tn,
    rich: (key, vars, tags) => richText(t(key, vars), { ...DEFAULT_TAGS, ...tags }),
    number: (n) => fmt.format(n),
    dateTime: (when) => safeDate(dtf, when),
    date: (when) => safeDate(df, when),
  };
}

const I18nCtx = createContext<I18n>(makeI18n("en", () => {}));

export function I18nProvider({ children }: { children: ComponentChildren }) {
  const [lang, setLangState] = useState<Lang>(detectLanguage);
  const setLang = useCallback((l: Lang) => setLangState(l), []);
  useEffect(() => {
    document.documentElement.lang = lang;
  }, [lang]);
  const value = useMemo(() => makeI18n(lang, setLang), [lang, setLang]);
  return <I18nCtx.Provider value={value}>{children}</I18nCtx.Provider>;
}

export function useT(): I18n {
  return useContext(I18nCtx);
}
