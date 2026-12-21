import { type FormEvent, useRef, useState } from "react";
import { api } from "../../api";
import { ACCOUNT_COLORS, AccountMark } from "../../components/AccountMark";
import { Button } from "../../components/Button";
import { Dialog } from "../../components/Dialog";
import { Icon } from "../../components/Icon";
import { useT } from "../../i18n";
import { planName, providerName } from "../../i18n/describe";
import { useFormat } from "../../i18n/format";
import { nav } from "../../nav";
import { getStore, useAccounts, useLoginFailures, useLoginLink, usePrograms } from "../../store";
import type { LoginFailed } from "../../store";
import { reportError, showToast } from "../../toast";
import type { Account, AccountColor, Provider } from "../../types";
import { openExternal } from "../threads/external";
import { PageHead } from "./SetRow";

const PROVIDERS: readonly Provider[] = ["claude", "codex"];
const MAX_SLOTS = 8;
const MAX_NAME = 60;

export function ProvidersTab() {
  const t = useT();
  const accounts = useAccounts();
  const programs = usePrograms();
  const [connecting, setConnecting] = useState<{ provider: Provider; retype?: Account } | null>(null);
  const [leaving, setLeaving] = useState<Account | null>(null);
  const [editing, setEditing] = useState<Account | null>(null);
  const failures = useLoginFailures();
  const missing = programs.filter((p) => p.path === null).map((p) => p.name);

  return (
    <>
      <PageHead title={t("settings.tab.providers")} subtitle={t("settings.providers.subtitle")} />
      {missing.length > 0 && (
        <div className="cfg-warn" role="status">
          <span>{t("settings.programs.missing", { names: missing.join(", ") })}</span>
          <Button compact onClick={() => nav.setSettingsTab("about")}>{t("settings.programs.fix")}</Button>
        </div>
      )}
      {failures.map((f) => <LoginFailedNotice key={f.accountId} failure={f} />)}
      <div className="col">
        {PROVIDERS.map((p) => {
          const list = accounts.filter((a) => a.provider === p);
          const name = providerName(t, p);
          return (
            <section key={p} className="pv">
              <div className="pv-head">
                <span>
                  <h2 className="h-group">{name}</h2>
                  {list.length === 0 && <span className="sub">{t("settings.providers.empty")}</span>}
                </span>
                <Button quiet compact aria-label={t(list.length ? "settings.providers.addOf" : "settings.providers.connectOf", { provider: name })} onClick={() => setConnecting({ provider: p })}>
                  <Icon name="plus" />{t(list.length ? "settings.providers.add" : "settings.providers.connect")}
                </Button>
              </div>
              {list.map((a) => <AccountRow key={a.id} account={a} onEdit={() => setEditing(a)} onLeave={() => setLeaving(a)} onRetype={() => setConnecting({ provider: p, retype: a })} />)}
            </section>
          );
        })}
      </div>
      {connecting && <ConnectDialog provider={connecting.provider} retype={connecting.retype} onClose={() => setConnecting(null)} />}
      {leaving && <DisconnectDialog account={leaving} onClose={() => setLeaving(null)} />}
      {editing && <EditDialog account={editing} onClose={() => setEditing(null)} />}
    </>
  );
}

function AccountRow({ account: a, onEdit, onLeave, onRetype }: { account: Account; onEdit: () => void; onLeave: () => void; onRetype: () => void }) {
  const t = useT();
  const f = useFormat();
  const link = useLoginLink(a.id);
  const failed = useLoginFailures().some((x) => x.accountId === a.id);
  const name = providerName(t, a.provider);
  const waiting = a.state.type === "disconnected";
  const via = a.kind === "api_key" ? t("settings.account.apiKey") : t("settings.account.subscription", { cli: t(`settings.cli.${a.provider}`) });
  const status =
    a.state.type === "disconnected" ? t(failed ? "settings.account.loginNotFinished" : "settings.account.waitingLogin")
    : a.state.type === "key_missing" ? t("settings.account.keyMissing")
    : a.state.type === "limited" ? (a.state.resets_at === null ? t("settings.account.limited") : t("settings.account.limitedUntil", { time: f.time(a.state.resets_at) }))
    : null;
  const setSlots = (n: number) => void api.setAccountSlots(a.id, n).catch(reportError);
  const edit = <Button aria-label={t("settings.account.editOf", { provider: name, name: a.name })} onClick={onEdit}>{t("settings.account.edit")}</Button>;
  return (
    <div className="acct">
      <span className="txt">
        <span className="lbl"><AccountMark color={a.color} />{a.name}{a.plan && <span className="acct-plan">{planName(a.plan)}</span>}</span>
        {a.email && <span className="sub ell" title={a.email}>{a.email}</span>}
        <span className="sub">{via}</span>
        {status && <span className="sub warn" role="status">{status}</span>}
        {waiting && !failed && link && <LoginLinkHelp account={a} link={link} />}
      </span>
      {waiting ? (
        <>
          <Button aria-label={t("settings.account.loginAgainOf", { provider: name, name: a.name })} onClick={() => { getStore().dismissLoginFailure(a.id); void api.loginAccount(a.id).catch(reportError); }}>{t("settings.account.loginAgain")}</Button>
          {!failed && <Button aria-label={t("settings.account.cancelLogin", { provider: name, name: a.name })} onClick={() => void api.cancelLogin(a.id).catch(reportError)}>{t("common.cancel")}</Button>}
          {edit}
        </>
      ) : (
        <>
          {a.state.type === "key_missing" && <Button onClick={onRetype}>{t("settings.account.retypeKey")}</Button>}
          <span className="stepper">
            <span className="sub">{t("settings.account.slots")}</span>
            <button type="button" className="ghost" aria-label={t("settings.account.less", { provider: name, name: a.name })} disabled={a.slots <= 1} onClick={() => setSlots(a.slots - 1)}><Icon name="minus" size={16} /></button>
            <span className="n" aria-live="polite">{a.slots}</span>
            <button type="button" className="ghost" aria-label={t("settings.account.more", { provider: name, name: a.name })} disabled={a.slots >= MAX_SLOTS} onClick={() => setSlots(a.slots + 1)}><Icon name="plus" size={16} /></button>
          </span>
          {edit}
          <Button aria-label={t("settings.account.disconnectOf", { provider: name, name: a.name })} onClick={onLeave}>{t("settings.account.disconnect")}</Button>
        </>
      )}
    </div>
  );
}

/** For a browser that did not open: the link is only in memory, never shown as text, and only http(s) opens. */
function LoginLinkHelp({ account: a, link }: { account: Account; link: string }) {
  const t = useT();
  const name = providerName(t, a.provider);
  const copy = () => navigator.clipboard.writeText(link).then(() => showToast(t("settings.login.copied")), reportError);
  return (
    <span className="login-help">
      <span className="sub">{t("settings.login.noBrowser")}</span>
      <Button compact aria-label={t("settings.login.openOf", { provider: name, name: a.name })} onClick={() => openExternal(link)}>{t("settings.login.open")}</Button>
      <Button compact aria-label={t("settings.login.copyOf", { provider: name, name: a.name })} onClick={() => void copy()}>{t("settings.login.copy")}</Button>
    </span>
  );
}

/** A login that ended without a working account stays on screen until the user reads it. A new account is gone by now, so the message carries its name. */
function LoginFailedNotice({ failure: f }: { failure: LoginFailed }) {
  const t = useT();
  const accounts = useAccounts();
  const provider = providerName(t, f.provider);
  const retry = () => {
    getStore().dismissLoginFailure(f.accountId);
    const again = accounts.some((a) => a.id === f.accountId) ? api.loginAccount(f.accountId) : api.connectAccount(f.provider, "subscription", f.name).then(() => undefined);
    again.catch(reportError);
  };
  return (
    <div className="cfg-warn" role="alert">
      <span className="col">
        <span className="lbl">{t("settings.loginFailed.title", { provider, name: f.name })}</span>
        <span className="sub">{t(`settings.loginFailed.${f.reason}`, { cli: t(`settings.cli.${f.provider}`) })}</span>
      </span>
      <div className="row-actions">
        <Button compact aria-label={t("settings.loginFailed.retryOf", { provider, name: f.name })} onClick={retry}>{t("settings.loginFailed.retry")}</Button>
        <Button compact aria-label={t("settings.loginFailed.dismissOf", { provider, name: f.name })} onClick={() => getStore().dismissLoginFailure(f.accountId)}>{t("settings.loginFailed.dismiss")}</Button>
      </div>
    </div>
  );
}

function EditDialog({ account: a, onClose }: { account: Account; onClose: () => void }) {
  const t = useT();
  const [name, setName] = useState(a.name);
  const [color, setColor] = useState<AccountColor | null>(a.color);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const trimmed = name.trim();
  const submit = (e: FormEvent) => {
    e.preventDefault();
    if (!trimmed) return;
    setBusy(true);
    setError(null);
    api.updateAccount(a.id, trimmed, color).then(onClose, (err: unknown) => {
      setBusy(false);
      setError(err instanceof Error ? err.message : String(err));
    });
  };
  return (
    <Dialog onClose={onClose} labelledBy="cfg-edit" onSubmit={submit}>
      <h2 id="cfg-edit" className="h-dlg">{t("settings.edit.title", { provider: providerName(t, a.provider) })}</h2>
      {a.email && <p className="sub ell" style={{ margin: 0 }} title={a.email}>{a.email}</p>}
      <div className="field">
        <label className="lbl" htmlFor="cfg-edit-name">{t("settings.edit.name")}</label>
        <input id="cfg-edit-name" className="input" autoComplete="off" maxLength={MAX_NAME} aria-describedby="cfg-edit-hint" value={name} onChange={(e) => setName(e.target.value)} />
        <span id="cfg-edit-hint" className="sub">{t("settings.edit.nameHint")}</span>
      </div>
      <div className="field">
        <span className="lbl" id="cfg-edit-color">{t("settings.edit.color")}</span>
        <div className="color-grid" role="radiogroup" aria-labelledby="cfg-edit-color">
          {[null, ...ACCOUNT_COLORS].map((c) => (
            <label key={c ?? "none"} className="color-opt">
              <input type="radio" name="account-color" className="radio" checked={color === c} onChange={() => setColor(c)} />
              <AccountMark color={c} />
              <span>{c ? t(`settings.color.${c}`) : t("settings.edit.noColor")}</span>
            </label>
          ))}
        </div>
      </div>
      {error && <p role="alert" style={{ margin: 0, color: "var(--red)" }}>{error}</p>}
      <div className="dlg-actions">
        <Button onClick={onClose}>{t("common.cancel")}</Button>
        <Button type="submit" variant="solid" disabled={busy || !trimmed}>{t("settings.edit.save")}</Button>
      </div>
    </Dialog>
  );
}

function DisconnectDialog({ account: a, onClose }: { account: Account; onClose: () => void }) {
  const t = useT();
  const [busy, setBusy] = useState(false);
  const name = providerName(t, a.provider);
  const go = () => {
    setBusy(true);
    api.disconnectAccount(a.id).then(onClose, (e: unknown) => { setBusy(false); reportError(e); });
  };
  return (
    <Dialog onClose={onClose} labelledBy="cfg-off">
      <h2 id="cfg-off" className="h-dlg"><AccountMark color={a.color} />{t("settings.disconnect.title", { provider: name, name: a.name })}</h2>
      {a.email && <p className="sub ell" style={{ margin: 0 }} title={a.email}>{a.email}</p>}
      <p style={{ margin: 0 }} className="pretty">
        {a.kind === "api_key" ? t("settings.disconnect.apiKey") : t("settings.disconnect.subscription", { cli: t(`settings.cli.${a.provider}`) })}
      </p>
      <div className="dlg-actions">
        <Button onClick={onClose}>{t("common.cancel")}</Button>
        <Button variant="solid" className="danger" disabled={busy} onClick={go}>{t("settings.account.disconnect")}</Button>
      </div>
    </Dialog>
  );
}

function ConnectDialog({ provider, retype, onClose }: { provider: Provider; retype?: Account; onClose: () => void }) {
  const t = useT();
  const accounts = useAccounts();
  const programs = usePrograms();
  const hasCli = !retype && programs.find((p) => p.name === provider)?.path != null;
  const [mode, setMode] = useState<"subscription" | "api_key">(retype || !hasCli ? "api_key" : "subscription");
  const [name, setName] = useState(retype?.name ?? "");
  // The key is never in state: the input is uncontrolled, read once on submit and emptied right away.
  const keyInput = useRef<HTMLInputElement>(null);
  const [hasKey, setHasKey] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const cli = t(`settings.cli.${provider}`);
  const pick = (m: typeof mode) => {
    setMode(m);
    setHasKey(false);
  };

  const submit = (e: FormEvent) => {
    e.preventDefault();
    const typed = name.trim() || t("settings.connect.defaultName", { n: accounts.filter((a) => a.provider === provider).length + 1 });
    if (mode === "subscription") {
      // The login runs in the browser and may take minutes: the account row shows the wait and Cancelar.
      void api.connectAccount(provider, "subscription", typed).catch(reportError);
      onClose();
      return;
    }
    const input = keyInput.current;
    const key = input?.value ?? "";
    if (input) input.value = "";
    setHasKey(false);
    setBusy(true);
    setError(null);
    const saved = retype ? api.setAccountKey(retype.id, key) : api.connectAccount(provider, "api_key", typed, key);
    saved.then(onClose, (err: unknown) => {
      setBusy(false);
      setError(err instanceof Error ? err.message : String(err));
    });
  };

  return (
    <Dialog onClose={onClose} labelledBy="cfg-conn" onSubmit={submit}>
      <h2 id="cfg-conn" className="h-dlg">{t("settings.connect.title", { provider: providerName(t, provider) })}</h2>
      <div className="col" style={{ gap: 10 }}>
        <label className="field" style={{ order: -1 }}>
          <span className="lbl">{t("settings.connect.name")}</span>
          <input className="input" autoComplete="off" value={name} readOnly={!!retype} onChange={(e) => setName(e.target.value)} placeholder={t("settings.connect.namePlaceholder")} />
        </label>
        {!retype && (
          <>
            {hasCli ? (
              <label className="row mode">
                <input type="radio" name="mode" className="radio lg" checked={mode === "subscription"} onChange={() => pick("subscription")} />
                <span><span className="lbl">{t("settings.connect.subscription")}</span><span className="sub">{t("settings.connect.subscriptionHint", { cli })}</span></span>
              </label>
            ) : (
              <p className="sub" style={{ margin: 0 }}>{t("settings.connect.noCli", { cli })}</p>
            )}
            <label className="row mode">
              <input type="radio" name="mode" className="radio lg" checked={mode === "api_key"} onChange={() => pick("api_key")} />
              <span><span className="lbl">{t("settings.connect.apiKey")}</span><span className="sub">{t("settings.connect.apiKeyHint")}</span></span>
            </label>
          </>
        )}
        {mode === "api_key" && (
          <label className="field">
            <span className="lbl">{t("settings.connect.key")}</span>
            <input ref={keyInput} className="input" type="password" autoComplete="off" spellCheck={false} onInput={(e) => setHasKey(e.currentTarget.value !== "")} />
          </label>
        )}
      </div>
      {error && <p role="alert" style={{ margin: 0, color: "var(--red)" }}>{error}</p>}
      <div className="dlg-actions">
        <Button onClick={onClose}>{t("common.cancel")}</Button>
        <Button type="submit" variant="solid" disabled={busy || (mode === "api_key" && !hasKey)}>{mode === "subscription" ? t("settings.connect.openLogin") : t("settings.connect.submit")}</Button>
      </div>
    </Dialog>
  );
}
