import { beforeEach, describe, expect, it, vi } from "vitest";
import { PAGE_SIZE, createStore } from "./store";
import { agentItem, fakeBackend } from "./test/fakeBackend";
import type { Item, Snapshot, Thread } from "./types";

async function started(over?: Parameters<typeof fakeBackend>[0]) {
  const fake = fakeBackend(over);
  const store = createStore(fake.backend);
  await store.start();
  return { ...fake, store };
}

describe("store: snapshot and events", () => {
  it("loads the snapshot and applies thread, project and account events", async () => {
    const { store, emit } = await started();
    expect(store.status).toBe("ready");
    expect(store.threads).toHaveLength(13);
    const pix = store.thread("pix") as Thread;

    const seen = vi.fn();
    store.on("thread:pix")(seen);
    emit({ type: "thread", thread: { ...pix, title: "Renamed" } });
    expect(store.thread("pix")?.title).toBe("Renamed");
    expect(seen).toHaveBeenCalledTimes(1);
    expect(store.threads).toHaveLength(13);

    emit({ type: "thread_removed", thread_id: "pix" });
    expect(store.thread("pix")).toBeUndefined();
    expect(store.threads).toHaveLength(12);

    const before = store.accounts.length;
    emit({ type: "account_removed", account_id: "cp" });
    expect(store.accounts).toHaveLength(before - 1);
  });

  it("wakes only the keys an event touches", async () => {
    const { store, emit } = await started();
    const sidebar = vi.fn();
    const other = vi.fn();
    store.on("threads")(sidebar);
    store.on("thread:filtro")(other);
    emit({ type: "thread", thread: { ...(store.thread("pix") as Thread), title: "x" } });
    expect(sidebar).toHaveBeenCalledTimes(1);
    expect(other).not.toHaveBeenCalled();
  });

  it("skips an unknown event type without throwing", async () => {
    const { store, emit } = await started();
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    expect(() => emit({ type: "from_the_future" } as never)).not.toThrow();
    expect(warn).toHaveBeenCalledWith(expect.stringContaining("unknown core event"), "from_the_future");
    expect(store.threads).toHaveLength(13);
    warn.mockRestore();
  });

  it("reports a failed snapshot", async () => {
    const { store } = await started({ snapshot: () => Promise.reject(new Error("no engine")) });
    expect(store.status).toBe("error");
    expect(store.error).toBe("no engine");
  });
});

describe("store: items and text deltas", () => {
  it("loads the newest page on demand and upserts item events", async () => {
    const { store, emit } = await started();
    await store.loadItems("pix");
    const ids = store.items("pix").ids;
    expect(ids).toHaveLength(6);

    const last = store.item(ids.at(-1) as string) as Item;
    emit({ type: "item", item: { ...last, body: { type: "agent", text: "changed" } } });
    expect(store.items("pix").ids).toEqual(ids); // same item: the list does not change
    expect(store.item(last.id)?.body).toEqual({ type: "agent", text: "changed" });

    emit({ type: "item", item: agentItem("pix", 99, "new") });
    expect(store.items("pix").ids.at(-1)).toBe("pix-99");
  });

  it("ignores an item event for a thread that was never opened", async () => {
    const { store, emit } = await started();
    emit({ type: "item", item: agentItem("cupom", 50, "x") });
    expect(store.items("cupom").ids).toHaveLength(0);
    await store.loadItems("cupom");
    expect(store.items("cupom").ids).toHaveLength(3); // the page read comes from the engine, not from the event
  });

  it("appends a text delta to its own item only", async () => {
    const { store, emit } = await started({ threadItems: async () => [agentItem("t", 1, "Hel"), agentItem("t", 2, "other")] });
    await store.loadItems("t");
    const mine = vi.fn();
    const sibling = vi.fn();
    const list = vi.fn();
    store.on("item:t-1")(mine);
    store.on("item:t-2")(sibling);
    store.on("items:t")(list);

    emit({ type: "text_delta", thread_id: "t", item_id: "t-1", text: "lo" });
    expect(store.item("t-1")?.body).toEqual({ type: "agent", text: "Hello" });
    expect(mine).toHaveBeenCalledTimes(1);
    expect(sibling).not.toHaveBeenCalled();
    expect(list).not.toHaveBeenCalled();
  });

  it("drops a delta to an unknown item", async () => {
    const { store, emit } = await started({ threadItems: async () => [agentItem("t", 1, "a")] });
    await store.loadItems("t");
    expect(() => emit({ type: "text_delta", thread_id: "t", item_id: "ghost", text: "x" })).not.toThrow();
    expect(() => emit({ type: "text_delta", thread_id: "nobody", item_id: "ghost", text: "x" })).not.toThrow();
    expect(store.item("t-1")?.body).toEqual({ type: "agent", text: "a" });
  });

  it("reads the page again when an event arrives while it is in flight", async () => {
    let call = 0;
    let release: (items: Item[]) => void = () => {};
    const { store, emit } = await started({
      threadItems: () => (++call === 1 ? new Promise<Item[]>((r) => (release = r)) : Promise.resolve([agentItem("t", 1, "Hello")])),
    });
    const loading = store.loadItems("t");
    emit({ type: "item", item: agentItem("t", 1, "H") });
    emit({ type: "text_delta", thread_id: "t", item_id: "t-1", text: "ello" });
    release([agentItem("t", 1, "H")]);
    await loading;
    expect(call).toBe(2);
    expect(store.item("t-1")?.body).toEqual({ type: "agent", text: "Hello" });
  });

  it("pages backwards with loadOlder", async () => {
    const all = Array.from({ length: PAGE_SIZE + 5 }, (_, i) => agentItem("t", i + 1, `m${i + 1}`));
    const { store } = await started({
      threadItems: async (_id, before, limit) => all.filter((i) => before === null || i.seq < before).slice(-limit),
    });
    await store.loadItems("t");
    expect(store.items("t")).toMatchObject({ hasMore: true });
    expect(store.items("t").ids).toHaveLength(PAGE_SIZE);
    await store.loadOlder("t");
    expect(store.items("t").ids).toHaveLength(PAGE_SIZE + 5);
    expect(store.items("t").ids[0]).toBe("t-1");
    expect(store.items("t").hasMore).toBe(false);
  });
});

describe("store: reload", () => {
  let snapshots: Snapshot[];
  beforeEach(() => {
    snapshots = [];
  });

  it("reads the snapshot and the loaded pages again", async () => {
    const fake = fakeBackend();
    const base = await fake.demo.snapshot();
    snapshots = [base, { ...base, settings: { ...base.settings, theme: "dark" }, threads: base.threads.slice(1) }];
    let n = 0;
    let text = "before";
    const { backend, emit } = fakeBackend({
      snapshot: async () => snapshots[Math.min(n++, 1)] as Snapshot,
      threadItems: async () => [agentItem("pix", 1, text)],
    });
    const store = createStore(backend);
    await store.start();
    await store.loadItems("pix");
    expect(store.settings.theme).toBe("light");

    text = "after the gap";
    const reread = new Promise<void>((resolve) => store.on("item:pix-1")(resolve));
    emit({ type: "reload" });
    await reread;
    expect(store.settings.theme).toBe("dark");
    expect(store.threads).toHaveLength(12);
    expect(store.item("pix-1")?.body).toEqual({ type: "agent", text: "after the gap" });
  });
});
