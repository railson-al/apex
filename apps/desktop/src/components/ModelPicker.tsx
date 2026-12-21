import { type CSSProperties, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { accountName, levelHint, levelName, providerName } from "../i18n/describe";
import { type T, useT } from "../i18n";
import type { Account, AccountColor, ModelInfo, Selection } from "../types";
import { AccountMark } from "./AccountMark";
import { useAppRoot } from "./AppRoot";
import { Icon } from "./Icon";

// ---- selection rules (pure, tested)
const modelOf = (account: Account | undefined, id: string): ModelInfo | undefined => account?.models.find((m) => m.id === id);
const withDefaults = (accountId: string, model: ModelInfo, keep: string | null): Selection => ({
  accountId,
  model: model.id,
  effort: keep !== null && model.efforts.includes(keep) ? keep : model.defaultEffort,
});

/** Another account of the same provider keeps model and level when it has them; another provider starts at its first model. */
export function selectAccount(accounts: readonly Account[], current: Selection | null, accountId: string): Selection | undefined {
  const next = accounts.find((a) => a.id === accountId);
  const from = accounts.find((a) => a.id === current?.accountId);
  if (!next) return undefined;
  if (current && from && from.provider === next.provider) {
    const kept = modelOf(next, current.model);
    if (kept) return withDefaults(accountId, kept, current.effort);
  }
  const first = next.models[0];
  return first ? withDefaults(accountId, first, null) : undefined;
}

/** A level the new model does not offer falls back to that model's default. */
export function selectModel(current: Selection, model: ModelInfo): Selection {
  return withDefaults(current.accountId, model, current.effort);
}

export const selectEffort = (current: Selection, effort: string): Selection => ({ ...current, effort });

// ---- labels shared by every button that opens the picker
/** Model name, plus level and (when the provider has several accounts) account name: "Alto, Pessoal". */
export function selectionLabel(t: T, accounts: readonly Account[], sel: Selection | null): { model: string; extra: string } {
  if (!sel) return { model: t("picker.wait"), extra: t("picker.waitHint") };
  const account = accounts.find((a) => a.id === sel.accountId);
  const several = account ? accounts.filter((a) => a.provider === account.provider).length > 1 : false;
  // With two accounts of one nickname the e-mail goes after it, so the line still says which is which.
  const extra = [sel.effort === null ? "" : levelName(t, sel.effort), several && account ? accountName(accounts, account) : ""].filter(Boolean).join(", ");
  return { model: modelOf(account, sel.model)?.name ?? sel.model, extra };
}

/** What the color mark and the tooltip of a selection button need: its account, with the e-mail in the tooltip. */
export function selectionAccount(t: T, accounts: readonly Account[], sel: Selection | null): { color: AccountColor | null; title: string } {
  const account = sel ? accounts.find((a) => a.id === sel.accountId) : undefined;
  if (!account) return { color: null, title: "" };
  return {
    color: account.color,
    title: [providerName(t, account.provider), account.name, account.email].filter(Boolean).join(", "),
  };
}

/** "Opus 5.5, Alto" or "Esperar": the one-line form used on board columns. */
export function selectionSummary(t: T, accounts: readonly Account[], sel: Selection | null): string {
  if (!sel) return t("picker.wait");
  const model = modelOf(accounts.find((a) => a.id === sel.accountId), sel.model)?.name ?? sel.model;
  return sel.effort === null ? model : `${model}, ${levelName(t, sel.effort)}`;
}

function accountUse(t: T, a: Account): string {
  switch (a.state.type) {
    case "ready": return a.inUse > 0 ? t("picker.busy") : t("picker.free");
    case "limited": return t("picker.limited");
    case "disconnected": return t("picker.disconnected");
    case "key_missing": return t("picker.keyMissing");
  }
}

// ---- placement (the prototype's `lugar()`)
const PANEL_HEIGHT_GUESS = 410;
function place(anchor: HTMLElement | null, root: HTMLElement): CSSProperties {
  if (!anchor) return { left: 12, top: "auto", bottom: 92, width: 540, maxHeight: 700 };
  const a = anchor.getBoundingClientRect();
  const z = root.getBoundingClientRect();
  const width = root.offsetWidth || window.innerWidth;
  const scale = z.width / (root.offsetWidth || z.width || 1) || 1; // the window may be zoomed
  const W = Math.min(540, width - 24);
  const H = root.offsetHeight || window.innerHeight;
  const top = (a.top - z.top) / scale;
  const bottom = (a.bottom - z.top) / scale;
  const above = bottom + PANEL_HEIGHT_GUESS > H && top > H - bottom;
  return {
    left: Math.max(12, Math.min((a.left - z.left) / scale, width - W - 12)),
    width: W,
    top: above ? "auto" : bottom + 6,
    bottom: above ? H - top + 6 : "auto",
    maxHeight: (above ? top : H - bottom) - 18,
  };
}

type Props = {
  /** Heading of the model column, also the dialog's name ("Modelo", "Reserva de Searching"). */
  title: string;
  /** Right side of the footer: when the choice takes effect ("Vale na próxima mensagem"). */
  note: string;
  /** Null = no choice yet; with `allowWait` that means "Esperar". */
  value: Selection | null;
  accounts: readonly Account[];
  /** Reserve mode: adds the "Esperar" row. */
  allowWait?: boolean;
  /** The button that opened the picker: the panel opens beside it and focus returns to it on close. */
  anchor: HTMLElement | null;
  onChange: (value: Selection | null) => void;
  onClose: () => void;
  /** "Conectar conta": the caller navigates to Settings, providers. */
  onConnect: () => void;
};

/**
 * Account, model and reasoning level in one popover. Choosing never closes it, so the three
 * columns can be set in a row; Escape, the veil or the opener closes it and focus returns to the opener.
 */
export function ModelPicker({ title, note, value, accounts, allowWait, anchor, onChange, onClose, onConnect }: Props) {
  const t = useT();
  const root = useAppRoot();
  const panel = useRef<HTMLElement>(null);
  const [pos, setPos] = useState<CSSProperties>(() => place(anchor, root));

  // Placed when it opens (and if the opener is attached a moment later), not on every resize: like the prototype.
  useLayoutEffect(() => {
    setPos(place(anchor, root));
  }, [anchor, root]);
  useLayoutEffect(() => panel.current?.focus(), []);

  const close = () => {
    onClose();
    anchor?.focus();
  };
  // With no choice yet the columns show the first account, nothing marked.
  const shown = accounts.find((a) => a.id === value?.accountId) ?? accounts[0];
  const model = value ? modelOf(shown, value.model) : undefined;
  const levelsOf = model ?? shown?.models[0];

  return createPortal(
    <div className="pk-layer">
      <button type="button" tabIndex={-1} className="pk-close" aria-label={t("picker.closeScrim")} onClick={close} />
      <section
        ref={panel}
        className="pk pop rol"
        role="dialog"
        aria-label={title}
        tabIndex={-1}
        style={pos}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            close();
          }
        }}
      >
        <div className="pk-cols">
          <div className="pk-accts">
            <h2>{t("picker.account")}</h2>
            {accounts.map((a) => (
              <button
                key={a.id} type="button" className="row opt" aria-pressed={value?.accountId === a.id}
                onClick={() => {
                  const next = selectAccount(accounts, value, a.id);
                  if (next) onChange(next);
                }}
              >
                <span className="col">
                  <span className="name">{providerName(t, a.provider)}</span>
                  <span className="sub ell"><AccountMark color={a.color} />{a.name}</span>
                  {a.email && <span className="sub ell" title={a.email}>{a.email}</span>}
                </span>
                <span className="use">{accountUse(t, a)}</span>
              </button>
            ))}
            <button type="button" className="pk-connect" onClick={onConnect}>
              <Icon name="plus" size={14} />
              {t("picker.connect")}
            </button>
          </div>
          <div className="pk-models">
            <h2>{title}</h2>
            {allowWait && (
              <button type="button" className="row opt" aria-pressed={value === null} onClick={() => onChange(null)}>
                <span className="col">
                  <span className="name">{t("picker.wait")}</span>
                  <span className="sub">{t("picker.waitHint")}</span>
                </span>
              </button>
            )}
            {shown?.models.map((m) => {
              const on = value?.model === m.id && value.accountId === shown.id;
              return (
                <button
                  key={m.id} type="button" className="row opt" aria-pressed={on}
                  onClick={() => onChange(selectModel(value ?? { accountId: shown.id, model: m.id, effort: null }, m))}
                >
                  <span className="col">
                    <span className="name">{m.name}</span>
                    <span className="sub">{m.description}</span>
                  </span>
                  {on && <span className="tick"><Icon name="check" size={18} /></span>}
                </button>
              );
            })}
          </div>
        </div>
        <div className="pk-foot">
          <div className="pk-foot-head">
            <h2>{t("picker.reasoningOf", { model: levelsOf?.name ?? "" })}</h2>
            <span>{note}</span>
          </div>
          {levelsOf && levelsOf.efforts.length > 0 && (
            // biome-ignore lint/a11y/useSemanticElements: the prototype's segmented control is a styled div, not a fieldset
            <div className="levels" role="group" aria-label={t("picker.reasoning")}>
              {levelsOf.efforts.map((effort) => (
                <button
                  key={effort} type="button" aria-pressed={value?.effort === effort && !!model}
                  onClick={() => onChange(selectEffort(value ?? { accountId: shown?.id ?? "", model: levelsOf.id, effort }, effort))}
                >
                  {levelName(t, effort)}
                </button>
              ))}
            </div>
          )}
          <p className="pk-explain">{value?.effort ? levelHint(t, value.effort) : allowWait && value === null ? t("picker.waitExplain") : ""}</p>
        </div>
      </section>
    </div>,
    root,
  );
}
