import { useApi } from "../../lib/api";
import { M, type FileNode } from "../../lib/protocol";
import { useAsync } from "../../hooks/useAsync";
import { FileTree } from "./FileTree";
import { Editor } from "./Editor";

export function FilesPane({ root, openFile, setOpenFile }: { root: string; openFile: string | null; setOpenFile: (p: string | null) => void }) {
  const api = useApi();
  const tree = useAsync(() => api.call<FileNode[]>(M.FS_TREE, { root }), [api, root]);
  return (
    <div className="files">
      <div className="files-tree">
        {tree.error && <div className="error">{tree.error}</div>}
        {tree.data && <FileTree nodes={tree.data} onOpen={setOpenFile} selected={openFile} />}
      </div>
      {openFile && <Editor key={`${root}:${openFile}`} root={root} path={openFile} onClose={() => setOpenFile(null)} />}
    </div>
  );
}
