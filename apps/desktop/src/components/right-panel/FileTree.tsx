import { useState } from "react";
import type { FileNode } from "../../lib/protocol";
import { pressable } from "../../lib/a11y";

export function FileTree({ nodes, onOpen, selected }: { nodes: FileNode[]; onOpen: (path: string) => void; selected?: string | null }) {
  return (
    <ul className="filetree" role="tree">
      {nodes.map((n) => <Node key={n.path} node={n} onOpen={onOpen} selected={selected} depth={0} />)}
    </ul>
  );
}

function Node({ node, onOpen, selected, depth }: { node: FileNode; onOpen: (p: string) => void; selected?: string | null; depth: number }) {
  const [open, setOpen] = useState(false);
  const pad = { paddingLeft: 8 + depth * 12 };
  if (node.is_dir) {
    return (
      <li role="treeitem" aria-expanded={open}>
        <div className="file dir" style={pad} {...pressable(() => setOpen(!open))}>{open ? "▾" : "▸"} {node.name}</div>
        {open && (
          <ul role="group">
            {node.children?.map((c) => <Node key={c.path} node={c} onOpen={onOpen} selected={selected} depth={depth + 1} />)}
          </ul>
        )}
      </li>
    );
  }
  return (
    <li role="treeitem" aria-selected={selected === node.path}>
      <div className={`file ${selected === node.path ? "active" : ""}`} style={pad} {...pressable(() => onOpen(node.path))}>{node.name}</div>
    </li>
  );
}
