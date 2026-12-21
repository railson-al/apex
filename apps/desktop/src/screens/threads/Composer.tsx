import { isTauri } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { type KeyboardEvent, type ReactNode, type Ref, useLayoutEffect, useRef, useState } from "react";
import { Button } from "../../components/Button";
import { Dropdown } from "../../components/Dropdown";
import { Icon } from "../../components/Icon";
import { AccountMark } from "../../components/AccountMark";
import { ModelPicker, selectionAccount, selectionLabel } from "../../components/ModelPicker";
import { useT } from "../../i18n";
import { nav } from "../../nav";
import { useAccounts } from "../../store";
import { reportError } from "../../toast";
import type { Account, Permission, Selection } from "../../types";

/** Unsent text, per thread (or "new"). Kept while the app runs, so switching threads loses nothing. */
const drafts = new Map<string, string>();
export const clearDraft = (key: string) => void drafts.delete(key);
export const setDraft = (key: string, text: string) => void drafts.set(key, text);

const MAX_HEIGHT = 220;
export const PERMISSIONS = ["full", "auto_edit", "ask", "chat_only"] as const satisfies readonly Permission[];

/** Path of `file` relative to `base` with forward slashes, or the file itself when it lies outside. */
export function relativeTo(base: string | null, file: string): string {
  const f = file.replace(/\\/g, "/");
  const b = base?.replace(/\\/g, "/").replace(/\/+$/, "");
  return b && f.startsWith(`${b}/`) ? f.slice(b.length + 1) : f;
}

type Props = {
  /** Thread id, or "new". The draft text is stored under it, so give the component this as its `key` too. */
  draftKey: string;
  placeholder: string;
  accounts: readonly Account[];
  selection: Selection | null;
  onSelection: (s: Selection | null) => void;
  permission: Permission;
  onPermission: (p: Permission) => void;
  running: boolean;
  resumable: boolean;
  onStop: () => void;
  onResume: () => void;
  /** Folder the attached files are made relative to. */
  base: string | null;
  autoFocus?: boolean;
  pickerOpen?: boolean;
  /** What the model picker says about when the choice applies; the default is the next message. */
  pickerNote?: string;
  inputRef: Ref<HTMLTextAreaElement>;
  /** Resolves when sent; the text is kept (and an error shown) if it rejects. */
  onSend: (text: string) => Promise<void>;
  /** Said under the text while a send is going on, when it takes a while (a worktree being prepared). */
  sendingNote?: string;
  /** Under the message box, inside the composer's column: where the thread works. */
  footer?: ReactNode;
};

export function Composer(p: Props) {
  const t = useT();
  const allAccounts = useAccounts();
  const [text, setText] = useState(() => drafts.get(p.draftKey) ?? "");
  const [picking, setPicking] = useState(p.pickerOpen ?? false);
  const [chip, setChip] = useState<HTMLButtonElement | null>(null);
  const area = useRef<HTMLTextAreaElement | null>(null);
  const composing = useRef(false);
  // One send at a time: a second Enter before the first answers must not make a second thread. A ref, because two
  // key presses can come before React has rendered again.
  const inflight = useRef(false);
  const [sending, setSending] = useState(false);

  const change = (v: string) => {
    setText(v);
    drafts.set(p.draftKey, v);
  };
  // Grows with the text up to a limit, then scrolls.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `text` is what changes the height
  useLayoutEffect(() => {
    const el = area.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, MAX_HEIGHT)}px`;
  }, [text]);

  const send = () => {
    const value = text.trim();
    if (!value || inflight.current) return;
    inflight.current = true;
    setSending(true);
    change("");
    clearDraft(p.draftKey);
    p.onSend(value)
      .catch((e: unknown) => {
        if (!drafts.get(p.draftKey)) change(value);
        reportError(e);
      })
      .finally(() => {
        inflight.current = false;
        setSending(false);
      });
  };
  const onKeyDown = (e: KeyboardEvent<HTMLTextAreaElement>) => {
    if (e.key !== "Enter" || e.shiftKey) return;
    // 229 is how WebKit reports a key that confirms an IME candidate.
    if (composing.current || e.nativeEvent.isComposing || e.keyCode === 229) return;
    e.preventDefault();
    send();
  };
  const attach = async () => {
    if (!isTauri()) return;
    try {
      const picked = await open({ multiple: true, directory: false, defaultPath: p.base ?? undefined });
      const files = picked === null ? [] : Array.isArray(picked) ? picked : [picked];
      if (files.length === 0) return;
      const refs = files.map((f) => `@${relativeTo(p.base, f)}`).join(" ");
      const el = area.current;
      const at = el?.selectionStart ?? text.length;
      const before = text.slice(0, at);
      const after = text.slice(el?.selectionEnd ?? at);
      change(`${before}${before && !before.endsWith(" ") && !before.endsWith("\n") ? " " : ""}${refs} ${after}`);
      el?.focus();
    } catch (e) {
      reportError(e);
    }
  };
  const label = selectionLabel(t, allAccounts, p.selection);
  const who = selectionAccount(t, allAccounts, p.selection);

  return (
    <div className="composer-pad">
      <form className="composer" onSubmit={(e) => { e.preventDefault(); send(); }}>
        <textarea
          ref={(el) => {
            area.current = el;
            if (typeof p.inputRef === "function") p.inputRef(el);
            else if (p.inputRef) p.inputRef.current = el;
          }}
          className="campo"
          rows={2}
          // biome-ignore lint/a11y/noAutofocus: a new thread opens ready to type
          autoFocus={p.autoFocus}
          aria-label={t("threads.composer.label")}
          placeholder={p.placeholder}
          value={text}
          onChange={(e) => change(e.target.value)}
          onKeyDown={onKeyDown}
          onCompositionStart={() => { composing.current = true; }}
          onCompositionEnd={() => { composing.current = false; }}
        />
        {sending && p.sendingNote && (
          <div className="composer-note" role="status"><Icon name="running" size={16} className="spin" />{p.sendingNote}</div>
        )}
        <div className="bar">
          <button type="button" className="ghost ibtn" aria-label={t("threads.composer.attach")} title={t("threads.composer.attach")} aria-disabled={!isTauri()} onClick={() => void attach()}>
            <Icon name="attach" />
          </button>
          <button ref={setChip} type="button" className="ghost chip-btn" aria-haspopup="dialog" aria-label={t("picker.openLabel")} title={who.title || undefined} onClick={() => setPicking(true)}>
            <AccountMark color={who.color} /><span style={{ fontWeight: 500 }}>{label.model}</span>
            <span className="mute">{label.extra}</span>
            <span className="chev"><Icon name="chevronDown" size={16} /></span>
          </button>
          <Dropdown
            className="ghost perm"
            aria-label={t("threads.composer.permission")}
            value={p.permission}
            options={PERMISSIONS.map((x) => ({ value: x, label: t(`permission.${x}`) }))}
            onChange={p.onPermission}
          />
          <span className="grow" />
          {p.running ? (
            <Button compact onClick={p.onStop}><Icon name="stop" size={16} />{t("threads.composer.stop")}</Button>
          ) : p.resumable ? (
            <Button compact onClick={p.onResume}>{t("threads.composer.resume")}</Button>
          ) : null}
          <button type="submit" className="send solid" aria-label={t("threads.composer.send")} aria-disabled={!text.trim() || sending}><Icon name="send" /></button>
        </div>
      </form>
      {p.footer}
      {picking && (
        <ModelPicker
          title={t("picker.model")}
          note={p.pickerNote ?? t("picker.appliesNextMessage")}
          value={p.selection}
          accounts={p.accounts}
          anchor={chip}
          onChange={(s) => p.onSelection(s)}
          onClose={() => setPicking(false)}
          onConnect={() => nav.openSettings("providers")}
        />
      )}
    </div>
  );
}
