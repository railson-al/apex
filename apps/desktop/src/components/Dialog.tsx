import { type FormEvent, type KeyboardEvent, type ReactNode, useEffect, useRef } from "react";
import { createPortal } from "react-dom";
import { useAppRoot } from "./AppRoot";

const FOCUSABLE = 'button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])';

/** Moves focus into `ref` on mount, keeps Tab inside it, closes on Escape and gives focus back on unmount. */
export function useFocusTrap(ref: { current: HTMLElement | null }, onClose: () => void) {
  const close = useRef(onClose);
  close.current = onClose;
  // biome-ignore lint/correctness/useExhaustiveDependencies: runs once per mount, `ref` is a ref object
  useEffect(() => {
    const node = ref.current;
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    (node?.querySelector<HTMLElement>(FOCUSABLE) ?? node)?.focus();
    return () => {
      if (opener?.isConnected) opener.focus();
    };
  }, []);
  return (e: KeyboardEvent) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      close.current();
    } else if (e.key === "Tab" && ref.current) {
      const items = [...ref.current.querySelectorAll<HTMLElement>(FOCUSABLE)];
      const first = items[0];
      const last = items.at(-1);
      if (!first || !last) return e.preventDefault();
      if (e.shiftKey && (document.activeElement === first || document.activeElement === ref.current)) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault();
        first.focus();
      }
    }
  };
}

type Props = {
  onClose: () => void;
  /** id of the heading that names the dialog. */
  labelledBy: string;
  /** center: modal card. side: panel on the right edge (board task). */
  variant?: "center" | "side";
  /** 560px instead of 480px (center only). */
  wide?: boolean;
  /** Render a <form> (the "new task" dialog) instead of a <section>. */
  onSubmit?: (e: FormEvent<HTMLFormElement>) => void;
  children: ReactNode;
};

/** Modal dialog over the whole window: veil, focus trap, Escape, focus returns to the opener. The veil does not close it. */
export function Dialog({ onClose, labelledBy, variant = "center", wide, onSubmit, children }: Props) {
  const root = useAppRoot();
  const node = useRef<HTMLElement | null>(null);
  const attach = (el: HTMLElement | null) => {
    node.current = el;
  };
  const onKeyDown = useFocusTrap(node, onClose);
  const common = {
    role: "dialog", "aria-modal": true, "aria-labelledby": labelledBy, tabIndex: -1, onKeyDown,
    className: variant === "side" ? "sheet slide" : `dlg rise${wide ? " wide" : ""}`,
  } as const;
  return createPortal(
    // A click on the veil must not move focus out of the dialog (Escape and Tab would stop working).
    // biome-ignore lint/a11y/noStaticElementInteractions: not a control, it only keeps focus where it is
    <div className={variant === "side" ? "scrim end" : "scrim"} onMouseDown={(e) => e.target === e.currentTarget && e.preventDefault()}>
      {onSubmit ? (
        <form {...common} ref={attach} onSubmit={onSubmit}>{children}</form>
      ) : (
        <section {...common} ref={attach}>{children}</section>
      )}
    </div>,
    root,
  );
}
