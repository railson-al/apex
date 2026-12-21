import { useState } from "react";
import { type IconName, Icon } from "./Icon";
import { UpdatesDialog } from "./UpdatesDialog";
import { UsageDialog } from "./UsageDialog";
import { useT } from "../i18n";
import { nav } from "../nav";

type Open = "usage" | "updates" | null;

/**
 * The buttons at the foot of the sidebar (a row) or of the board's rail (a column): settings, how much of each
 * subscription is used, and the program updates. The two windows open from here and nothing in them runs before.
 */
export function FootActions({ layout = "row" }: { layout?: "row" | "rail" }) {
  const t = useT();
  const [open, setOpen] = useState<Open>(null);
  const rail = layout === "rail";
  const button = (name: IconName, label: string, onClick: () => void, expanded?: boolean) => (
    <button
      type="button"
      className={`nav foot-btn${rail ? " rail-link" : ""}`}
      aria-label={label}
      title={label}
      aria-haspopup={expanded === undefined ? undefined : "dialog"}
      aria-expanded={expanded}
      onClick={onClick}
    >
      <Icon name={name} size={rail ? 20 : 18} />
    </button>
  );
  return (
    <>
      <div className={`foot-actions${rail ? " stacked" : ""}`}>
        {button("gear", t("common.settings"), () => nav.openSettings())}
        {button("gauge", t("foot.usage"), () => setOpen("usage"), open === "usage")}
        {button("refresh", t("foot.updates"), () => setOpen("updates"), open === "updates")}
      </div>
      {open === "usage" && <UsageDialog onClose={() => setOpen(null)} />}
      {open === "updates" && <UpdatesDialog onClose={() => setOpen(null)} />}
    </>
  );
}
