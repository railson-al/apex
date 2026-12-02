import { useState } from "react";
import { Sidebar } from "./components/Sidebar";
import { ThreadsPanel } from "./components/ThreadsPanel";
import { RightPanel } from "./components/RightPanel";
import type { Project } from "./lib/protocol";

export interface Selection { project: Project; worktree: string }

export default function App() {
  const [sel, setSel] = useState<Selection | null>(null);
  return (
    <div className="layout">
      <Sidebar selection={sel} onSelect={setSel} />
      <main className="center">
        {sel ? <ThreadsPanel key={sel.worktree} selection={sel} /> : <Empty />}
      </main>
      <RightPanel root={sel?.worktree ?? null} />
    </div>
  );
}

function Empty() {
  return (
    <div className="empty">
      <h2>Asaf</h2>
      <p>Adicione um projeto e selecione uma worktree para começar.</p>
    </div>
  );
}
