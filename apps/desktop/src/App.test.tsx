import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { App } from "./App";
import { setBackend } from "./api";
import { initStore } from "./store";
import { fakeBackend } from "./test/fakeBackend";

afterEach(cleanup);

describe("App", () => {
  it("shows an engine failure with window controls instead of a blank page", async () => {
    const { backend } = fakeBackend({ snapshot: () => Promise.reject(new Error("engine: not ready")) });
    setBackend(backend);
    await initStore(backend).start();
    render(<App />);
    expect((await screen.findByRole("alert")).textContent).toContain("engine: not ready");
    expect(screen.getByRole("button", { name: /Fechar|Close/ })).toBeTruthy();
  });

  it("renders the screens inside the root element, never before it exists", async () => {
    const { backend } = fakeBackend();
    setBackend(backend);
    await initStore(backend).start();
    const { container } = render(<App />);
    expect(container.querySelector(".fx.app")).toBeTruthy();
    expect(await screen.findByRole("main")).toBeTruthy();
  });
});
