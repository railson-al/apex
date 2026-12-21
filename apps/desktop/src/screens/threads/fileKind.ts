/** The families of file the tree tells apart by icon and colour. */
export const FILE_KINDS = [
  "markdown", "javascript", "typescript", "python", "rust", "json", "css", "html", "yaml", "shell",
  "image", "lock", "config", "sql", "go", "java", "kotlin", "text", "file",
] as const;
export type FileKind = (typeof FILE_KINDS)[number];

const BY_EXTENSION: Record<string, FileKind> = {
  md: "markdown", mdx: "markdown", markdown: "markdown",
  js: "javascript", jsx: "javascript", mjs: "javascript", cjs: "javascript",
  ts: "typescript", tsx: "typescript", mts: "typescript", cts: "typescript",
  py: "python", pyi: "python", pyw: "python",
  rs: "rust",
  json: "json", jsonc: "json", json5: "json",
  css: "css", scss: "css", sass: "css", less: "css",
  html: "html", htm: "html", xhtml: "html", vue: "html", svelte: "html",
  yml: "yaml", yaml: "yaml", toml: "yaml",
  sh: "shell", bash: "shell", zsh: "shell", fish: "shell", ps1: "shell", bat: "shell", cmd: "shell",
  png: "image", jpg: "image", jpeg: "image", gif: "image", webp: "image", svg: "image", avif: "image", ico: "image", bmp: "image",
  lock: "lock",
  env: "config", ini: "config", conf: "config", cfg: "config", editorconfig: "config",
  sql: "sql",
  go: "go",
  java: "java",
  kt: "kotlin", kts: "kotlin",
  txt: "text", log: "text", csv: "text", rst: "text",
};

/** Names that say more than their extension (or have none). Compared in lower case. */
const BY_NAME: Record<string, FileKind> = {
  dockerfile: "config", makefile: "config", justfile: "config", procfile: "config",
  "go.mod": "go", "go.sum": "lock",
  "bun.lockb": "lock",
  readme: "text", license: "text", copying: "text", authors: "text", notice: "text",
};

/** Dotfiles are configuration, whatever comes after the dot (`.env.local`, `.gitignore`, `.prettierrc`). */
const isDotfile = (name: string) => (name.startsWith(".") && !name.slice(1).includes(".")) || name.startsWith(".env");

/** `pnpm-lock.yaml`, `package-lock.json`, `Pipfile.lock`: locks that would otherwise read as YAML or JSON. */
const LOCK_NAME = /(^|[-.])lock\.(json|ya?ml|toml)$/;

/** Which family a file belongs to, by its full name first and then by its extension. */
export function fileKind(name: string): FileKind {
  const lower = name.toLowerCase();
  const byName = BY_NAME[lower];
  if (byName) return byName;
  if (LOCK_NAME.test(lower)) return "lock";
  const dot = lower.lastIndexOf(".");
  const byExtension = dot > 0 ? BY_EXTENSION[lower.slice(dot + 1)] : undefined;
  if (byExtension) return byExtension;
  if (isDotfile(lower)) return "config";
  return "file";
}
