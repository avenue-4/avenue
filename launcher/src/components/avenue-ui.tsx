// The website's UI macros (its templates' _macros.html) as Preact components: the same markup and classes, styled
// by avenue-ui.css. Discover is built from these, so it matches the site's /mods.

import type { ComponentChildren, JSX, RefObject } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";

import { ICONS, SEAL, TYPE_ICONS } from "./avenue-icons";

/** `ui.icon(name, size, cls)`. */
export function Ico({ name, size = 16, className }: { name: string; size?: number; className?: string }) {
  return (
    <svg
      className={`ico${className ? ` ${className}` : ""}`}
      viewBox="0 0 24 24"
      width={size}
      height={size}
      fill="none"
      stroke="currentColor"
      stroke-width={1.75}
      stroke-linecap="round"
      stroke-linejoin="round"
      aria-hidden="true"
      dangerouslySetInnerHTML={{ __html: ICONS[name] ?? ICONS.cube }}
    />
  );
}

/** `ui.type_icon(type, size)`. */
export const TypeIco = ({ type, size = 14 }: { type: string; size?: number }) => <Ico name={TYPE_ICONS[type] ?? "puzzle"} size={size} />;

/** `ui.seal(label, size)`: the 12-lobed yellow seal on its red extrusion. */
export function Seal({ label, size = 15 }: { label: string; size?: number }) {
  return (
    <svg className="seal" viewBox="0 0 24 25" width={size} height={Math.round((size * 25) / 24)} role="img" aria-label={label}>
      <title>{label}</title>
      <path d={SEAL} transform="translate(0 1)" fill="#c42a15" />
      <path d={SEAL} fill="#ffc21f" />
      <path d="M7.6 12.4l3.1 3.1 5.8-6.1" fill="none" stroke="#200700" stroke-width={2.5} stroke-linecap="round" stroke-linejoin="round" />
    </svg>
  );
}

/** `ui.avatar(user, "sm")`: the picture, or the plain person glyph. */
export function Avatar({ url }: { url: string | null }) {
  const [broken, setBroken] = useState(false);
  if (url && !broken) return <img className="avatar avatar-sm" src={url} alt="" width={26} height={26} decoding="async" onError={() => setBroken(true)} />;
  return (
    <span className="avatar avatar-sm avatar-none" aria-hidden="true">
      <svg viewBox="0 0 24 24" fill="currentColor">
        <circle cx="12" cy="8.6" r="4.1" />
        <path d="M4.2 20.6c.7-4.3 3.9-7 7.8-7s7.1 2.7 7.8 7z" />
      </svg>
    </span>
  );
}

/** `ui.status_pill(status)`: one coloured word; verified carries the seal. */
export function StatusPill({ status, labels }: { status: string; labels: { verified: [string, string]; blocked: [string, string]; unverified: [string, string] } }) {
  if (status === "verified")
    return (
      <span className="status is-verified" title={labels.verified[1]}>
        <Seal label={labels.verified[1]} />
        {labels.verified[0]}
      </span>
    );
  const [word, title] = status === "blocked" ? labels.blocked : labels.unverified;
  return (
    <span className={`status is-${status === "blocked" ? "blocked" : "unverified"}`} title={title}>
      {word}
    </span>
  );
}

/** `ui.mod_tags(m, n)`: the first `n` tags and how many more. */
export function ModTags({ tags, n, more }: { tags: string[]; n: number; more: (k: number) => string }) {
  if (!tags.length) return null;
  return (
    <span className="mod-tags">
      {tags.slice(0, n).map((tag) => (
        <span key={tag} className="tag">
          {tag}
        </span>
      ))}
      {tags.length > n && (
        <span className="tag tag-more" title={more(tags.length - n)}>
          +{tags.length - n}
        </span>
      )}
    </span>
  );
}

/** `ui.pager(b, pages)`: "‹ 2 of 5 ›". */
export function Pager({ page, pages, label, onPage }: { page: number; pages: number; label: { at: string; prev: string; next: string; nav: string }; onPage: (p: number) => void }) {
  const key = (to: number, ok: boolean, name: "prev" | "next") =>
    ok ? (
      <button type="button" className="btn btn-sm pager-key" aria-label={label[name]} title={label[name]} onClick={() => onPage(to)}>
        <span className="btn-face">
          <Ico name={name === "prev" ? "chevron-left" : "chevron-right"} />
        </span>
      </button>
    ) : (
      <span className="btn btn-sm pager-key" aria-disabled="true" aria-label={label[name]}>
        <span className="btn-face">
          <Ico name={name === "prev" ? "chevron-left" : "chevron-right"} />
        </span>
      </span>
    );
  return (
    <nav className="mod-pager" aria-label={label.nav}>
      {key(page - 1, page > 1, "prev")}
      <span className="pager-at" aria-current="page">
        {label.at}
      </span>
      {key(page + 1, page < pages, "next")}
    </nav>
  );
}

/** `ui.menu(label, current, items, ico)`: a toolbar key with the label and the current choice over a panel of
 *  choices. The same keys as the site's app.js: arrows move, Home/End jump, Esc closes and refocuses the key, a
 *  click outside or Tab away closes, and opening one menu closes the others. */
export function Menu<T extends string | number>({
  label,
  current,
  items,
  ico,
  onPick,
}: {
  label: string;
  current: ComponentChildren;
  items: { value: T; text: string; chosen: boolean }[];
  ico?: string;
  onPick: (v: T) => void;
}) {
  const ref = useRef<HTMLDetailsElement>(null);
  const [open, setOpen] = useState(false);
  const itemEls = () => [...(ref.current?.querySelectorAll<HTMLElement>('[role="menuitemradio"]') ?? [])];
  const close = (refocus: boolean) => {
    if (!ref.current?.open) return;
    ref.current.open = false;
    if (refocus) ref.current.querySelector("summary")?.focus();
  };

  useEffect(() => {
    if (!open) return;
    document.querySelectorAll<HTMLDetailsElement>("details[data-menu][open]").forEach((d) => d !== ref.current && (d.open = false));
    const els = itemEls();
    (els.find((el) => el.getAttribute("aria-checked") === "true") ?? els[0])?.focus();
    const outside = (e: MouseEvent) => !ref.current?.contains(e.target as Node) && close(false);
    document.addEventListener("click", outside);
    return () => document.removeEventListener("click", outside);
  }, [open]);

  const onKey = (e: JSX.TargetedKeyboardEvent<HTMLDetailsElement>) => {
    const els = itemEls();
    const at = els.indexOf(document.activeElement as HTMLElement);
    if (e.key === "Escape") {
      e.preventDefault();
      close(true);
    } else if (at < 0) {
      if ((e.key === "ArrowDown" || e.key === "ArrowUp") && ref.current) {
        e.preventDefault();
        ref.current.open = true;
      }
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      els[(at + 1) % els.length].focus();
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      els[(at - 1 + els.length) % els.length].focus();
    } else if (e.key === "Home") {
      e.preventDefault();
      els[0].focus();
    } else if (e.key === "End") {
      e.preventDefault();
      els[els.length - 1].focus();
    } else if (e.key === "Tab") close(false);
  };

  return (
    <details
      ref={ref}
      className="menu-dd"
      data-menu
      onToggle={(e: JSX.TargetedEvent<HTMLDetailsElement>) => setOpen(e.currentTarget.open)}
      onKeyDown={onKey}
      onFocusOut={(e: JSX.TargetedFocusEvent<HTMLDetailsElement>) => e.relatedTarget && !ref.current?.contains(e.relatedTarget as Node) && close(false)}
    >
      <summary className="btn btn-sm menu-key" aria-label={`${label}: ${typeof current === "string" || typeof current === "number" ? current : ""}`} aria-haspopup="menu" aria-expanded={open}>
        <span className="btn-face">
          {ico && <Ico name={ico} size={15} />}
          <span className="menu-key-label">{label}</span>
          <span className="menu-key-value">{current}</span>
          <Ico name="chevron-down" size={14} className="menu-chev" />
        </span>
      </summary>
      <div className="menu-panel" role="menu" aria-label={label}>
        {items.map((it) => (
          <button
            key={String(it.value)}
            type="button"
            role="menuitemradio"
            aria-checked={it.chosen ? "true" : "false"}
            onClick={() => {
              onPick(it.value);
              close(true);
            }}
          >
            <span>{it.text}</span>
            <Ico name="check" size={15} className="menu-check" />
          </button>
        ))}
      </div>
    </details>
  );
}

/** The site's sticky search head (app.js): `is-stuck` while it sits under the top, found with a probe just above
 *  it. `root` is the scrolling element (the window's <main> in the launcher); `top` the px it sticks at. */
export function useStuck(head: RefObject<HTMLElement | null>, top: number) {
  useEffect(() => {
    const el = head.current;
    if (!el?.parentNode) return;
    const probe = document.createElement("div");
    probe.setAttribute("aria-hidden", "true");
    el.parentNode.insertBefore(probe, el);
    let root: HTMLElement | null = el.parentElement;
    while (root && !/(auto|scroll)/.test(getComputedStyle(root).overflowY)) root = root.parentElement;
    const io = new IntersectionObserver(([entry]) => el.classList.toggle("is-stuck", !entry.isIntersecting), {
      root,
      rootMargin: `-${top + 1}px 0px 0px 0px`,
    });
    io.observe(probe);
    return () => {
      io.disconnect();
      probe.remove();
    };
  }, [head, top]);
}
