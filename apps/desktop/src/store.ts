import { useEffect, useSyncExternalStore } from "react";
import type { Backend } from "./api/backend";
import type {
  Account, AccountId, BoardConfig, LoginFailure, Provider, CoreEvent, Item, ItemId, Project, ProgramStatus, Settings, Snapshot, Thread, ThreadId,
} from "./types";

/** Items fetched per page of a conversation. */
export const PAGE_SIZE = 50;

export const DEFAULT_SETTINGS: Settings = {
  theme: "system", language: "system", textSize: "normal", codeFont: "geist_mono", notify: true,
  keepDone: "forever", groupBy: "project", cardFields: [], programPaths: {}, defaultPermission: "full", newThreadWorkspace: "current", worktreeBase: "remote_default",
};

export type StoreStatus = "loading" | "ready" | "error";
/** What a conversation view needs. Replaced (never mutated) so it works as a snapshot. */
export type ThreadItems = { ids: readonly ItemId[]; hasMore: boolean; loading: boolean };

/** A login nobody cancelled that ended without a working account. Kept until the user dismisses it or tries again. */
export type LoginFailed = { accountId: AccountId; provider: Provider; name: string; reason: LoginFailure };

const EMPTY_ITEMS: ThreadItems = { ids: [], hasMore: false, loading: false };

type Bucket = { list: Item[]; view: ThreadItems; flight: { stale: boolean } | null };

/**
 * Holds the snapshot and the loaded items, and applies engine events.
 *
 * Subscriptions are per key, so a change wakes only what shows it:
 *   status, projects, accounts, threads (the list), thread:<id>, settings, board, programs,
 *   logins (sign-in links and failures), items:<threadId> (which items exist) and item:<itemId> (one item's content).
 * A text delta touches only item:<itemId>.
 */
export class Store {
  private subs = new Map<string, Set<() => void>>();
  private snap: Snapshot | null = null;
  private threadMap = new Map<ThreadId, Thread>();
  private threadList: Thread[] | null = null;
  private buckets = new Map<ThreadId, Bucket>();
  private itemById = new Map<ItemId, Item>();
  private statusValue: StoreStatus = "loading";
  private errorValue: string | null = null;
  private unsubscribe: (() => void) | null = null;
  // A sign-in link can carry a one-time code: it lives here, in memory, and nowhere else. It goes when
  // the account leaves the waiting state or is removed.
  private links = new Map<AccountId, string>();
  private failures: readonly LoginFailed[] = [];

  constructor(readonly backend: Backend) {}

  // ---- subscriptions
  private subFns = new Map<string, (cb: () => void) => () => void>();
  /** A stable `subscribe` for useSyncExternalStore. */
  on(key: string): (cb: () => void) => () => void {
    let fn = this.subFns.get(key);
    if (!fn) {
      fn = (cb) => {
        const set = this.subs.get(key) ?? new Set<() => void>();
        this.subs.set(key, set);
        set.add(cb);
        return () => void set.delete(cb);
      };
      this.subFns.set(key, fn);
    }
    return fn;
  }
  private notify(...keys: string[]) {
    for (const k of keys) for (const cb of [...(this.subs.get(k) ?? [])]) cb();
  }

  // ---- lifecycle
  /** Reads the snapshot, then listens to events. Subscribing first means no event is lost in between. */
  async start(): Promise<void> {
    this.unsubscribe = this.backend.subscribe((e) => this.apply(e));
    await this.refresh();
  }
  stop(): void {
    this.unsubscribe?.();
    this.unsubscribe = null;
  }
  private async refresh(): Promise<void> {
    const before = [...this.threadMap.keys()];
    try {
      this.setSnapshot(await this.backend.snapshot());
      this.statusValue = "ready";
      this.errorValue = null;
    } catch (e) {
      this.statusValue = "error";
      this.errorValue = e instanceof Error ? e.message : String(e);
    }
    this.notify("status", "projects", "accounts", "threads", "settings", "board", "programs", ...[...new Set([...before, ...this.threadMap.keys()])].map((id) => `thread:${id}`));
  }
  private setSnapshot(s: Snapshot) {
    const gone = [...this.threadMap.keys()].filter((id) => !s.threads.some((t) => t.id === id));
    this.snap = s;
    this.threadMap = new Map(s.threads.map((t) => [t.id, t]));
    this.threadList = null;
    for (const id of gone) this.dropItems(id);
    for (const id of [...this.links.keys()]) {
      if (s.accounts.find((a) => a.id === id)?.state.type !== "disconnected") this.links.delete(id);
    }
  }

  // ---- reads
  get status(): StoreStatus { return this.statusValue; }
  get error(): string | null { return this.errorValue; }
  get projects(): readonly Project[] { return this.snap?.projects ?? NONE; }
  get accounts(): readonly Account[] { return this.snap?.accounts ?? NONE; }
  get threads(): readonly Thread[] { if (!this.threadList) this.threadList = [...this.threadMap.values()];
    return this.threadList; }
  get settings(): Settings { return this.snap?.settings ?? DEFAULT_SETTINGS; }
  get board(): BoardConfig | null { return this.snap?.board ?? null; }
  get projectBoards(): Snapshot["projectBoards"] { return this.snap?.projectBoards ?? NO_BOARDS; }
  get programs(): readonly ProgramStatus[] { return this.snap?.programs ?? NONE; }
  loginLink(id: AccountId): string | null { return this.links.get(id) ?? null; }
  get loginFailures(): readonly LoginFailed[] { return this.failures; }
  /** Hides the message of a failed login, when the user has read it or tries again. */
  dismissLoginFailure(id: AccountId): void {
    if (!this.failures.some((f) => f.accountId === id)) return;
    this.failures = this.failures.filter((f) => f.accountId !== id);
    this.notify("logins");
  }
  thread(id: ThreadId): Thread | undefined { return this.threadMap.get(id); }
  item(id: ItemId): Item | undefined { return this.itemById.get(id); }
  items(id: ThreadId): ThreadItems { return this.buckets.get(id)?.view ?? EMPTY_ITEMS; }

  // ---- conversation pages
  /** Loads the newest page of a thread once. Later events keep it current. */
  async loadItems(id: ThreadId): Promise<void> {
    if (this.buckets.has(id)) return;
    this.buckets.set(id, { list: [], view: { ...EMPTY_ITEMS, loading: true }, flight: null });
    this.notify(`items:${id}`);
    await this.fetchLatest(id);
  }
  /** Loads the page before the oldest one already here. */
  async loadOlder(id: ThreadId): Promise<void> {
    const b = this.buckets.get(id);
    const oldest = b?.list[0];
    if (!b || !oldest || !b.view.hasMore || b.view.loading) return;
    this.setView(id, b, b.list, b.view.hasMore, true);
    try {
      const page = await this.backend.threadItems(id, oldest.seq, PAGE_SIZE);
      this.merge(id, page);
      this.setView(id, b, b.list, page.length >= PAGE_SIZE, false);
    } catch {
      this.setView(id, b, b.list, b.view.hasMore, false);
    }
  }
  private async fetchLatest(id: ThreadId): Promise<void> {
    const b = this.buckets.get(id);
    if (!b) return;
    const flight = { stale: false };
    b.flight = flight;
    this.setView(id, b, b.list, b.view.hasMore, true);
    try {
      const page = await this.backend.threadItems(id, null, PAGE_SIZE);
      if (this.buckets.get(id) !== b) return; // thread removed meanwhile
      const first = page[0];
      const hadOlder = first !== undefined && (b.list[0]?.seq ?? first.seq) < first.seq;
      this.merge(id, page);
      this.setView(id, b, b.list, hadOlder ? b.view.hasMore : page.length >= PAGE_SIZE, false);
    } catch {
      this.setView(id, b, b.list, b.view.hasMore, false);
    } finally {
      b.flight = null;
    }
    // An event arrived while the page was in flight: a text delta cannot be told apart from text the
    // page already holds, so read the page again instead of guessing.
    if (flight.stale) await this.fetchLatest(id);
  }
  /** Adds or replaces items by id, keeping seq order. */
  private merge(id: ThreadId, incoming: readonly Item[]) {
    const b = this.buckets.get(id);
    if (!b) return;
    const byId = new Map(b.list.map((i) => [i.id, i]));
    for (const item of incoming) {
      byId.set(item.id, item);
      this.itemById.set(item.id, item);
    }
    b.list = [...byId.values()].sort((x, y) => x.seq - y.seq);
    this.notify(...incoming.map((i) => `item:${i.id}`));
  }
  private setView(id: ThreadId, b: Bucket, list: Item[], hasMore: boolean, loading: boolean) {
    const prev = b.view;
    const same = prev.hasMore === hasMore && prev.loading === loading && prev.ids.length === list.length && prev.ids.every((x, i) => x === list[i]?.id);
    if (same) return;
    b.view = { ids: list.map((i) => i.id), hasMore, loading };
    this.notify(`items:${id}`);
  }
  private dropItems(id: ThreadId) {
    const b = this.buckets.get(id);
    if (!b) return;
    for (const i of b.list) this.itemById.delete(i.id);
    this.buckets.delete(id);
    this.notify(`items:${id}`);
  }

  // ---- events
  apply(e: CoreEvent): void {
    switch (e.type) {
      case "project":
        this.patchSnapshot({ projects: upsert(this.projects, e.project) });
        this.notify("projects");
        break;
      case "project_removed":
        this.patchSnapshot({ projects: this.projects.filter((p) => p.id !== e.project_id) });
        this.notify("projects");
        break;
      case "account":
        this.patchSnapshot({ accounts: upsert(this.accounts, e.account) });
        this.notify("accounts");
        // Out of the waiting state: the link is spent, and a login that worked clears its old failure.
        if (e.account.state.type !== "disconnected") {
          this.dropLink(e.account.id);
          this.dismissLoginFailure(e.account.id);
        }
        break;
      case "account_removed":
        this.patchSnapshot({ accounts: this.accounts.filter((a) => a.id !== e.account_id) });
        this.notify("accounts");
        this.dropLink(e.account_id);
        break;
      case "login_link":
        this.links.set(e.account_id, e.url);
        this.dismissLoginFailure(e.account_id);
        this.notify("logins");
        break;
      case "login_failed":
        this.links.delete(e.account_id);
        this.failures = [...this.failures.filter((f) => f.accountId !== e.account_id), { accountId: e.account_id, provider: e.provider, name: e.name, reason: e.reason }];
        this.notify("logins");
        break;
      case "thread":
        this.threadMap.set(e.thread.id, e.thread);
        this.threadList = null;
        this.notify("threads", `thread:${e.thread.id}`);
        break;
      case "thread_removed":
        this.threadMap.delete(e.thread_id);
        this.threadList = null;
        this.dropItems(e.thread_id);
        this.notify("threads", `thread:${e.thread_id}`);
        break;
      case "item":
        this.applyItem(e.item);
        break;
      case "text_delta":
        this.applyDelta(e.thread_id, e.item_id, e.text);
        break;
      case "reload":
        void this.reload();
        break;
      case "files_changed":
      case "terminal_output":
      case "terminal_closed":
        // Consumed by the panels that show files and terminals, through backend.subscribe.
        break;
      default:
        console.warn("unknown core event, skipped:", (e as { type?: unknown }).type);
    }
  }
  private dropLink(id: AccountId) {
    if (this.links.delete(id)) this.notify("logins");
  }
  private async reload() {
    await this.refresh();
    await Promise.all([...this.buckets.keys()].map((id) => (this.threadMap.has(id) ? this.fetchLatest(id) : undefined)));
  }
  private patchSnapshot(part: Partial<Snapshot>) {
    if (this.snap) this.snap = { ...this.snap, ...part };
  }
  private applyItem(item: Item) {
    const b = this.buckets.get(item.threadId);
    if (!b) return; // thread not opened yet: its first page will have the item
    if (b.flight) b.flight.stale = true;
    this.merge(item.threadId, [item]);
    this.setView(item.threadId, b, b.list, b.view.hasMore, b.view.loading);
  }
  private applyDelta(threadId: ThreadId, itemId: ItemId, text: string) {
    const b = this.buckets.get(threadId);
    const item = this.itemById.get(itemId);
    if (b?.flight) b.flight.stale = true;
    if (!b || !item || item.body.type !== "agent") return; // unknown item: the next page read has the text
    const next: Item = { ...item, body: { ...item.body, text: item.body.text + text } };
    this.itemById.set(itemId, next);
    b.list = b.list.map((i) => (i.id === itemId ? next : i));
    this.notify(`item:${itemId}`);
  }
}

const NONE: readonly never[] = [];
const NO_BOARDS: Snapshot["projectBoards"] = {};
function upsert<T extends { id: string }>(list: readonly T[], next: T): T[] {
  return list.some((x) => x.id === next.id) ? list.map((x) => (x.id === next.id ? next : x)) : [...list, next];
}

export const createStore = (backend: Backend): Store => new Store(backend);

let current: Store | null = null;
export function initStore(backend: Backend): Store {
  current?.stop();
  current = createStore(backend);
  return current;
}
export function getStore(): Store {
  if (!current) throw new Error("store not initialised: call initStore(backend) first");
  return current;
}

// ---- hooks
const use = <T,>(key: string, read: (s: Store) => T): T => {
  const s = getStore();
  return useSyncExternalStore(s.on(key), () => read(s));
};
export const useStoreStatus = () => use("status", (s) => s.status);
export const useProjects = () => use("projects", (s) => s.projects);
export const useAccounts = () => use("accounts", (s) => s.accounts);
/** Every thread. Wakes on any thread change: use `useThread` in components that show one. */
export const useThreads = () => use("threads", (s) => s.threads);
export const useThread = (id: ThreadId | null) => use(`thread:${id}`, (s) => (id ? s.thread(id) : undefined));
export const useSettings = () => use("settings", (s) => s.settings);
export const useBoard = () => use("board", (s) => s.board);
export const useProjectBoards = () => use("board", (s) => s.projectBoards);
/** The sign-in link of an account that waits for its login, or null. Never saved anywhere. */
export const useLoginLink = (id: AccountId) => use("logins", (s) => s.loginLink(id));
export const useLoginFailures = () => use("logins", (s) => s.loginFailures);
export const usePrograms = () => use("programs", (s) => s.programs);
/** One item's content. A text delta re-renders only the component that calls this with that id. */
export const useItem = (id: ItemId) => use(`item:${id}`, (s) => s.item(id));
/** The ids of a thread's loaded items, loading the newest page on first use. */
export function useThreadItems(id: ThreadId | null): ThreadItems {
  const view = use(`items:${id}`, (s) => (id ? s.items(id) : EMPTY_ITEMS));
  useEffect(() => {
    if (id) void getStore().loadItems(id);
  }, [id]);
  return view;
}
