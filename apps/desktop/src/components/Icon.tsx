import type { SVGProps } from "react";

const CIRC = "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18";

/** Every icon path of the prototype, 24x24, stroke 1.7. */
export const ICONS = {
  filter: "M4 7h16M7 12h10M10 17h4",
  plus: "M12 5v14M5 12h14",
  minus: "M6 12h12",
  chat: "M4 5h16v11H10l-5 4v-4H4z",
  board: "M4 4h4.5v16H4zM10 4h4.5v10H10zM16 4h4v13h-4z",
  settings: "M4 7h10M18 7h2M4 17h2M10 17h10M14 7a2 2 0 1 0 4 0 2 2 0 0 0-4 0M6 17a2 2 0 1 0 4 0 2 2 0 0 0-4 0",
  back: "M19 12H5M11 6l-6 6 6 6",
  providers: "M9 3v5M15 3v5M6 8h12v3a6 6 0 0 1-12 0zM12 17v4",
  stages: "M4 6h16M4 12h16M4 18h16M8 4v4M15 10v4M10 16v4",
  data: "M4 6c0-1.7 3.6-3 8-3s8 1.3 8 3-3.6 3-8 3-8-1.3-8-3M4 6v12c0 1.7 3.6 3 8 3s8-1.3 8-3V6M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3",
  appearance: "M12 3a9 9 0 1 0 0 18zM12 3a9 9 0 0 1 0 18",
  info: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18M12 11v5M12 8h.01",
  minimize: "M6 12h12",
  maximize: "M7 7h10v10H7z",
  close: "M7 7l10 10M17 7L7 17",
  check: "M5 12.5l4.5 4.5L19 7.5",
  chevronDown: "M7 10l5 5 5-5",
  chevronRight: "M9 6l6 6-6 6",
  branch: "M6 3v12M18 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6M6 21a3 3 0 1 0 0-6 3 3 0 0 0 0 6M18 9a9 9 0 0 1-9 9",
  cpu: "M7 7h10v10H7zM10 3v4M14 3v4M10 17v4M14 17v4M3 10h4M3 14h4M17 10h4M17 14h4",
  folder: "M3 6a1 1 0 0 1 1-1h5l2 2h9a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1z",
  folderOpen: "M3 19V6a1 1 0 0 1 1-1h5l2 2h7a1 1 0 0 1 1 1v2.5M3 19l2.6-8.5H22L19.4 19z",
  collapseAll: "M7 5l5 5 5-5M7 19l5-5 5 5",
  expandAll: "M7 9l5-5 5 5M7 15l5 5 5-5",
  account: "M12 4a4 4 0 1 0 0 8 4 4 0 0 0 0-8M5 20c0-3.5 3-5.5 7-5.5s7 2 7 5.5",
  attach: "M19 11l-7.5 7.5a4 4 0 0 1-6-6L13 5a2.7 2.7 0 0 1 4 4l-7.5 7.5a1.3 1.3 0 0 1-2-2L14 8",
  send: "M12 19V5M6 11l6-6 6 6",
  stop: "M8 8h8v8H8z",
  panelLeft: "M5 4h14a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1zM9.5 4v16",
  panelRight: "M5 4h14a1 1 0 0 1 1 1v14a1 1 0 0 1-1 1H5a1 1 0 0 1-1-1V5a1 1 0 0 1 1-1zM14.5 4v16",
  gear: "M10.0 5.4L10.4 2.9L13.6 2.9L14.0 5.4L15.2 5.9L17.3 4.5L19.5 6.7L18.1 8.8L18.6 10.0L21.1 10.4L21.1 13.6L18.6 14.0L18.1 15.2L19.5 17.3L17.3 19.5L15.2 18.1L14.0 18.6L13.6 21.1L10.4 21.1L10.0 18.6L8.8 18.1L6.7 19.5L4.5 17.3L5.9 15.2L5.4 14.0L2.9 13.6L2.9 10.4L5.4 10.0L5.9 8.8L4.5 6.7L6.7 4.5L8.8 5.9zM15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0",
  gauge: "M4.5 17a8 8 0 1 1 15 0M12 15l3.5-5M12 15h.01M8 20h8",
  refresh: "M20 11a8 8 0 0 0-14.9-3M4 4v4h4M4 13a8 8 0 0 0 14.9 3M20 20v-4h-4",
  // status icons
  running: "M21 12a9 9 0 1 1-6.2-8.56",
  needsYou: `${CIRC}M12 8v4.5M12 16h.01`,
  queued: `${CIRC}M12 7.5V12l3 2`,
  done: `${CIRC}M8.5 12.2l2.4 2.4 4.6-4.8`,
  failed: `${CIRC}M9 9l6 6M15 9l-6 6`,
} as const;

export type IconName = keyof typeof ICONS;

type Props = { name: IconName; size?: number } & Omit<SVGProps<SVGSVGElement>, "name">;

export function Icon({ name, size = 18, ...rest }: Props) {
  return (
    <svg
      width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.7}
      strokeLinecap="round" strokeLinejoin="round" aria-hidden="true" style={{ flex: "none" }} {...rest}
    >
      <path d={ICONS[name]} />
    </svg>
  );
}
