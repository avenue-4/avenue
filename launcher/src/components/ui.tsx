// Small shared controls: buttons, switches, segmented controls, sections, rows, toasts and confirms. The launcher's
// own look (index.css `.key`, `.panel`, `.input`); `@avenue/ui` lends the class joiner and the modal behaviour
// (Escape, focus kept inside and given back, the page behind held still).

import { cx, useModalLayer } from "@avenue/ui";
import { createContext } from "preact";
import type { ComponentChildren, JSX } from "preact";
import { useCallback, useContext, useEffect, useRef, useState } from "preact/hooks";

import { useT } from "../i18n";
import { Check, ChevronDown, Minus, Plus, Search, X } from "./lucide";

export { cx };

/** `brand` is the Play key; `primary` the main action of any other page or dialog (also yellow, smaller). */
type ButtonVariant = "brand" | "primary" | "secondary" | "ghost" | "danger";

type ButtonProps = Omit<JSX.ButtonHTMLAttributes<HTMLButtonElement>, "size" | "className"> & {
  variant?: ButtonVariant;
  size?: "sm" | "md" | "lg";
  className?: string;
};

export function Button({ variant = "secondary", size = "md", className, children, ...rest }: ButtonProps) {
  const face = {
    sm: "px-2.5 text-xs gap-1.5 [&_svg]:size-3.5",
    md: "px-3 text-[13px] gap-1.5 [&_svg]:size-4",
    lg: "px-7 text-[16px] gap-2.5 [&_svg]:size-[18px]",
  }[size];
  const box = { sm: "h-7 [--depth:2px]", md: "h-8", lg: "h-12 rounded-[5px] [--depth:5px]" }[size];
  if (variant === "ghost") {
    return (
      <button
        className={cx(
          "inline-flex shrink-0 items-center justify-center rounded-[4px] font-medium whitespace-nowrap text-ink-2 transition-colors hover:bg-raised-2 hover:text-ink disabled:pointer-events-none disabled:opacity-40",
          box,
          face,
          className,
        )}
        {...rest}
      >
        {children}
      </button>
    );
  }
  const v = { brand: "key-brand font-bold", primary: "key-brand font-semibold", secondary: "font-medium text-ink", danger: "key-danger font-medium" }[variant];
  return (
    <button className={cx("key whitespace-nowrap", v, box, className)} {...rest}>
      <span className={cx("key-face", face)}>{children}</span>
    </button>
  );
}

export function IconButton({ label, className, children, ...rest }: Omit<JSX.ButtonHTMLAttributes<HTMLButtonElement>, "className"> & { label: string; className?: string }) {
  return (
    <button
      aria-label={label}
      title={label}
      className={cx("inline-flex size-7 items-center justify-center rounded-md text-ink-3 transition-colors hover:bg-raised-2 hover:text-ink disabled:pointer-events-none disabled:opacity-30 [&_svg]:size-4", className)}
      {...rest}
    >
      {children}
    </button>
  );
}

export function Toggle({ checked, onChange, disabled, label }: { checked: boolean; onChange: (v: boolean) => void; disabled?: boolean; label?: string }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={cx(
        "relative inline-flex h-[18px] w-8 shrink-0 items-center rounded-full transition-colors duration-150 disabled:opacity-40",
        checked ? "bg-brand" : "bg-raised-3 shadow-[inset_0_1px_2px_0_rgb(0_0_0/0.5)] hover:bg-[#3b2b24]",
      )}
    >
      <span className={cx("absolute left-0.5 size-3.5 rounded-full shadow-[0_1px_2px_0_rgb(0_0_0/0.6)] transition-transform duration-150", checked ? "translate-x-3.5 bg-brand-ink" : "bg-ink-2")} />
    </button>
  );
}

/** A status word: `ok`, `warn` or `bad` text with an optional dot. Never a filled badge. */
export function Status({ tone, dot, children, title }: { tone: "ok" | "warn" | "bad" | "muted"; dot?: boolean; children: ComponentChildren; title?: string }) {
  const c = { ok: "text-ok", warn: "text-warn", bad: "text-bad", muted: "text-ink-3" }[tone];
  const d = { ok: "bg-ok", warn: "bg-warn", bad: "bg-bad", muted: "bg-ink-3" }[tone];
  return (
    <span title={title} className={cx("inline-flex items-center gap-1.5", c)}>
      {dot && <span className={cx("size-1.5 rounded-full", d)} />}
      {children}
    </span>
  );
}

/** A row of options. The chosen one is a flat orange plate (tint, hairline, orange text), like a chosen rail row; the
 *  others are plain text that lights up on hover. Never a raised key: one key per row of options is enough. */
export function Segmented<T extends string>({
  value,
  options,
  onChange,
  label,
  disabled,
}: {
  value: T;
  options: { value: T; label: ComponentChildren }[];
  onChange: (v: T) => void;
  label?: string;
  disabled?: boolean;
}) {
  return (
    <div role="radiogroup" aria-label={label} aria-disabled={disabled || undefined} className={cx("inline-flex items-center gap-0.5 rounded-md border border-line bg-black/20 p-0.5", disabled && "opacity-40")}>
      {options.map((o) => {
        const on = value === o.value;
        return (
          <button
            key={o.value}
            type="button"
            role="radio"
            aria-checked={on}
            disabled={disabled}
            onClick={() => onChange(o.value)}
            className={cx(
              "inline-flex h-[26px] items-center rounded-[4px] border px-3 text-xs whitespace-nowrap transition-colors duration-150",
              on ? "border-orange/45 bg-orange/[0.11] font-medium text-orange-hi" : "border-transparent text-ink-2 hover:bg-white/[0.05] hover:text-ink",
            )}
          >
            {o.label}
          </button>
        );
      })}
    </div>
  );
}

/** A dropdown in the launcher's own style (no native <select>): a raised key showing the value, and a panel of
 *  options with the chosen one checked. Arrow keys move, Enter picks, Escape closes. */
export function Select<T extends string>({
  value,
  options,
  onChange,
  disabled,
  className,
  prefix,
  ariaLabel,
  align = "left",
}: {
  value: T;
  options: { value: T; label: ComponentChildren }[];
  onChange: (v: T) => void;
  disabled?: boolean;
  className?: string;
  /** A muted word before the value ("Sort", "Mods for"). */
  prefix?: ComponentChildren;
  ariaLabel?: string;
  /** Which edge the panel lines up with. */
  align?: "left" | "right";
}) {
  const [open, setOpen] = useState(false);
  const [hi, setHi] = useState(0);
  const root = useRef<HTMLDivElement>(null);
  const current = options.find((o) => o.value === value);

  useEffect(() => {
    if (!open) return;
    setHi(Math.max(0, options.findIndex((o) => o.value === value)));
    const away = (e: MouseEvent) => root.current && !root.current.contains(e.target as Node) && setOpen(false);
    // Escape closes the open list first, before a dialog around it hears the key (window capture runs first).
    const esc = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopPropagation();
      setOpen(false);
    };
    window.addEventListener("mousedown", away);
    window.addEventListener("keydown", esc, true);
    return () => {
      window.removeEventListener("mousedown", away);
      window.removeEventListener("keydown", esc, true);
    };
  }, [open, options, value]);

  const pick = (v: T) => {
    onChange(v);
    setOpen(false);
  };

  const onKey = (e: JSX.TargetedKeyboardEvent<HTMLDivElement>) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      if (!open) return setOpen(true);
      setHi((h) => (h + (e.key === "ArrowDown" ? 1 : -1) + options.length) % options.length);
    } else if ((e.key === "Enter" || e.key === " ") && open) {
      e.preventDefault();
      pick(options[hi].value);
    }
  };

  return (
    <div ref={root} className={cx("relative", className)} onKeyDown={onKey}>
      <button
        type="button"
        disabled={disabled}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-label={ariaLabel}
        onClick={() => setOpen((o) => !o)}
        className="key flex h-8 w-full text-[13px] text-ink [--depth:2px]"
      >
        <span className="key-face gap-2 px-2.5 text-left">
          {prefix && <span className="shrink-0 text-ink-3">{prefix}</span>}
          <span className="flex min-w-0 flex-1 items-center gap-2 truncate">{current?.label ?? <ChooseLabel />}</span>
          <ChevronDown className={cx("size-3.5 shrink-0 text-ink-3 transition-transform duration-150", open && "rotate-180 text-orange")} />
        </span>
      </button>
      {open && (
        <div
          role="listbox"
          className={cx(
            "absolute top-[calc(100%+6px)] z-[95] max-h-72 min-w-full animate-fade-in overflow-y-auto",
            align === "right" ? "right-0" : "left-0",
            "rounded-md border border-line-2 bg-raised-2 p-1 shadow-[0_16px_36px_-10px_rgb(0_0_0/0.9)]",
          )}
        >
          {options.map((o, i) => {
            const on = o.value === value;
            return (
              <button
                key={o.value}
                type="button"
                role="option"
                aria-selected={on}
                onMouseEnter={() => setHi(i)}
                onClick={() => pick(o.value)}
                className={cx(
                  "relative flex h-8 w-full items-center gap-2 rounded-[5px] pr-3 pl-2 text-left text-[13px] whitespace-nowrap",
                  i === hi ? "bg-raised-3 text-ink" : "text-ink-2",
                  on && "text-orange-hi",
                )}
              >
                <Check className={cx("size-3.5 shrink-0", on ? "text-orange" : "opacity-0")} />
                {o.label}
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}

/** A small menu behind an icon key (⋯): a few actions on one thing, a dangerous one in red. */
export function ActionMenu({
  label,
  icon,
  items,
}: {
  label: string;
  icon: ComponentChildren;
  items: { label: string; icon?: ComponentChildren; onClick: () => void; danger?: boolean; disabled?: boolean; hint?: string }[];
}) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const away = (e: MouseEvent) => root.current && !root.current.contains(e.target as Node) && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    window.addEventListener("mousedown", away);
    window.addEventListener("keydown", esc);
    return () => {
      window.removeEventListener("mousedown", away);
      window.removeEventListener("keydown", esc);
    };
  }, [open]);
  return (
    <div ref={root} className="relative">
      <IconButton label={label} aria-haspopup="menu" aria-expanded={open} onClick={() => setOpen((o) => !o)} className={cx(open && "bg-raised-2 text-ink")}>
        {icon}
      </IconButton>
      {open && (
        <div
          role="menu"
          aria-label={label}
          className="absolute top-[calc(100%+4px)] right-0 z-[95] min-w-[168px] animate-fade-in rounded-md border border-line-2 bg-raised-2 p-1 shadow-[0_16px_36px_-10px_rgb(0_0_0/0.9)]"
        >
          {items.map((it) => (
            <button
              key={it.label}
              type="button"
              role="menuitem"
              disabled={it.disabled}
              title={it.hint}
              onClick={() => {
                setOpen(false);
                it.onClick();
              }}
              className={cx(
                "flex h-8 w-full items-center gap-2 rounded-[4px] px-2.5 text-left text-[13px] whitespace-nowrap transition-colors disabled:cursor-not-allowed disabled:opacity-40 [&_svg]:size-3.5",
                // A disabled item keeps its pointer events, so its `hint` (why it is off) shows on hover; only the
                // hover colour is held back.
                it.danger ? "text-bad enabled:hover:bg-bad/10" : "text-ink-2 enabled:hover:bg-raised-3 enabled:hover:text-ink",
              )}
            >
              {it.icon}
              {it.label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

/** A number between `min` and `max`: a sunken field with the value centred, between a − key and a + key (the only
 *  steppers: no native spin buttons). Typing a number in range changes the value at once; anything else is put back
 *  in range when the field is left or Enter is pressed. Arrow Up and Down step too (Shift steps ten at a time). */
export function Stepper({
  value,
  min,
  max,
  step = 1,
  onChange,
  disabled,
  label,
}: {
  value: number;
  min: number;
  max: number;
  step?: number;
  onChange: (v: number) => void;
  disabled?: boolean;
  label?: string;
}) {
  const { t, number } = useT();
  const [draft, setDraft] = useState<string | null>(null);
  const decimals = (String(step).split(".")[1] ?? "").length;
  const clamp = (v: number) => Math.min(max, Math.max(min, decimals ? v : Math.round(v)));
  /** A step lands on the step's own decimals (0.1 + 0.2 shows 0.3). */
  const fit = (v: number) => clamp(Number(v.toFixed(decimals)));
  const by = (k: number) => {
    setDraft(null);
    onChange(fit(value + k * step));
  };
  /** The draft as a number, if it is one (a comma is read as the decimal point too). */
  const parse = (s: string) => (s.trim() === "" ? NaN : Number(s.trim().replace(",", ".")));
  const commit = () => {
    if (draft === null) return;
    const n = parse(draft);
    setDraft(null);
    if (Number.isFinite(n) && clamp(n) !== value) onChange(clamp(n));
  };
  const key = "key size-7 [--depth:2px] text-ink-2 hover:text-ink [&_svg]:size-3.5";
  return (
    <div className="inline-flex shrink-0 items-start gap-1.5">
      <button type="button" className={key} disabled={disabled || value <= min} onClick={() => by(-1)} aria-label={t("ui.decrease")} tabIndex={-1}>
        <span className="key-face">
          <Minus />
        </span>
      </button>
      <input
        className="input h-7 w-14 px-1 text-center font-mono text-xs tabular-nums disabled:opacity-40"
        role="spinbutton"
        aria-label={label}
        aria-valuemin={min}
        aria-valuemax={max}
        aria-valuenow={value}
        title={t("modsettings.range", { min: number(min), max: number(max) })}
        value={draft ?? String(value)}
        disabled={disabled}
        inputMode={decimals ? "decimal" : "numeric"}
        spellcheck={false}
        onInput={(e) => {
          const s = e.currentTarget.value;
          setDraft(s);
          const n = parse(s);
          if (Number.isFinite(n) && clamp(n) === n) onChange(n);
        }}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === "ArrowUp" || e.key === "ArrowDown") {
            e.preventDefault();
            by((e.key === "ArrowUp" ? 1 : -1) * (e.shiftKey ? 10 : 1));
          } else if (e.key === "Enter") commit();
          else if (e.key === "Escape" && draft !== null) {
            e.stopPropagation();
            setDraft(null);
          }
        }}
      />
      <button type="button" className={key} disabled={disabled || value >= max} onClick={() => by(1)} aria-label={t("ui.increase")} tabIndex={-1}>
        <span className="key-face">
          <Plus />
        </span>
      </button>
    </div>
  );
}

/** A file path on one line that keeps its end: when it does not fit, the middle gives way ("/Users/you/Libr…/settings/
 *  autosave.toml"), never the file name. The whole path is the tooltip and can be selected. */
export function MiddlePath({ path, className }: { path: string; className?: string }) {
  const cut = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  const before = cut > 0 ? Math.max(path.lastIndexOf("/", cut - 1), path.lastIndexOf("\\", cut - 1)) : -1;
  const at = before > 0 ? before : cut > 0 ? cut : 0;
  return (
    <div className={cx("flex min-w-0 font-mono whitespace-nowrap", className)} title={path} data-selectable>
      <span className="min-w-0 truncate">{path.slice(0, at)}</span>
      <span className="max-w-full shrink-0 truncate">{path.slice(at)}</span>
    </div>
  );
}

/** A titled group of a page: a panel with a heading, an optional one-line description and its content. */
export function Section({
  title,
  description,
  actions,
  children,
  className,
}: {
  title: ComponentChildren;
  description?: ComponentChildren;
  actions?: ComponentChildren;
  children: ComponentChildren;
  className?: string;
}) {
  return (
    <section className={cx("panel px-5 pt-4 pb-2", className)}>
      <header className="mb-1 flex items-start justify-between gap-4 pb-2">
        <div className="min-w-0">
          <h2 className="text-[14px] font-semibold text-ink">{title}</h2>
          {description && <p className="mt-0.5 text-xs text-ink-3">{description}</p>}
        </div>
        {actions && <div className="flex shrink-0 items-center gap-2">{actions}</div>}
      </header>
      {children}
    </section>
  );
}

/** A setting: label and plain-language hint on the left, the control on the right. `flag` is the engine switch or
 *  variable it sets, shown as a small tag so the hint can stay readable. */
export function Row({ label, hint, flag, children }: { label: ComponentChildren; hint?: ComponentChildren; flag?: string; children: ComponentChildren }) {
  return (
    <div className="flex min-h-14 items-center justify-between gap-6 border-b border-line py-3 last:border-0">
      <div className="min-w-0">
        <div className="flex items-center gap-2 text-[13px] text-ink">
          {label}
          {flag && (
            <code className="rounded-[3px] bg-white/[0.05] px-1.5 py-px font-mono text-[10.5px] text-ink-3" data-selectable>
              {flag}
            </code>
          )}
        </div>
        {hint && <div className="mt-0.5 text-xs text-ink-3">{hint}</div>}
      </div>
      <div className="flex shrink-0 items-center gap-2">{children}</div>
    </div>
  );
}

/** A page's title block, like the website's: large title, one line under it, actions on the right, and a hairline
 *  that closes it off. The city band behind it is drawn by the shell. */
export function PageHeader({ title, subtitle, actions }: { title: string; subtitle?: ComponentChildren; actions?: ComponentChildren }) {
  return (
    <div className="mb-7 flex items-end justify-between gap-6 border-b border-line pb-6">
      <div className="min-w-0">
        <h1 className="text-[28px] leading-tight font-bold tracking-[-0.01em] text-ink">{title}</h1>
        {subtitle && <p className="mt-1.5 max-w-[560px] text-[13.5px] leading-relaxed text-ink-2">{subtitle}</p>}
      </div>
      {actions && <div className="flex items-center gap-2 pb-1">{actions}</div>}
    </div>
  );
}

export function EmptyState({ title, children }: { title: string; children?: ComponentChildren }) {
  return (
    <div className="rounded-md border border-dashed border-line-2 px-6 py-12 text-center">
      <div className="text-[13px] font-medium text-ink">{title}</div>
      {children && <div className="mx-auto mt-1 max-w-md text-xs text-ink-3">{children}</div>}
    </div>
  );
}

function ChooseLabel() {
  return <>{useT().t("ui.choose")}</>;
}

/** A filter column like the website's /mods sidebar: titled groups of rows with a count on the right. Hover shows
 *  a plate; the chosen row is an orange plate, its count in orange. */
type RailItem<T extends string> = { value: T; label: ComponentChildren; count?: number; tone?: "warn" };
type RailGroup = { title: string; value: string; onChange: (v: string) => void; items: RailItem<string>[] };
export const railGroup = <T extends string>(g: { title: string; value: T; onChange: (v: T) => void; items: RailItem<T>[] }) => g as unknown as RailGroup;

export function FilterRail({ groups, children }: { groups: RailGroup[]; children?: ComponentChildren }) {
  return (
    <nav className="panel flex w-[200px] shrink-0 flex-col gap-5 self-start px-2 pt-4 pb-2">
      {groups.map((g) => (
        <div key={g.title}>
          <div className="mb-1.5 px-3 text-[11px] font-medium text-ink-3">{g.title}</div>
          <div className="flex flex-col gap-0.5">
            {g.items.map((it) => {
              const on = it.value === g.value;
              return (
                <button
                  key={it.value}
                  type="button"
                  aria-pressed={on}
                  onClick={() => g.onChange(it.value)}
                  className={cx(
                    "group relative flex h-8 items-center gap-2 rounded-[4px] px-3 text-left text-[13px] transition-[background-color,color,box-shadow,transform] duration-200 ease-out",
                    on ? "bg-orange/[0.11] font-medium text-orange-hi" : "text-ink-2 hover:bg-white/[0.04] hover:text-ink",
                  )}
                >
                  <span className="min-w-0 flex-1 truncate">{it.label}</span>
                  {it.count !== undefined && (
                    <span className={cx("text-xs tabular-nums", on ? "text-orange-hi" : it.tone === "warn" && it.count > 0 ? "text-warn" : "text-ink-3")}>{it.count}</span>
                  )}
                </button>
              );
            })}
          </div>
        </div>
      ))}
      {children}
    </nav>
  );
}

/** Search input; registers itself as the page's search (focused by ⌘K / ⌘F). */
export function SearchInput({ value, onChange, placeholder, className }: { value: string; onChange: (v: string) => void; placeholder: string; className?: string }) {
  return (
    <div className={cx("relative", className)}>
      <Search className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-ink-3" />
      <input
        data-search
        className="input h-9 w-full min-w-64 pl-8"
        placeholder={placeholder}
        value={value}
        onInput={(e) => onChange(e.currentTarget.value)}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            onChange("");
            e.currentTarget.blur();
          }
        }}
        spellcheck={false}
      />
    </div>
  );
}

// --- Toasts -----------------------------------------------------------------------------------------------

export type ToastTone = "ok" | "bad" | "warn" | "info";
/** Shows a toast: `toast("ok", "Settings saved", "ModSettings/autosave.toml")`. */
export type ShowToast = (tone: ToastTone, title: string, body?: string) => void;

interface ToastItem {
  id: number;
  tone: ToastTone;
  title: string;
  body?: string;
}

const ToastCtx = createContext<ShowToast>(() => {});
export const useToast = () => useContext(ToastCtx);

export function ToastProvider({ children }: { children: ComponentChildren }) {
  const [items, setItems] = useState<ToastItem[]>([]);
  const dismiss = useT().t("ui.dismiss");
  const next = useRef(1);
  const push = useCallback<ShowToast>((tone, title, body) => {
    const id = next.current++;
    setItems((xs) => [...xs.slice(-3), { id, tone, title, body }]);
    setTimeout(() => setItems((xs) => xs.filter((x) => x.id !== id)), tone === "bad" ? 7000 : 3800);
  }, []);
  const dot = { ok: "bg-ok", bad: "bg-bad", warn: "bg-warn", info: "bg-ink-3" };
  return (
    <ToastCtx.Provider value={push}>
      {children}
      <div className="pointer-events-none fixed right-4 bottom-4 z-[100] flex w-[340px] flex-col gap-2" aria-live="polite">
        {items.map((t) => (
          <div key={t.id} role={t.tone === "bad" ? "alert" : "status"} className="pointer-events-auto flex animate-fade-in gap-2.5 rounded-md border border-line-2 bg-raised-2 px-3 py-2.5">
            <span className={cx("mt-[6px] size-1.5 shrink-0 rounded-full", dot[t.tone])} />
            <div className="min-w-0 flex-1">
              <div className="text-[13px] text-ink">{t.title}</div>
              {/* Wrapped, never cut: an error, a path or a list of mods stays readable, its line breaks kept. */}
              {t.body && (
                <div className="mt-0.5 text-xs whitespace-pre-line [overflow-wrap:anywhere] text-ink-3" data-selectable>
                  {t.body}
                </div>
              )}
            </div>
            <button className="self-start text-ink-3 hover:text-ink" onClick={() => setItems((xs) => xs.filter((x) => x.id !== t.id))} aria-label={dismiss}>
              <X className="size-3.5" />
            </button>
          </div>
        ))}
      </div>
    </ToastCtx.Provider>
  );
}

// --- Dialogs ----------------------------------------------------------------------------------------------

/** A modal layer: the dimmed backdrop (a press on it closes) and the panel. Escape closes, Tab stays inside, focus
 *  goes to the `[data-autofocus]` control (else the first one) and returns where it was, and the page behind does
 *  not scroll. Renders nothing while closed. */
export function Dialog({
  open,
  onClose,
  label,
  labelledBy,
  alert,
  className,
  backdropClassName,
  children,
  ...rest
}: {
  open: boolean;
  onClose: () => void;
  label?: string;
  labelledBy?: string;
  alert?: boolean;
  className?: string;
  backdropClassName?: string;
  children: ComponentChildren;
} & Record<`data-${string}`, string | boolean | undefined>) {
  const panel = useRef<HTMLDivElement>(null);
  useModalLayer(panel, open, onClose);
  if (!open) return null;
  return (
    <div className={cx("fixed inset-0 z-[90] flex animate-fade-in items-center justify-center bg-black/55", backdropClassName)} onMouseDown={onClose}>
      <div
        ref={panel}
        tabIndex={-1}
        className={cx("outline-none", className)}
        onMouseDown={(e) => e.stopPropagation()}
        role={alert ? "alertdialog" : "dialog"}
        aria-modal="true"
        aria-label={label}
        aria-labelledby={labelledBy}
        {...rest}
      >
        {children}
      </div>
    </div>
  );
}

export function ConfirmDialog({
  open,
  title,
  body,
  confirm,
  danger,
  caution,
  wide,
  onClose,
  onConfirm,
}: {
  open: boolean;
  title: string;
  body: ComponentChildren;
  confirm: string;
  danger?: boolean;
  /** Something the player should think twice about: Cancel gets the focus. */
  caution?: boolean;
  wide?: boolean;
  onClose: () => void;
  onConfirm: () => void;
}) {
  const { t } = useT();
  return (
    <Dialog open={open} onClose={onClose} alert label={title} className={cx("flex max-h-[85vh] flex-col rounded-md border border-line-2 bg-raised p-5", wide ? "w-[500px]" : "w-[420px]")}>
      <h3 className="text-[15px] font-semibold text-ink">{title}</h3>
      <div className="mt-2 min-h-0 overflow-y-auto text-[13px] leading-relaxed text-ink-2">{body}</div>
      <div className="mt-5 flex justify-end gap-2">
        <Button variant="ghost" data-autofocus={caution ? "" : undefined} onClick={onClose}>
          {t("common.cancel")}
        </Button>
        <Button variant={danger ? "danger" : "primary"} data-autofocus={caution ? undefined : ""} onClick={() => (onConfirm(), onClose())}>
          {confirm}
        </Button>
      </div>
    </Dialog>
  );
}
