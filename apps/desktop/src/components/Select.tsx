import { Dropdown, type DropdownOption } from "./Dropdown";

export type SelectOption<V extends string> = DropdownOption<V>;
type Props<V extends string> = {
  value: V;
  options: readonly SelectOption<V>[];
  onChange: (value: V) => void;
  /** Width in px (the settings rows use 150, 170 and 190), or undefined for full width. */
  width?: number;
  id?: string;
  "aria-label"?: string;
};

/** A dropdown with the `.input` look, for forms and settings rows. Options are typed, so a value outside them cannot be picked. */
export function Select<V extends string>(props: Props<V>) {
  return <Dropdown {...props} className="input" />;
}
