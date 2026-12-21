import type { SelectHTMLAttributes } from "react";

export type SelectOption<V extends string> = { value: V; label: string };
type Props<V extends string> = Omit<SelectHTMLAttributes<HTMLSelectElement>, "onChange" | "value"> & {
  value: V;
  options: readonly SelectOption<V>[];
  onChange: (value: V) => void;
  /** Width in px (the settings rows use 150, 170 and 190), or undefined for full width. */
  width?: number;
};

/** A native <select> with the `.input` look. Options are typed, so a value outside them cannot be picked. */
export function Select<V extends string>({ value, options, onChange, width, className, style, ...rest }: Props<V>) {
  return (
    <select
      {...rest}
      className={["input", className].filter(Boolean).join(" ")}
      style={width ? { width, flex: "none", ...style } : style}
      value={value}
      onChange={(e) => {
        const next = options.find((o) => o.value === e.target.value);
        if (next) onChange(next.value);
      }}
    >
      {options.map((o) => (
        <option key={o.value} value={o.value}>{o.label}</option>
      ))}
    </select>
  );
}
