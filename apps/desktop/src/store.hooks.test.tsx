import { act, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { initStore, useItem, useThreadItems, useThreads } from "./store";
import { agentItem, fakeBackend } from "./test/fakeBackend";

const renders = { sidebar: 0, list: 0, first: 0, second: 0 };

function Sidebar() {
  renders.sidebar++;
  return <p>{useThreads().length} threads</p>;
}
function Message({ id, slot }: { id: string; slot: "first" | "second" }) {
  renders[slot]++;
  const item = useItem(id);
  return <p data-testid={id}>{item?.body.type === "agent" ? item.body.text : ""}</p>;
}
function Chat() {
  renders.list++;
  const { ids } = useThreadItems("t");
  return <>{ids.map((id, i) => <Message key={id} id={id} slot={i === 0 ? "first" : "second"} />)}</>;
}

describe("store hooks", () => {
  it("a text delta re-renders only its own message", async () => {
    const { backend, emit } = fakeBackend({ threadItems: async () => [agentItem("t", 1, "Hel"), agentItem("t", 2, "other")] });
    const store = initStore(backend);
    await store.start();
    render(<><Sidebar /><Chat /></>);
    await screen.findByTestId("t-2");
    Object.assign(renders, { sidebar: 0, list: 0, first: 0, second: 0 });

    act(() => emit({ type: "text_delta", thread_id: "t", item_id: "t-1", text: "lo" }));
    expect(screen.getByTestId("t-1").textContent).toBe("Hello");
    expect(renders).toEqual({ sidebar: 0, list: 0, first: 1, second: 0 });
  });
});
