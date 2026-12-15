import { useApi } from "../../lib/api";
import { M, type FileNode } from "../../lib/protocol";
import { useAsync } from "../../hooks/useAsync";
import { useOpenFile } from "../../lib/openFile";
import { Icon } from "../common/Icon";
import { FileTree } from "./FileTree";
import { PaneHeader } from "./PaneHeader";

/** Árvore de arquivos; o arquivo abre no editor em split, ao lado do chat. */
export function ExplorerPane({ root }: { root: string }) {
  const api = useApi();
  const tree = useAsync(() => api.call<FileNode[]>(M.FS_TREE, { root }), [api, root]);
  const { file, open } = useOpenFile();
  const name = root.split(/[\\/]/).filter(Boolean).pop();
  return (
    <div className="pane explorer">
      <PaneHeader
        title="Arquivos"
        subtitle={name}
        actions={<button className="pane-btn" onClick={() => tree.reload()} aria-label="Atualizar arquivos" data-tip="Atualizar"><Icon name="refresh" size={15} /></button>}
      />
      {tree.error && <div className="error" role="alert">{tree.error}</div>}
      <div className="files-tree">
        {tree.data && <FileTree nodes={tree.data} onOpen={(p) => open(root, p)} selected={file?.root === root ? file.path : null} />}
      </div>
    </div>
  );
}
