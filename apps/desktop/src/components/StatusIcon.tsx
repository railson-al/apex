import type { Status } from "../types";
import { Icon, type IconName } from "./Icon";

const ICON: Record<Status, IconName> = { running: "running", needs_you: "needsYou", queued: "queued", done: "done", failed: "failed" };
export const STATUS_COLOR: Record<Status, string> = {
  running: "var(--acc)", needs_you: "var(--warn)", queued: "var(--mute)", done: "var(--mute)", failed: "var(--red)",
};

/** The status circle of a thread or task. Only "running" spins. `size` is 16 in the sidebar, 15 on board cards. */
export function StatusIcon({ status, size = 16 }: { status: Status; size?: number }) {
  return (
    <span
      className={status === "running" ? "sicon spin" : "sicon"}
      style={{ width: size, height: size, color: STATUS_COLOR[status] }}
    >
      <Icon name={ICON[status]} size={size} />
    </span>
  );
}
