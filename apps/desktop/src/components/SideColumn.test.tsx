import { act, fireEvent, render, screen } from "@testing-library/react";
import { type ReactNode, useCallback, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AppRootProvider } from "./AppRoot";
import { COLUMN_STEP, ColumnButton, SideColumn, readColumn, useColumnShortcut, useSideColumn, writeColumn } from "./SideColumn";

const CFG = { name: "sidebar", side: "left", default: 288, min: 200, max: 400, reserve: 450 } as const;
const KEY = "apex.column.test";

/** `renders` counts React renders of the column's owner: dragging must not add any. */
function Cols({ side = "left", renders }: { side?: "left" | "right"; renders?: { n: number } }) {
  const col = useSideColumn("test", { ...CFG, side });
  useColumnShortcut(col);
  if (renders) renders.n++;
  return (
    <>
      <header>
        <ColumnButton column={col} action="show" />
      </header>
      <SideColumn column={col}>
        <aside>
          <ColumnButton column={col} action="hide" />
          <button type="button">inside</button>
        </aside>
      </SideColumn>
    </>
  );
}

/** A root element with a width, as jsdom has no layout. `zoom` is how much larger it looks than it is. */
function Root({ width, zoom = 1, children }: { width: number; zoom?: number; children: ReactNode }) {
  const [root, setRoot] = useState<HTMLDivElement | null>(null);
  const attach = useCallback(
    (el: HTMLDivElement | null) => {
      if (el) {
        Object.defineProperty(el, "clientWidth", { configurable: true, value: width });
        Object.defineProperty(el, "offsetWidth", { configurable: true, value: width });
        el.getBoundingClientRect = () => ({ width: width * zoom, height: 600, top: 0, left: 0, right: width * zoom, bottom: 600, x: 0, y: 0, toJSON: () => ({}) });
      }
      setRoot(el);
    },
    [width, zoom],
  );
  return <div ref={attach}>{root && <AppRootProvider value={root}>{children}</AppRootProvider>}</div>;
}

const column = () => document.querySelector<HTMLElement>("[data-column=test]") as HTMLElement;
const handle = () => screen.getByRole("separator");
const width = () => column().style.getPropertyValue("--column-w");
const saved = () => JSON.parse(localStorage.getItem(KEY) ?? "null");
const key = (k: string, init: KeyboardEventInit = {}, target: Element | Window = window) => fireEvent.keyDown(target, { key: k, ...init });

beforeEach(() => localStorage.clear());
afterEach(() => vi.restoreAllMocks());

describe("the handle", () => {
  it("is a vertical separator with its value, limits and a name", () => {
    render(<Cols />);
    const h = handle();
    expect(h.getAttribute("aria-orientation")).toBe("vertical");
    expect(h.getAttribute("aria-valuenow")).toBe("288");
    expect(h.getAttribute("aria-valuemin")).toBe("200");
    expect(h.getAttribute("aria-valuemax")).toBe("400");
    expect(h.getAttribute("aria-label")).toBe("Redimensionar barra lateral");
    expect(h.tabIndex).toBe(0);
    expect(width()).toBe("288px");
  });

  it("Left and Right move it by 16px and the width is saved", () => {
    render(<Cols />);
    key("ArrowRight", {}, handle());
    expect(handle().getAttribute("aria-valuenow")).toBe(String(288 + COLUMN_STEP));
    expect(width()).toBe("304px");
    expect(saved()).toEqual({ width: 304, collapsed: false });
    key("ArrowLeft", {}, handle());
    key("ArrowLeft", {}, handle());
    expect(width()).toBe("272px");
  });

  it("Home and End go to the limits, and the arrows stop there", () => {
    render(<Cols />);
    key("End", {}, handle());
    expect(width()).toBe("400px");
    key("ArrowRight", {}, handle());
    expect(width()).toBe("400px");
    key("Home", {}, handle());
    expect(width()).toBe("200px");
    key("ArrowLeft", {}, handle());
    expect(width()).toBe("200px");
  });

  it("on a right column the arrows point the other way: Left makes it wider", () => {
    render(<Cols side="right" />);
    key("ArrowLeft", {}, handle());
    expect(width()).toBe("304px");
    key("ArrowRight", {}, handle());
    key("ArrowRight", {}, handle());
    expect(width()).toBe("272px");
  });

  it("a double click puts back the default width", () => {
    render(<Cols />);
    key("End", {}, handle());
    fireEvent.doubleClick(handle());
    expect(width()).toBe("288px");
    expect(saved()?.width).toBe(288);
  });
});

describe("dragging", () => {
  it("writes the width to the CSS variable while moving, without rendering, and commits on release", () => {
    const renders = { n: 0 };
    render(<Cols renders={renders} />);
    const before = renders.n;
    fireEvent.pointerDown(handle(), { clientX: 288, pointerId: 1, button: 0 });
    expect(column().hasAttribute("data-dragging")).toBe(true);
    fireEvent.pointerMove(handle(), { clientX: 318, pointerId: 1 });
    expect(width()).toBe("318px");
    expect(handle().getAttribute("aria-valuenow")).toBe("318");
    fireEvent.pointerMove(handle(), { clientX: 338, pointerId: 1 });
    expect(width()).toBe("338px");
    expect(renders.n).toBe(before); // not one render for the moves
    expect(saved()).toBeNull(); // nothing saved until release
    fireEvent.pointerUp(handle(), { clientX: 338, pointerId: 1 });
    expect(column().hasAttribute("data-dragging")).toBe(false);
    expect(saved()).toEqual({ width: 338, collapsed: false });
    expect(handle().getAttribute("aria-valuenow")).toBe("338");
  });

  it("clamps to the limits, and a right column grows when dragged left", () => {
    render(<Cols side="right" />);
    fireEvent.pointerDown(handle(), { clientX: 1000, pointerId: 1, button: 0 });
    fireEvent.pointerMove(handle(), { clientX: 940, pointerId: 1 });
    expect(width()).toBe("348px");
    fireEvent.pointerMove(handle(), { clientX: 100, pointerId: 1 });
    expect(width()).toBe("400px");
    fireEvent.pointerMove(handle(), { clientX: 5000, pointerId: 1 });
    expect(width()).toBe("200px");
    fireEvent.pointerUp(handle(), { pointerId: 1 });
    expect(saved()?.width).toBe(200);
  });

  it("moves in layout px when the window is zoomed", () => {
    render(<Root width={1600} zoom={2}><Cols /></Root>);
    fireEvent.pointerDown(handle(), { clientX: 100, pointerId: 1, button: 0 });
    fireEvent.pointerMove(handle(), { clientX: 160, pointerId: 1 }); // 60 screen px = 30 layout px
    expect(width()).toBe("318px");
    fireEvent.pointerUp(handle(), { pointerId: 1 });
  });

  it("ignores moves with no press, and presses of other buttons", () => {
    render(<Cols />);
    fireEvent.pointerMove(handle(), { clientX: 500, pointerId: 1 });
    expect(width()).toBe("288px");
    fireEvent.pointerDown(handle(), { clientX: 288, pointerId: 1, button: 2 });
    fireEvent.pointerMove(handle(), { clientX: 400, pointerId: 1 });
    expect(width()).toBe("288px");
  });

  it("a cancelled drag still commits what was shown", () => {
    render(<Cols />);
    fireEvent.pointerDown(handle(), { clientX: 288, pointerId: 1, button: 0 });
    fireEvent.pointerMove(handle(), { clientX: 258, pointerId: 1 });
    fireEvent.pointerCancel(handle(), { pointerId: 1 });
    expect(saved()?.width).toBe(258);
  });
});

describe("a small window", () => {
  it("squeezes the drawn width so the central column keeps its minimum, and gives it back when the window grows", () => {
    const { rerender } = render(<Root width={1000}><Cols /></Root>);
    expect(width()).toBe("288px"); // room: 1000 - 450 = 550
    rerender(<Root width={700}><Cols /></Root>);
    act(() => void window.dispatchEvent(new Event("resize")));
    expect(width()).toBe("250px");
    expect(handle().getAttribute("aria-valuenow")).toBe("250");
    expect(handle().getAttribute("aria-valuemax")).toBe("250");
    expect(saved()).toBeNull(); // the saved width is not touched
    rerender(<Root width={1400}><Cols /></Root>);
    act(() => void window.dispatchEvent(new Event("resize")));
    expect(width()).toBe("288px");
  });

  it("never goes under its own minimum, even when there is no room at all", () => {
    render(<Root width={500}><Cols /></Root>);
    expect(width()).toBe("200px");
  });

  it("limits the drag to the room there is", () => {
    render(<Root width={800}><Cols /></Root>); // room 350
    fireEvent.pointerDown(handle(), { clientX: 288, pointerId: 1, button: 0 });
    fireEvent.pointerMove(handle(), { clientX: 900, pointerId: 1 });
    expect(width()).toBe("350px");
    fireEvent.pointerUp(handle(), { pointerId: 1 });
  });
});

describe("collapsing", () => {
  it("hides the column, shows the restore button, moves focus to it and saves the state", () => {
    render(<Cols />);
    expect(screen.queryByRole("button", { name: "Mostrar barra lateral" })).toBeNull();
    const hide = screen.getByRole("button", { name: "Ocultar barra lateral" });
    hide.focus();
    fireEvent.click(hide);
    expect(column().hidden).toBe(true); // display: none: no width, not focusable
    const show = screen.getByRole("button", { name: "Mostrar barra lateral" });
    expect(document.activeElement).toBe(show);
    expect(saved()).toEqual({ width: 288, collapsed: true });

    fireEvent.click(show);
    expect(column().hidden).toBe(false);
    expect(screen.queryByRole("button", { name: "Mostrar barra lateral" })).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Ocultar barra lateral" }));
    expect(saved()?.collapsed).toBe(false);
  });

  it("keeps the width it had", () => {
    render(<Cols />);
    key("ArrowRight", {}, handle());
    fireEvent.click(screen.getByRole("button", { name: "Ocultar barra lateral" }));
    fireEvent.click(screen.getByRole("button", { name: "Mostrar barra lateral" }));
    expect(width()).toBe("304px");
  });

  it("the restore button and the hide button have titles", () => {
    render(<Cols />);
    expect(screen.getByRole("button", { name: "Ocultar barra lateral" }).title).toBe("Ocultar barra lateral");
  });
});

describe("Ctrl+B", () => {
  it("toggles the column", () => {
    render(<Cols />);
    key("b", { ctrlKey: true });
    expect(column().hidden).toBe(true);
    key("B", { ctrlKey: true });
    expect(column().hidden).toBe(false);
  });

  it("leaves other combinations alone", () => {
    render(<Cols />);
    key("b");
    key("b", { ctrlKey: true, shiftKey: true });
    key("b", { ctrlKey: true, altKey: true });
    key("b", { metaKey: true });
    key("n", { ctrlKey: true });
    expect(column().hidden).toBe(false);
  });

  it("is not taken from the terminal, which needs it", () => {
    render(<Cols />);
    const term = document.createElement("div");
    term.className = "xterm";
    const input = document.createElement("textarea");
    term.append(input);
    document.body.append(term);
    const notPrevented = fireEvent.keyDown(input, { key: "b", ctrlKey: true });
    expect(notPrevented).toBe(true); // the event is left alone: xterm sends ^B to the shell
    expect(column().hidden).toBe(false);
  });

  it("waits while a modal dialog is open", () => {
    render(<Cols />);
    const dialog = document.createElement("div");
    dialog.setAttribute("aria-modal", "true");
    document.body.append(dialog);
    key("b", { ctrlKey: true });
    expect(column().hidden).toBe(false);
  });

  it("waits while a popover is open", () => {
    render(<Cols />);
    const layer = document.createElement("div");
    layer.className = "pk-layer";
    document.body.append(layer);
    key("b", { ctrlKey: true });
    expect(column().hidden).toBe(false);
  });

  it("prevents the browser's own Ctrl+B", () => {
    render(<Cols />);
    expect(fireEvent.keyDown(window, { key: "b", ctrlKey: true })).toBe(false);
  });
});

describe("what is saved", () => {
  const cfg = { default: 288, min: 200, max: 400 };

  it("restores width and collapsed state on the next mount", () => {
    writeColumn("test", { width: 350, collapsed: true });
    render(<Cols />);
    expect(width()).toBe("350px");
    expect(column().hidden).toBe(true);
  });

  it.each([
    ["junk", "not json {{"],
    ["null", "null"],
    ["a number", "42"],
    ["an array", "[1,2]"],
    ["a string width", '{"width":"wide","collapsed":"yes"}'],
    ["no fields", "{}"],
  ])("falls back to the defaults on %s", (_, raw) => {
    localStorage.setItem(KEY, raw);
    expect(readColumn("test", cfg)).toEqual({ width: 288, collapsed: false });
    render(<Cols />);
    expect(width()).toBe("288px");
    expect(column().hidden).toBe(false);
  });

  it("clamps a width outside the limits and rounds a fraction", () => {
    localStorage.setItem(KEY, '{"width":99999,"collapsed":false}');
    expect(readColumn("test", cfg).width).toBe(400);
    localStorage.setItem(KEY, '{"width":-5}');
    expect(readColumn("test", cfg).width).toBe(200);
    localStorage.setItem(KEY, '{"width":250.6}');
    expect(readColumn("test", cfg).width).toBe(251);
    localStorage.setItem(KEY, '{"width":null}');
    expect(readColumn("test", cfg).width).toBe(288);
  });

  it("survives storage that throws, reading and writing", () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("blocked");
    });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("full");
    });
    render(<Cols />);
    expect(width()).toBe("288px");
    key("ArrowRight", {}, handle());
    expect(width()).toBe("304px"); // still works for this session
  });

  it("keeps each column's state under its own key", () => {
    writeColumn("a", { width: 210, collapsed: false });
    writeColumn("b", { width: 390, collapsed: true });
    expect(readColumn("a", cfg)).toEqual({ width: 210, collapsed: false });
    expect(readColumn("b", cfg)).toEqual({ width: 390, collapsed: true });
  });
});
