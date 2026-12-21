import { cleanup, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { setBackend } from "../../api";
import { createDemoBackend } from "../../api/demo";
import { getStore, initStore } from "../../store";
import { groupThreads } from "./grouping";
import { Sidebar } from "./Sidebar";

afterEach(cleanup);

describe("the account line of a thread card", () => {
  it("shows the account with its color mark and keeps the e-mail in the tooltip", async () => {
    const demo = createDemoBackend({ now: 1_700_000_000_000, search: "?details=all" }); // every card field on
    setBackend(demo);
    const store = initStore(demo);
    await store.start();
    const groups = groupThreads(store.threads, store.projects, "project");
    render(<Sidebar groups={groups} currentId={null} viewOpen={false} onView={() => {}} onOpen={() => {}} onNew={() => {}} />);
    const mine = store.threads.find((t) => t.selection.accountId === "ct");
    if (!mine) throw new Error("fixture: no thread on account ct");
    const card = screen.getByText(mine.title).closest("button") as HTMLElement;
    const row = within(card).getByText("Claude, Trabalho").closest(".tl-det-row") as HTMLElement;
    expect(row.getAttribute("title")).toBe(getStore().accounts.find((a) => a.id === "ct")?.email);
    expect(row.querySelector(".acct-mark")?.getAttribute("data-color")).toBe("purple");
    demo.dispose();
  });
});
