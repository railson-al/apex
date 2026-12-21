import type { CSSProperties } from "react";

/** The window may be zoomed: the root's on-screen size over its layout size. Pointer coordinates need dividing by it. */
export function rootScale(root: HTMLElement): number {
  const z = root.getBoundingClientRect();
  return z.width / (root.offsetWidth || z.width || 1) || 1;
}

type Options = {
  /** Wanted width in px, shrunk to fit the window. */
  width: number;
  /** A guess of the popover's height: enough to decide whether it opens below or above the anchor. */
  height: number;
  /** Where to open when there is no anchor (yet). */
  fallback?: CSSProperties;
};

/**
 * Position of a popover rendered inside `root`, beside `anchor`: below it, or above when
 * there is no room below and more above. Handles a zoomed window. Shared by the model picker and the dropdowns.
 */
export function placePopover(anchor: HTMLElement | null, root: HTMLElement, { width: wanted, height, fallback }: Options): CSSProperties {
  if (!anchor) return fallback ?? { left: 12, top: 12, width: wanted };
  const a = anchor.getBoundingClientRect();
  const z = root.getBoundingClientRect();
  const width = root.offsetWidth || window.innerWidth;
  const scale = rootScale(root);
  const W = Math.min(wanted, width - 24);
  const H = root.offsetHeight || window.innerHeight;
  const top = (a.top - z.top) / scale;
  const bottom = (a.bottom - z.top) / scale;
  const above = bottom + height > H && top > H - bottom;
  return {
    left: Math.max(12, Math.min((a.left - z.left) / scale, width - W - 12)),
    width: W,
    top: above ? "auto" : bottom + 6,
    bottom: above ? H - top + 6 : "auto",
    maxHeight: (above ? top : H - bottom) - 18,
  };
}
