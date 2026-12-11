// A mod's icon: the uploaded image when the registry has one, else the website's letter tile (two initials on a
// tile grid, `website/app/mod_media.py` `initials` and `tone`, styles in website/static/avenue-ui.css `.mod-icon*`).

import type { JSX } from "preact";
import { useState } from "preact/hooks";

import { cx } from "./ui";

/** `website/static/avenue-ui.css` `.mod-tone-0` … `.mod-tone-9`. */
const TONES = ["#5b3d1e", "#5f2e23", "#4b4a20", "#21504a", "#2c3d5c", "#4e2c4f", "#32502f", "#5d4035", "#3f3159", "#5c2636"];

/** `mod_media.initials`: the first letters of the first two words, or the first two letters of one word. */
export function modInitials(name: string): string {
  const words = (name || "")
    .split(/\s+/)
    .map((w) => [...w].filter((ch) => /[\p{L}\p{N}]/u.test(ch)).join(""))
    .filter(Boolean);
  if (!words.length) return "?";
  const letters = words.length > 1 ? [...words[0]][0] + [...words[1]][0] : [...words[0]].slice(0, 2).join("");
  return letters.toUpperCase();
}

/** `mod_media.tone`: value * 31 + code point over the letters, mod 10 (taken at every step, same result). */
export function modTone(letters: string): number {
  let v = 0;
  for (const ch of letters) v = (v * 31 + (ch.codePointAt(0) ?? 0)) % TONES.length;
  return v;
}

export function ModIcon({ name, url, size = 40, className }: { name: string; url?: string | null; size?: number; className?: string }) {
  const [broken, setBroken] = useState(false);
  const style = { "--s": `${size}px` } as JSX.CSSProperties;
  if (url && !broken) {
    return (
      <span className={cx("mod-icon", className)} style={style}>
        <img src={url} alt="" loading="lazy" draggable={false} onError={() => setBroken(true)} />
      </span>
    );
  }
  const letters = modInitials(name);
  return (
    <span className={cx("mod-icon mod-icon-fallback", className)} style={{ ...style, "--tone": TONES[modTone(letters)] } as JSX.CSSProperties} aria-hidden>
      <span className="mod-letters">{letters}</span>
    </span>
  );
}
