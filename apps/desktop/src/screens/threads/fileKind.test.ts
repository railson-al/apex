import { describe, expect, it } from "vitest";
import { FILE_KINDS, type FileKind, fileKind } from "./fileKind";

const cases: [FileKind, string[]][] = [
  ["markdown", ["README.md", "guide.mdx", "NOTES.MARKDOWN"]],
  ["javascript", ["app.js", "App.jsx", "vite.config.mjs", "x.cjs"]],
  ["typescript", ["index.ts", "Page.tsx", "a.mts", "b.cts"]],
  ["python", ["seed.py", "stubs.pyi"]],
  ["rust", ["main.rs", "lib.rs"]],
  ["json", ["package.json", "tsconfig.jsonc", ".eslintrc.json"]],
  ["css", ["estilo.css", "theme.scss", "a.sass", "b.less"]],
  ["html", ["index.html", "page.htm", "App.vue", "Card.svelte"]],
  ["yaml", ["ci.yml", "compose.yaml", "Cargo.toml", "config.toml"]],
  ["shell", ["deploy.sh", "run.bash", "x.zsh", "setup.ps1"]],
  ["image", ["logo.png", "a.JPG", "b.jpeg", "c.gif", "d.webp", "qr.svg"]],
  ["lock", ["Cargo.lock", "yarn.lock", "pnpm-lock.yaml", "package-lock.json", "bun.lockb", "go.sum", "Pipfile.lock"]],
  ["config", [".env", ".env.local", ".env.example", ".gitignore", ".dockerignore", ".prettierrc", "Dockerfile", "dockerfile", "Makefile", "settings.ini"]],
  ["sql", ["schema.sql"]],
  ["go", ["main.go", "go.mod"]],
  ["java", ["Main.java"]],
  ["kotlin", ["Main.kt", "build.gradle.kts"]],
  ["text", ["notas.txt", "debug.log", "LICENSE", "README"]],
  ["file", ["archive.zip", "binary", "Gemfile", "a.unknownext", "trailing."]],
];

describe("fileKind", () => {
  for (const [kind, names] of cases) {
    it(`reads ${names.join(", ")} as ${kind}`, () => {
      for (const name of names) expect(fileKind(name), name).toBe(kind);
    });
  }

  it("covers every kind with at least one case", () => {
    expect(cases.map(([kind]) => kind).sort()).toEqual([...FILE_KINDS].sort());
  });

  it("prefers a lock over the extension it ends in, and a known extension over the dot at the start", () => {
    expect(fileKind("pnpm-lock.yaml")).toBe("lock");
    expect(fileKind(".eslintrc.json")).toBe("json");
    expect(fileKind(".env.production")).toBe("config");
  });
});
