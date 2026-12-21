import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { setBackend } from "../api";
import { initStore } from "../store";
import { fakeBackend } from "../test/fakeBackend";
import TerminalView from "./TerminalView";

const written: string[] = [];
const themes: unknown[] = [];
vi.mock("@xterm/xterm", () => ({
  Terminal: class {
    cols = 80;
    rows = 24;
    options: Record<string, unknown> = {};
    constructor(o: { theme: unknown }) { themes.push(o.theme); }
    loadAddon() {}
    open() {}
    write(d: string) { written.push(d); }
    onData() { return { dispose() {} }; }
    attachCustomKeyEventHandler() {}
    dispose() {}
  },
}));
vi.mock("@xterm/addon-fit", () => ({ FitAddon: class { fit() {} } }));
vi.mock("@xterm/xterm/css/xterm.css", () => ({}));

afterEach(() => {
  cleanup();
  written.length = 0;
});

describe("TerminalView", () => {
  it("keeps output that arrives before terminalOpen resolves, and ignores other terminals", async () => {
    vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
    const { backend, emit } = fakeBackend();
    let resolveOpen: (id: string) => void = () => {};
    backend.terminalOpen = () => new Promise((r) => { resolveOpen = r; });
    const close = vi.spyOn(backend, "terminalClose");
    setBackend(backend);
    await initStore(backend).start();
    const view = render(<div className="fx"><TerminalView threadId="pix" /></div>);
    act(() => {
      emit({ type: "terminal_output", terminal_id: "t1", data: "early " });
      emit({ type: "terminal_output", terminal_id: "other", data: "not mine" });
    });
    await act(async () => resolveOpen("t1"));
    act(() => emit({ type: "terminal_output", terminal_id: "t1", data: "late" }));
    expect(written).toEqual(["early ", "late"]);
    view.unmount();
    expect(close).toHaveBeenCalledWith("t1");
    vi.unstubAllGlobals();
  });

  it("says the terminal ended and opens a new one on request", async () => {
    vi.stubGlobal("ResizeObserver", class { observe() {} disconnect() {} });
    const { backend, emit } = fakeBackend();
    let n = 0;
    backend.terminalOpen = async () => `t${++n}`;
    const close = vi.spyOn(backend, "terminalClose");
    setBackend(backend);
    await initStore(backend).start();
    const view = render(<div className="fx"><TerminalView threadId="pix" /></div>);
    await act(async () => {});
    expect(screen.queryByText("Terminal encerrado")).toBeNull();
    act(() => emit({ type: "terminal_closed", terminal_id: "other" }));
    expect(screen.queryByText("Terminal encerrado")).toBeNull();
    act(() => emit({ type: "terminal_closed", terminal_id: "t1" }));
    expect(screen.getByText("Terminal encerrado")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Abrir de novo" }));
    await act(async () => {});
    expect(screen.queryByText("Terminal encerrado")).toBeNull();
    expect(n).toBe(2);
    expect(close).not.toHaveBeenCalledWith("t1"); // the shell is already gone
    view.unmount();
    expect(close).toHaveBeenCalledWith("t2");
    vi.unstubAllGlobals();
  });
});
