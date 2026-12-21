import type { ButtonHTMLAttributes } from "react";

export type ButtonVariant = "solid" | "ghost" | "danger";
type Props = ButtonHTMLAttributes<HTMLButtonElement> & {
  variant?: ButtonVariant;
  /** 36px high with 12px padding, as the "Parar" button. */
  compact?: boolean;
  /** No border until hovered, as "Adicionar conta". */
  quiet?: boolean;
};

/** solid = accent fill (primary action), ghost = outlined, danger = outlined with red text. Defaults to type="button". */
export function Button({ variant = "ghost", compact, quiet, className, type = "button", ...rest }: Props) {
  const cls = [
    "btn",
    variant === "solid" ? "btn-solid solid" : "ghost",
    variant === "danger" && "btn-danger",
    compact && "btn-compact",
    quiet && "btn-quiet",
    className,
  ];
  return <button type={type} className={cls.filter(Boolean).join(" ")} {...rest} />;
}
