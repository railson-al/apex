import { fireEvent, render, screen, within } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { Dialog } from "./Dialog";
import { Dropdown, type DropdownAction, type DropdownOption } from "./Dropdown";

const FRUIT: DropdownOption<string>[] = [
  { value: "apple", label: "Apple", hint: "Crunchy" },
  { value: "apricot", label: "Apricot", disabled: true },
  { value: "banana", label: "Banana", mark: <i data-testid="mark" />, separator: true },
  { value: "cherry", label: "Cherry" },
  { value: "figo", label: "Figo" },
  { value: "acai", label: "Açaí" },
];

type Extra = { options?: DropdownOption<string>[]; actions?: DropdownAction[]; search?: boolean; initial?: string };
/** Keeps the value in state, as a screen does. `changes` records what onChange received. */
function Harness({ options = FRUIT, actions, search, initial = "apple", changes }: Extra & { changes: string[] }) {
  const [value, setValue] = useState(initial);
  return (
    <Dropdown
      aria-label="Fruit"
      value={value}
      options={options}
      actions={actions}
      search={search}
      onChange={(v) => {
        changes.push(v);
        setValue(v);
      }}
    />
  );
}

function setup(extra: Extra = {}) {
  const changes: string[] = [];
  render(<Harness {...extra} changes={changes} />);
  return { changes, combo: screen.getByRole("combobox", { name: "Fruit" }) };
}
const listbox = () => screen.getByRole("listbox", { name: "Fruit" });
const option = (name: string | RegExp) => within(listbox()).getByRole("option", { name });
const key = (el: Element, k: string, init: KeyboardEventInit = {}) => fireEvent.keyDown(el, { key: k, ...init });
const active = (combo: HTMLElement) => document.getElementById(combo.getAttribute("aria-activedescendant") ?? "")?.textContent ?? null;

describe("Dropdown with the mouse", () => {
  it("shows the value, opens a listbox of options and marks the selected one", () => {
    const { combo } = setup();
    expect(combo.textContent).toBe("Apple");
    expect(combo.getAttribute("aria-haspopup")).toBe("listbox");
    expect(combo.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByRole("listbox")).toBeNull();

    fireEvent.click(combo);
    expect(combo.getAttribute("aria-expanded")).toBe("true");
    expect(combo.getAttribute("aria-controls")).toBe(listbox().id);
    expect(screen.getAllByRole("option")).toHaveLength(FRUIT.length);
    expect(option(/^Apple/).getAttribute("aria-selected")).toBe("true");
    expect(option("Cherry").getAttribute("aria-selected")).toBe("false");
    expect(option(/^Apple/).textContent).toContain("Crunchy"); // the second line
    expect(within(option("Banana")).getByTestId("mark")).toBeTruthy(); // the leading mark
  });

  it("picks an option, closes and gives focus back to the button", () => {
    const { combo, changes } = setup();
    combo.focus();
    fireEvent.click(combo);
    fireEvent.click(option("Cherry"));
    expect(changes).toEqual(["cherry"]);
    expect(combo.textContent).toBe("Cherry");
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(document.activeElement).toBe(combo);
  });

  it("picking the current value closes without a change", () => {
    const { combo, changes } = setup();
    fireEvent.click(combo);
    fireEvent.click(option(/^Apple/));
    expect(changes).toEqual([]);
    expect(screen.queryByRole("listbox")).toBeNull();
  });

  it("closes on a click outside, and on a second click of the button, without a change", () => {
    const { combo, changes } = setup();
    fireEvent.click(combo);
    fireEvent.mouseDown(document.querySelector(".dd-layer .pk-close") as Element);
    expect(screen.queryByRole("listbox")).toBeNull();
    fireEvent.click(combo);
    fireEvent.click(combo);
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(changes).toEqual([]);
  });

  it("does not pick a disabled option", () => {
    const { combo, changes } = setup();
    fireEvent.click(combo);
    expect(option("Apricot").getAttribute("aria-disabled")).toBe("true");
    fireEvent.click(option("Apricot"));
    expect(changes).toEqual([]);
    expect(screen.getByRole("listbox")).toBeTruthy(); // still open
  });

  it("draws a rule above a row that asks for one, and the placeholder when the value is none of the options", () => {
    const { combo } = setup({ initial: "nothing" });
    expect(combo.textContent).toBe("");
    fireEvent.click(combo);
    const rules = listbox().querySelectorAll("hr");
    expect(rules).toHaveLength(1);
    expect(rules[0]?.nextElementSibling?.textContent).toBe("Banana");
  });

  it("opens in the app root, not where the button is", () => {
    const root = document.createElement("div");
    document.body.append(root);
    render(<Dropdown aria-label="Fruit" value="apple" options={FRUIT} onChange={() => {}} />, { container: root });
    fireEvent.click(screen.getByRole("combobox"));
    expect(root.contains(listbox())).toBe(false);
    expect(document.body.contains(listbox())).toBe(true);
  });
});

describe("Dropdown with the keyboard", () => {
  it("ArrowDown opens on the selected option; arrows move, skip disabled rows and stop at the ends", () => {
    const { combo, changes } = setup();
    combo.focus();
    key(combo, "ArrowDown");
    expect(combo.getAttribute("aria-expanded")).toBe("true");
    expect(document.activeElement).toBe(combo); // focus stays on the button
    expect(active(combo)).toContain("Apple");
    key(combo, "ArrowDown");
    expect(active(combo)).toContain("Banana"); // Apricot is disabled
    key(combo, "ArrowUp");
    expect(active(combo)).toContain("Apple");
    key(combo, "ArrowUp");
    expect(active(combo)).toContain("Apple");
    key(combo, "End");
    expect(active(combo)).toContain("Açaí");
    key(combo, "ArrowDown");
    expect(active(combo)).toContain("Açaí");
    key(combo, "Home");
    expect(active(combo)).toContain("Apple");
    expect(changes).toEqual([]);
  });

  it("Enter and Space pick the active option and close", () => {
    const { combo, changes } = setup();
    combo.focus();
    key(combo, "Enter");
    key(combo, "End");
    key(combo, "Enter");
    expect(changes).toEqual(["acai"]);
    expect(screen.queryByRole("listbox")).toBeNull();
    key(combo, " ");
    key(combo, "ArrowUp");
    key(combo, " ");
    expect(changes).toEqual(["acai", "figo"]);
    expect(document.activeElement).toBe(combo);
  });

  it("Space on the button does not click it again when the key comes up", () => {
    const { combo } = setup();
    combo.focus();
    key(combo, " ");
    expect(fireEvent.keyUp(combo, { key: " " })).toBe(false); // default prevented: no synthetic click
  });

  it("Escape closes the menu and keeps focus on the button; Tab closes and changes nothing", () => {
    const { combo, changes } = setup();
    combo.focus();
    key(combo, "ArrowDown");
    key(combo, "ArrowDown");
    key(combo, "Escape");
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(document.activeElement).toBe(combo);
    key(combo, "ArrowDown");
    key(combo, "ArrowDown");
    key(combo, "Tab");
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(changes).toEqual([]);
  });

  it("typing jumps to the next label that starts with it, ignoring case and accents", () => {
    const { combo } = setup();
    combo.focus();
    key(combo, "ArrowDown");
    key(combo, "c");
    expect(active(combo)).toContain("Cherry");
    key(combo, "a"); // "ca": nothing, the active row stays
    expect(active(combo)).toContain("Cherry");
    key(combo, "Home");
    key(combo, "b");
    expect(active(combo)).toContain("Banana");
    // a pause (the buffer expires) starts a new word
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(Date.now() + 5_000);
    key(combo, "a");
    key(combo, "c");
    expect(active(combo)).toContain("Açaí");
    vi.useRealTimers();
  });

  it("typing on the closed button opens the menu on a match", () => {
    const { combo } = setup();
    combo.focus();
    key(combo, "f");
    expect(combo.getAttribute("aria-expanded")).toBe("true");
    expect(active(combo)).toContain("Figo");
  });

  it("the same letter again cycles through the labels that start with it", () => {
    const { combo } = setup({ options: [{ value: "a1", label: "Alfa" }, { value: "a2", label: "Alto" }, { value: "b", label: "Beta" }], initial: "a1" });
    combo.focus();
    key(combo, "ArrowDown");
    key(combo, "a");
    expect(active(combo)).toContain("Alto");
    key(combo, "a");
    expect(active(combo)).toContain("Alfa");
  });

  it("does not react to Ctrl or Alt combinations while typing", () => {
    const { combo } = setup();
    combo.focus();
    key(combo, "ArrowDown");
    key(combo, "c", { ctrlKey: true });
    expect(active(combo)).toContain("Apple");
  });
});

describe("Dropdown action rows", () => {
  it("runs the callback, closes, and does not become the value", () => {
    const onSelect = vi.fn();
    const { combo, changes } = setup({ actions: [{ label: "Add project…", onSelect }] });
    fireEvent.click(combo);
    expect(listbox().querySelectorAll("hr")).toHaveLength(2); // before Banana and before the action
    fireEvent.click(option("Add project…"));
    expect(onSelect).toHaveBeenCalledTimes(1);
    expect(changes).toEqual([]);
    expect(combo.textContent).toBe("Apple");
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(document.activeElement).toBe(combo);
  });

  it("is reachable and runnable from the keyboard", () => {
    const onSelect = vi.fn();
    const { combo, changes } = setup({ actions: [{ label: "Add project…", onSelect }] });
    combo.focus();
    key(combo, "ArrowDown");
    key(combo, "End");
    expect(active(combo)).toContain("Add project");
    key(combo, "Enter");
    expect(onSelect).toHaveBeenCalledTimes(1);
    expect(changes).toEqual([]);
  });
});

describe("Dropdown with a search field", () => {
  it("moves focus to the field, filters ignoring case and accents, and keeps the actions", () => {
    const onSelect = vi.fn();
    const { combo } = setup({ search: true, actions: [{ label: "Add project…", onSelect }] });
    fireEvent.click(combo);
    const field = screen.getByRole("searchbox", { name: "Buscar" });
    expect(document.activeElement).toBe(field);
    fireEvent.change(field, { target: { value: "ACA" } });
    expect(within(listbox()).getAllByRole("option").map((o) => o.textContent)).toEqual(["Açaí", "Add project…"]);
    fireEvent.change(field, { target: { value: "zzz" } });
    expect(within(listbox()).getAllByRole("option").map((o) => o.textContent)).toEqual(["Add project…"]);
  });

  it("says when nothing matches", () => {
    const { combo } = setup({ search: true });
    fireEvent.click(combo);
    fireEvent.change(screen.getByRole("searchbox"), { target: { value: "zzz" } });
    expect(screen.queryAllByRole("option")).toHaveLength(0);
    expect(within(listbox()).getByText("Nada encontrado")).toBeTruthy();
  });

  it("arrows move through the matches, Enter picks and focus returns to the button", () => {
    const { combo, changes } = setup({ search: true });
    fireEvent.click(combo);
    const field = screen.getByRole("searchbox");
    fireEvent.change(field, { target: { value: "a" } });
    expect(field.getAttribute("aria-activedescendant")).toBe(option(/^Apple/).id);
    key(field, "ArrowDown");
    expect(field.getAttribute("aria-activedescendant")).toBe(option("Banana").id); // Apricot is disabled
    key(field, "Enter");
    expect(changes).toEqual(["banana"]);
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(document.activeElement).toBe(combo);
  });

  it("Escape in the field closes the menu, Home and End are left to the caret", () => {
    const { combo, changes } = setup({ search: true });
    fireEvent.click(combo);
    const field = screen.getByRole("searchbox");
    expect(fireEvent.keyDown(field, { key: "End" })).toBe(true); // not prevented
    key(field, "Escape");
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(document.activeElement).toBe(combo);
    expect(changes).toEqual([]);
  });

  it("starts with no filter each time it opens", () => {
    const { combo } = setup({ search: true });
    fireEvent.click(combo);
    fireEvent.change(screen.getByRole("searchbox"), { target: { value: "ch" } });
    key(screen.getByRole("searchbox"), "Escape");
    fireEvent.click(combo);
    expect((screen.getByRole("searchbox") as HTMLInputElement).value).toBe("");
    expect(screen.getAllByRole("option")).toHaveLength(FRUIT.length);
  });

  it("filters a long list without drawing everything twice", () => {
    const many = Array.from({ length: 600 }, (_, i) => ({ value: `b${i}`, label: `feature/branch-${i}` }));
    const { combo } = setup({ options: many, search: true, initial: "b0" });
    fireEvent.click(combo);
    expect(screen.getAllByRole("option")).toHaveLength(600);
    fireEvent.change(screen.getByRole("searchbox"), { target: { value: "branch-59" } });
    expect(screen.getAllByRole("option")).toHaveLength(11); // 59 and 590-599
  });
});

function Host() {
  const [open, setOpen] = useState(true);
  return open ? (
    <Dialog labelledBy="h" onClose={() => setOpen(false)}>
      <h2 id="h">Title</h2>
      <label htmlFor="f">Fruit label</label>
      <Dropdown id="f" value="apple" options={FRUIT} onChange={() => {}} />
      <button type="button">last</button>
    </Dialog>
  ) : null;
}

describe("Dropdown inside a dialog", () => {
  it("Escape closes only the menu; the next Escape closes the dialog", () => {
    render(<Host />);
    const combo = screen.getByRole("combobox", { name: "Fruit label" });
    combo.focus();
    key(combo, "ArrowDown");
    expect(screen.getByRole("listbox")).toBeTruthy();
    key(combo, "Escape");
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(screen.getByRole("dialog", { name: "Title" })).toBeTruthy();
    expect(document.activeElement).toBe(combo);
    key(combo, "Escape");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("Escape in the search field also leaves the dialog open", () => {
    render(
      <Dialog labelledBy="h" onClose={() => {}}>
        <h2 id="h">Title</h2>
        <Dropdown aria-label="Fruit" search value="apple" options={FRUIT} onChange={() => {}} />
      </Dialog>,
    );
    const combo = screen.getByRole("combobox", { name: "Fruit" });
    fireEvent.click(combo);
    key(screen.getByRole("searchbox"), "Escape");
    expect(screen.getByRole("dialog", { name: "Title" })).toBeTruthy();
  });

  it("is named by its <label>, and the list is named like the button", () => {
    render(<Host />);
    const combo = screen.getByRole("combobox", { name: "Fruit label" });
    fireEvent.click(combo);
    expect(screen.getByRole("listbox", { name: "Fruit label" })).toBeTruthy();
  });

  it("Tab from the last control still wraps inside the dialog after the menu closed with Tab", () => {
    render(<Host />);
    const combo = screen.getByRole("combobox", { name: "Fruit label" });
    combo.focus();
    key(combo, "ArrowDown");
    key(combo, "Tab");
    expect(screen.queryByRole("listbox")).toBeNull();
    expect(document.activeElement).toBe(combo);
    const last = screen.getByText("last");
    last.focus();
    key(last, "Tab");
    expect(document.activeElement).toBe(combo);
  });
});

describe("Dropdown, disabled", () => {
  it("does not open", () => {
    render(<Dropdown aria-label="Fruit" disabled value="apple" options={FRUIT} onChange={() => {}} />);
    fireEvent.click(screen.getByRole("combobox"));
    expect(screen.queryByRole("listbox")).toBeNull();
  });
});
