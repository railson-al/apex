/** Ícones de traço (24×24, stroke 1.6) no estilo do design system. */
const PATHS = {
  folder: "M3 7.5A1.5 1.5 0 0 1 4.5 6h4l2 2h9A1.5 1.5 0 0 1 21 9.5v8a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5z",
  "folder-plus": "M3 7.5A1.5 1.5 0 0 1 4.5 6h4l2 2h9A1.5 1.5 0 0 1 21 9.5v8a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5zM12 11v5M9.5 13.5h5",
  chat: "M5 5h14a1 1 0 0 1 1 1v9a1 1 0 0 1-1 1h-8l-4.5 3.5V16H5a1 1 0 0 1-1-1V6a1 1 0 0 1 1-1zM12 8v5M9.5 10.5h5",
  chevron: "M9 6l6 6-6 6",
  "collapse-all": "M7 9l5-5 5 5M7 15l5 5 5-5",
  "expand-all": "M7 4l5 5 5-5M7 20l5-5 5 5",
  branch: "M7 4v10M7 14a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM17 4a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM17 10c0 4-10 2-10 4",
  close: "M6 6l12 12M18 6L6 18",
  settings: "M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM19.4 13a7.6 7.6 0 0 0 0-2l2-1.5-2-3.4-2.3.9a7.5 7.5 0 0 0-1.7-1L15 3.5h-4l-.4 2.5a7.5 7.5 0 0 0-1.7 1l-2.3-.9-2 3.4 2 1.5a7.6 7.6 0 0 0 0 2l-2 1.5 2 3.4 2.3-.9a7.5 7.5 0 0 0 1.7 1l.4 2.5h4l.4-2.5a7.5 7.5 0 0 0 1.7-1l2.3.9 2-3.4z",
  code: "M9 8l-4 4 4 4M15 8l4 4-4 4M13 6l-2 12",
  terminal: "M4 5h16v14H4zM7.5 9.5l3 2.5-3 2.5M12.5 15h4",
  rocket: "M12 3c3 2 5 5.5 5 9.5L15 16H9l-2-3.5C7 8.5 9 5 12 3zM12 9.5a1.5 1.5 0 1 0 0 .01M9 16l-2.5 3M15 16l2.5 3",
  box: "M12 3l8 4.5v9L12 21l-8-4.5v-9zM4 7.5l8 4.5 8-4.5M12 12v9",
  globe: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM3 12h18M12 3c2.5 2.5 3.5 5.5 3.5 9s-1 6.5-3.5 9c-2.5-2.5-3.5-5.5-3.5-9s1-6.5 3.5-9z",
  book: "M5 4.5A1.5 1.5 0 0 1 6.5 3H19v15H6.5A1.5 1.5 0 0 0 5 19.5zM5 19.5A1.5 1.5 0 0 0 6.5 21H19",
  flask: "M9.5 3h5M10 3v6l-5 9a2 2 0 0 0 1.7 3h10.6a2 2 0 0 0 1.7-3l-5-9V3M7.5 15h9",
  star: "M12 3.5l2.6 5.3 5.9.9-4.3 4.1 1 5.8L12 16.9l-5.2 2.7 1-5.8L3.5 9.7l5.9-.9z",
  heart: "M12 20s-7.5-4.6-7.5-10A4.2 4.2 0 0 1 12 7.6 4.2 4.2 0 0 1 19.5 10c0 5.4-7.5 10-7.5 10z",
  zap: "M13 3L5 13.5h6L10 21l8-10.5h-6z",
  database: "M12 4c4.4 0 8 1.3 8 3s-3.6 3-8 3-8-1.3-8-3 3.6-3 8-3zM4 7v10c0 1.7 3.6 3 8 3s8-1.3 8-3V7M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3",
  layers: "M12 4l9 4.5-9 4.5-9-4.5zM3 13l9 4.5 9-4.5",
  check: "M5 12.5l4.5 4.5L19 7.5",
  alert: "M12 7.5v5.5M12 16.5v.01",
  "git-pr": "M6 3.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5zM6 8.5v7M6 15.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5zM18 15.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5zM18 15.5V9a3 3 0 0 0-3-3h-4M13 3.5L10.5 6 13 8.5",
  "git-branch": "M6 3v12M6 15a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM18 3a3 3 0 1 0 0 6 3 3 0 0 0 0-6zM18 9a9 9 0 0 1-9 9",
  files: "M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8zM14 3v5h5M9 13h6M9 17h4",
  file: "M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8zM14 3v5h5",
  refresh: "M20 11a8 8 0 0 0-14.6-4.5L4 8M4 4v4h4M4 13a8 8 0 0 0 14.6 4.5L20 16M20 20v-4h-4",
  plus: "M12 5v14M5 12h14",
  minus: "M5 12h14",
  history: "M3 12a9 9 0 1 0 3-6.7L3 8M3 3v5h5M12 7.5V12l3 2",
  "split": "M4 5h16v14H4zM12 5v14",
  "sidebar-left": "M4 5h16v14H4zM9.5 5v14",
  "sidebar-right": "M4 5h16v14H4zM14.5 5v14",
  maximize: "M6 6h12v12H6z",
  restore: "M8.5 8.5h10v10h-10zM5.5 15.5v-10h10",
  home: "M4 10.5L12 4l8 6.5V19.5a1 1 0 0 1-1 1h-4.5v-6h-5v6H5a1 1 0 0 1-1-1z",
  tasks: "M4 4.5h16v15H4zM8 9l1.5 1.5L12 8M14.5 9.5H17M8 15l1.5 1.5L12 14M14.5 15.5H17",
  paperclip: "M21.44 11.05l-9.19 9.19a6 6 0 0 1-8.49-8.49l9.19-9.19a4 4 0 0 1 5.66 5.66l-9.2 9.19a2 2 0 0 1-2.83-2.83l8.49-8.48",
  pencil: "M4 20h4L19 9l-4-4L4 16zM13 7l4 4",
  image: "M4 5h16v14H4zM4 16l4.5-4.5 4 4 2.5-2.5L20 18M15.5 9v.01",
  lock: "M6 11h12v9H6zM8.5 11V8a3.5 3.5 0 0 1 7 0v3",
  more: "M4.5 12a.8.8 0 1 0 1.6 0a.8.8 0 1 0-1.6 0M11.2 12a.8.8 0 1 0 1.6 0a.8.8 0 1 0-1.6 0M17.9 12a.8.8 0 1 0 1.6 0a.8.8 0 1 0-1.6 0",
  undo: "M8 5L4 9l4 4M4 9h10a5.5 5.5 0 0 1 0 11H9",
  "open-file": "M13 4H6v16h12v-6M14 4h6v6M20 4l-9 9",
  fetch: "M12 4v1.5M12 9v1.5M7 11.5l5 5 5-5M12 13.5v3M5 20h14",
  pull: "M12 4v12M7 11l5 5 5-5M5 20h14",
  push: "M12 20V8M7 13l5-5 5 5M5 4h14",
  sync: "M4 12a8 8 0 0 1 13.7-5.6L20 8.5M20 4v4.5h-4.5M20 12a8 8 0 0 1-13.7 5.6L4 15.5M4 20v-4.5h4.5",
  search: "M11 4.5a6.5 6.5 0 1 0 0 13 6.5 6.5 0 0 0 0-13zM20 20l-4.2-4.2",
  back: "M11 6l-6 6 6 6M5 12h14",
  palette: "M12 3.5a8.5 8.5 0 1 0 0 17c1.3 0 1.8-.9 1.5-1.9-.4-1.3.3-2.6 1.8-2.6h1.9a3.3 3.3 0 0 0 3.3-3.3c0-5-3.8-9.2-8.5-9.2zM7.8 11.5v.01M10.5 7.8v.01M15 8.2v.01",
  keyboard: "M3 6.5h18v11H3zM6.5 10v.01M10 10v.01M14 10v.01M17.5 10v.01M8 14h8",
  info: "M12 3.5a8.5 8.5 0 1 0 0 17 8.5 8.5 0 0 0 0-17zM12 11v5.5M12 7.8v.01",
  trash: "M4.5 7h15M9.5 7V4.5h5V7M6.5 7l1 12.5h9l1-12.5M10 11v5.5M14 11v5.5",
} as const;

export type IconName = keyof typeof PATHS;

/** Ícones que o usuário pode escolher para um projeto. */
export const PROJECT_ICONS: IconName[] = [
  "folder", "code", "terminal", "rocket", "box", "globe", "book", "flask", "database", "star", "heart", "zap",
];

/** Cores de ícone de projeto: um tom por matiz da paleta (cinza é o padrão). */
export const PROJECT_COLORS = ["#8e8b86", "#b68965", "#d5803b", "#d8a32f", "#46a171", "#37a4b4", "#2783de", "#b577d6", "#db6999", "#e56458"];

/** Cor de projeto com contraste nos dois temas (no claro, `--tint` a escurece). */
export const projectInk = (color: string) => `color-mix(in srgb, ${color} var(--tint), var(--content-primary))`;

export function Icon({ name, size = 16, color, className, label }: {
  name: IconName; size?: number; color?: string; className?: string; label?: string;
}) {
  return (
    <svg
      className={`icon ${className ?? ""}`} width={size} height={size} viewBox="0 0 24 24" fill="none"
      stroke={color ?? "currentColor"} strokeWidth={1.6} strokeLinecap="round" strokeLinejoin="round"
      role={label ? "img" : undefined} aria-label={label} aria-hidden={label ? undefined : true}
    >
      <path d={PATHS[name]} />
    </svg>
  );
}

export function isIconName(s: string | null | undefined): s is IconName {
  return !!s && s in PATHS;
}
