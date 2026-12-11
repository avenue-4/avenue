// The Avenue brand: the official artwork in public/brand/ (the "AVENUE 4 / RUST EDITION" wordmark and the "AV4" emblem).

import { cx } from "./ui";

export const BRAND = { wordmark: "/brand/avenue4-wordmark.png", emblem: "/brand/av4-icon.png" } as const;

/** The `AV4` emblem (512×512 artwork, the mark centred on a transparent square). */
export function AvenueEmblem({ size = 24, className }: { size?: number; className?: string }) {
  return <img src={BRAND.emblem} alt="Avenue" draggable={false} className={cx("shrink-0 object-contain", className)} style={{ width: size, height: size }} />;
}

/** The `AVENUE 4` wordmark with its `RUST EDITION` line (1200×293 artwork, ~4.1:1), the only wordmark in use. The artwork has a black outline; on a textured
 *  background (the tile grid) `halo` adds a soft dark shadow around it, so the outline fades into the page
 *  instead of ending in a hard black cut. */
export function AvenueWordmark({ height = 48, halo = false, className }: { height?: number; halo?: boolean; className?: string }) {
  return (
    <img
      src={BRAND.wordmark}
      alt="Avenue"
      draggable={false}
      className={cx("w-auto select-none", className)}
      style={{
        height,
        filter: halo
          ? `drop-shadow(0 0 ${height * 0.06}px rgb(0 0 0 / 0.9)) drop-shadow(0 0 ${height * 0.18}px rgb(18 12 10 / 0.95)) drop-shadow(0 ${height * 0.08}px ${height * 0.3}px rgb(0 0 0 / 0.6))`
          : undefined,
      }}
    />
  );
}
