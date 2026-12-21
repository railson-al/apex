import { fireEvent, screen, within } from "@testing-library/react";

/** Opens a dropdown and picks the row with this text: what a user does with the mouse. */
export function choose(combo: HTMLElement, label: string | RegExp): void {
  fireEvent.click(combo);
  const list = screen.getByRole("listbox");
  fireEvent.click(within(list).getByRole("option", { name: label }));
}
