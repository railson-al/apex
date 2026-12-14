import { createContext, useContext, useState, type ReactNode } from "react";
import { confirmDiscard } from "./unsaved";

export interface OpenFile { root: string; path: string }

interface Ctx {
  file: OpenFile | null;
  /** Abre `path` da worktree `root` no editor (pede confirmação se houver edição pendente). */
  open: (root: string, path: string) => void;
  close: () => void;
}

const OpenFileCtx = createContext<Ctx | null>(null);

/** Arquivo aberto no editor em split, ao lado do chat. */
export function OpenFileProvider({ children }: { children: ReactNode }) {
  const [file, setFile] = useState<OpenFile | null>(null);
  const open = async (root: string, path: string) => {
    if (file && file.root === root && file.path === path) return;
    if (!(await confirmDiscard())) return;
    setFile({ root, path });
  };
  return <OpenFileCtx.Provider value={{ file, open: (root, path) => void open(root, path), close: () => setFile(null) }}>{children}</OpenFileCtx.Provider>;
}

export function useOpenFile(): Ctx {
  const c = useContext(OpenFileCtx);
  if (!c) throw new Error("useOpenFile fora de OpenFileProvider");
  return c;
}
