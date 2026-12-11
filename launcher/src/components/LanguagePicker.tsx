// The language choice: the first-open screen (LanguagePicker), shown before anything else until the config has a
// `language`, and the rail's switcher (LanguageSwitcher). Both list the six languages by flag and own name.

import { useEffect, useRef, useState } from "preact/hooks";
import { Check, ChevronUp } from "./lucide";

import { LANGUAGES, detectLanguage, useT, type Lang } from "../i18n";
import { AvenueWordmark } from "./AvenueLogo";
import { Flag } from "./Flag";
import { Button, cx } from "./ui";

/** A radio list: arrows move and select (the page switches language as you go, so you can read it), Enter or the
 *  Continue key confirms. The computer's language is preselected and marked. */
export function LanguagePicker({ onChoose }: { onChoose: (lang: Lang) => void }) {
  const { t, lang, setLang } = useT();
  const detected = useRef(detectLanguage()).current;
  const [picked, setPicked] = useState<Lang>(detected);
  const rows = useRef<(HTMLButtonElement | null)[]>([]);

  useEffect(() => {
    setLang(picked);
  }, [picked, setLang]);

  useEffect(() => {
    rows.current[LANGUAGES.findIndex((l) => l.code === detected)]?.focus();
  }, [detected]);

  const move = (step: number) => {
    const at = LANGUAGES.findIndex((l) => l.code === picked);
    const next = (at + step + LANGUAGES.length) % LANGUAGES.length;
    setPicked(LANGUAGES[next].code);
    rows.current[next]?.focus();
  };

  return (
    <div className="flex h-full items-center justify-center p-8" data-tauri-drag-region>
      <div className="grid-band" />
      <div className="relative flex w-[400px] animate-fade-in flex-col" lang={lang}>
        <AvenueWordmark height={40} className="mb-7 self-center" />
        <h1 className="text-center text-[17px] font-semibold text-ink">{t("lang.pick_title")}</h1>
        <p className="mt-1.5 text-center text-[13px] text-ink-3">{t("lang.pick_lede")}</p>
        <div
          role="radiogroup"
          aria-label={t("lang.label")}
          className="panel mt-6 flex flex-col p-1.5"
          onKeyDown={(e) => {
            if (e.key === "ArrowDown" || e.key === "ArrowRight") (e.preventDefault(), move(1));
            else if (e.key === "ArrowUp" || e.key === "ArrowLeft") (e.preventDefault(), move(-1));
            else if (e.key === "Enter") (e.preventDefault(), onChoose(picked));
          }}
        >
          {LANGUAGES.map((l, i) => {
            const on = l.code === picked;
            return (
              <button
                key={l.code}
                ref={(el) => {
                  rows.current[i] = el;
                }}
                role="radio"
                aria-checked={on}
                tabIndex={on ? 0 : -1}
                lang={l.code}
                onClick={() => setPicked(l.code)}
                onDblClick={() => onChoose(l.code)}
                className={cx(
                  "flex h-11 items-center gap-3 rounded-[5px] px-3 text-left text-[14px] transition-[background-color,color,box-shadow] duration-150 ease-out focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-ink-3",
                  on ? "bg-raised-2 text-ink shadow-[inset_0_1px_0_rgb(255_228_214/0.06),0_1px_0_#080504,0_3px_8px_-4px_rgb(0_0_0/0.8)]" : "text-ink-2 hover:bg-white/[0.035] hover:text-ink",
                )}
              >
                <Flag code={l.flag} width={22} />
                <span className={cx("flex-1", on && "font-medium")}>{l.name}</span>
                {l.code === detected && <span className="text-[11px] text-ink-3">{t("lang.detected")}</span>}
                <Check className={cx("size-4 text-orange-hi", !on && "invisible")} />
              </button>
            );
          })}
        </div>
        <Button variant="primary" className="mt-6 h-10 min-w-[160px] self-center text-[14px]" onClick={() => onChoose(picked)}>
          {t("common.continue")}
        </Button>
        <p className="mt-4 text-center text-xs text-ink-3">{t("lang.pick_later")}</p>
      </div>
    </div>
  );
}

/** The rail's language key: the current flag; the menu opens upwards. Esc closes and returns focus, arrows move,
 *  a click outside closes. */
export function LanguageSwitcher({ onChoose }: { onChoose: (lang: Lang) => void }) {
  const { t, lang } = useT();
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const keyRef = useRef<HTMLButtonElement>(null);
  const items = useRef<(HTMLButtonElement | null)[]>([]);
  const current = LANGUAGES.find((l) => l.code === lang) ?? LANGUAGES[0];

  useEffect(() => {
    if (!open) return;
    items.current[LANGUAGES.findIndex((l) => l.code === lang)]?.focus();
    const away = (e: MouseEvent) => !box.current?.contains(e.target as Node) && setOpen(false);
    window.addEventListener("mousedown", away);
    return () => window.removeEventListener("mousedown", away);
  }, [open, lang]);

  const close = (refocus: boolean) => {
    setOpen(false);
    if (refocus) keyRef.current?.focus();
  };

  return (
    <div ref={box} className="relative">
      <button
        ref={keyRef}
        onClick={() => setOpen((o) => !o)}
        onKeyDown={(e) => {
          if (e.key === "ArrowUp" || e.key === "ArrowDown") (e.preventDefault(), setOpen(true));
        }}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={`${t("lang.label")}: ${current.name}`}
        title={`${t("lang.label")}: ${current.name}`}
        className={cx(
          "flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left text-xs text-ink-3 transition-colors hover:bg-raised hover:text-ink-2",
          open && "bg-raised text-ink-2",
        )}
      >
        <Flag code={current.flag} width={16} />
        <span className="flex-1 truncate" lang={current.code}>
          {current.name}
        </span>
        <ChevronUp className={cx("size-3.5 transition-transform duration-150", !open && "rotate-180")} />
      </button>
      {open && (
        <div
          role="menu"
          aria-label={t("lang.label")}
          className="absolute bottom-[calc(100%+6px)] left-0 z-50 flex w-full min-w-[200px] animate-fade-in flex-col gap-px rounded-md border border-line bg-raised p-1.5 shadow-[0_24px_48px_-16px_rgb(0_0_0/0.85)]"
          onKeyDown={(e) => {
            const at = items.current.indexOf(document.activeElement as HTMLButtonElement);
            const go = (i: number) => items.current[(i + LANGUAGES.length) % LANGUAGES.length]?.focus();
            if (e.key === "ArrowDown") (e.preventDefault(), go(at + 1));
            else if (e.key === "ArrowUp") (e.preventDefault(), go(at - 1));
            else if (e.key === "Home") (e.preventDefault(), go(0));
            else if (e.key === "End") (e.preventDefault(), go(LANGUAGES.length - 1));
            else if (e.key === "Escape") (e.preventDefault(), e.stopPropagation(), close(true));
            else if (e.key === "Tab") close(false);
          }}
        >
          {LANGUAGES.map((l, i) => {
            const on = l.code === lang;
            return (
              <button
                key={l.code}
                ref={(el) => {
                  items.current[i] = el;
                }}
                role="menuitemradio"
                aria-checked={on}
                lang={l.code}
                onClick={() => {
                  if (!on) onChoose(l.code);
                  close(true);
                }}
                className={cx(
                  "flex h-8 items-center gap-2.5 rounded-[4px] px-2.5 text-left text-[13px] outline-none transition-colors hover:bg-[#36271f] hover:text-ink focus-visible:bg-[#36271f] focus-visible:text-ink",
                  on ? "font-medium text-ink" : "text-ink-2",
                )}
              >
                <Flag code={l.flag} width={18} />
                <span className="flex-1 whitespace-nowrap">{l.name}</span>
                <Check className={cx("size-3.5 text-orange-hi", !on && "invisible")} />
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}
