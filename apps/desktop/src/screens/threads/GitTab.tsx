import { type FormEvent, useEffect, useState } from "react";
import { api } from "../../api";
import { DiffView } from "../../components/DiffView";
import { Button } from "../../components/Button";
import { Icon } from "../../components/Icon";
import { useT } from "../../i18n";
import { useThread } from "../../store";
import { reportError } from "../../toast";
import type { FileDiff, ThreadId } from "../../types";
import { useRemote } from "./useRemote";

const split = (path: string) => {
  const at = path.lastIndexOf("/");
  return { name: path.slice(at + 1), folder: at < 0 ? "" : path.slice(0, at) };
};

export function GitTab({ threadId }: { threadId: ThreadId }) {
  const t = useT();
  const thread = useThread(threadId);
  const [status, reload] = useRemote(threadId, api.gitStatus, { files: true });
  const [picked, setPicked] = useState<string | null>(null);
  const [diff, setDiff] = useState<FileDiff | null>(null);
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);
  const files = status?.files ?? [];
  const selected = files.find((f) => f.path === picked) ?? files[0];
  const selectedPath = selected?.path;
  const signature = selected ? `${selected.added}/${selected.removed}` : "";

  // biome-ignore lint/correctness/useExhaustiveDependencies: the counts change when the file does
  useEffect(() => {
    setDiff(null);
    if (!selectedPath) return;
    let stale = false;
    api.fileDiff(threadId, selectedPath).then((d) => { if (!stale) setDiff(d); }, reportError);
    return () => { stale = true; };
  }, [threadId, selectedPath, signature]);

  const commit = (e: FormEvent) => {
    e.preventDefault();
    const text = message.trim();
    if (!text || busy) return;
    setBusy(true);
    api.commit(threadId, text).then(
      () => { setMessage(""); setBusy(false); reload(); },
      (err: unknown) => { setBusy(false); reportError(err); },
    );
  };
  if (!status) return <div className="panel-body" />;
  const none = thread?.status === "running" ? "threads.git.cleanRunning" : thread?.pr ? "threads.git.cleanPr" : "threads.git.clean";
  return (
    <div className="rol panel-body git">
      <div className="git-branch"><Icon name="branch" size={16} /><span className="mono ell">{status.branch}</span></div>
      {files.length === 0 ? (
        <p className="git-none">{t(none)}</p>
      ) : (
        <>
          <div className="git-files">
            {files.map((f) => {
              const { name, folder } = split(f.path);
              return (
                <button key={f.path} type="button" className="row git-file" aria-pressed={f.path === selectedPath} onClick={() => setPicked(f.path)}>
                  <span className="grow col"><span style={{ fontWeight: 500 }}>{name}</span><span className="sub ell">{folder}</span></span>
                  <span className="num" style={{ color: "var(--acc)", fontSize: 13 }}>+{f.added}</span>
                  <span className="num git-minus">{f.removed > 0 ? `\u2212${f.removed}` : ""}</span>
                </button>
              );
            })}
          </div>
          {selected && (
            <div className="git-diff">
              <div className="git-diff-head">{split(selected.path).name}</div>
              {diff?.binary ? <p className="diff-note">{t("diff.binary")}</p> : diff && <DiffView lines={diff.lines} truncated={diff.truncated} />}
            </div>
          )}
          <form className="git-commit" onSubmit={commit}>
            <input className="input campo" aria-label={t("threads.git.message")} placeholder={t("threads.git.message")} value={message} onChange={(e) => setMessage(e.target.value)} />
            <Button type="submit" disabled={!message.trim() || busy}>{t("threads.git.commit")}</Button>
          </form>
        </>
      )}
    </div>
  );
}
