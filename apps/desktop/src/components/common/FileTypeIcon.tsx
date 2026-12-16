import { Icon, projectInk, type IconName } from "./Icon";

type Kind = { text: string; color: string } | { icon: IconName; color: string };

const C = { blue: "#2783de", yellow: "#d8a32f", orange: "#d5803b", red: "#e56458", green: "#46a171", cyan: "#37a4b4", violet: "#b577d6", gray: "#8e8b86" };

const BY_EXT: Record<string, Kind> = {
  ts: { text: "TS", color: C.blue }, tsx: { text: "TS", color: C.cyan }, js: { text: "JS", color: C.yellow }, jsx: { text: "JS", color: C.cyan },
  mjs: { text: "JS", color: C.yellow }, cjs: { text: "JS", color: C.yellow },
  py: { text: "PY", color: C.blue }, rs: { text: "RS", color: C.orange }, go: { text: "GO", color: C.cyan }, rb: { text: "RB", color: C.red },
  java: { text: "JV", color: C.red }, kt: { text: "KT", color: C.violet }, swift: { text: "SW", color: C.orange }, php: { text: "PH", color: C.violet },
  c: { text: "C", color: C.blue }, h: { text: "H", color: C.violet }, cpp: { text: "C+", color: C.blue }, cs: { text: "C#", color: C.violet },
  css: { text: "#", color: C.violet }, scss: { text: "#", color: C.red }, html: { text: "<>", color: C.orange }, vue: { text: "V", color: C.green }, svelte: { text: "S", color: C.orange },
  json: { text: "{}", color: C.yellow }, jsonl: { text: "{}", color: C.yellow }, yaml: { text: "Y", color: C.red }, yml: { text: "Y", color: C.red }, toml: { text: "T", color: C.orange },
  md: { text: "MD", color: C.blue }, mdx: { text: "MD", color: C.yellow },
  sh: { icon: "terminal", color: C.green }, bash: { icon: "terminal", color: C.green }, fish: { icon: "terminal", color: C.green },
  sql: { icon: "database", color: C.yellow }, db: { icon: "database", color: C.yellow }, csv: { icon: "database", color: C.green },
  svg: { icon: "image", color: C.yellow }, png: { icon: "image", color: C.violet }, jpg: { icon: "image", color: C.violet }, jpeg: { icon: "image", color: C.violet },
  webp: { icon: "image", color: C.violet }, gif: { icon: "image", color: C.violet }, ico: { icon: "image", color: C.violet },
  pdf: { text: "PDF", color: C.red }, lock: { icon: "lock", color: C.gray },
};

const BY_NAME: [RegExp, Kind][] = [
  [/^(readme|license)/i, { icon: "book", color: C.blue }],
  [/^\.git/i, { icon: "git-branch", color: C.orange }],
  [/^(dockerfile|(docker-)?compose\.ya?ml)/i, { icon: "box", color: C.blue }],
  [/^(package-lock\.json|pnpm-lock\.yaml|yarn\.lock|cargo\.lock)$/i, { icon: "lock", color: C.gray }],
  [/^(\.env|makefile)/i, { icon: "settings", color: C.yellow }],
];

export function fileKind(name: string): Kind {
  const named = BY_NAME.find(([re]) => re.test(name));
  if (named) return named[1];
  const dot = name.lastIndexOf(".");
  return (dot > 0 && BY_EXT[name.slice(dot + 1).toLowerCase()]) || { icon: "file", color: C.gray };
}

/** Ícone colorido pelo tipo do arquivo. Decorativo: o nome do arquivo está sempre ao lado. */
export function FileTypeIcon({ name }: { name: string }) {
  const k = fileKind(name);
  if ("icon" in k) return <Icon name={k.icon} color={projectInk(k.color)} size={15} />;
  return <span className="file-type" aria-hidden style={{ color: projectInk(k.color), fontSize: k.text.length > 2 ? 8 : 10.5 }}>{k.text}</span>;
}
