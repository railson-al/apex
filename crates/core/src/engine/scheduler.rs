//! Slots and the queue.
//!
//! An agent holds one slot of its account from the start to the end of a stage (board) or a
//! turn (loose thread). Whoever finds no slot waits in the queue, which is served in order
//! whenever a slot frees up: loose threads first (the user is at the keyboard), then tasks
//! already under way, then the To do column in its own order.

use std::sync::Arc;

use tokio::sync::oneshot;

use super::Inner;
use crate::model::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Class {
    Loose,
    /// A task that already has a worktree: finish what was started.
    Started,
    /// A task still in the To do column.
    Todo,
}

pub(crate) struct Waiter {
    thread: ThreadId,
    account: AccountId,
    class: Class,
    seq: u64,
    tx: oneshot::Sender<()>,
}

/// A slot held by a run. Dropping it gives the slot back.
pub(crate) struct SlotGuard {
    inner: Arc<Inner>,
    account: AccountId,
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        self.inner.release(&self.account);
    }
}

/// A place in the queue. Dropping it leaves the queue, and gives back a slot that was
/// granted but never picked up.
pub(crate) struct SlotWait {
    rx: oneshot::Receiver<()>,
    inner: Arc<Inner>,
    account: AccountId,
    taken: bool,
}

impl SlotWait {
    /// None when the engine removed the waiter (the account is gone, or it is closing).
    pub async fn wait(mut self) -> Option<SlotGuard> {
        (&mut self.rx).await.ok()?;
        self.taken = true;
        Some(SlotGuard {
            inner: self.inner.clone(),
            account: self.account.clone(),
        })
    }
}

impl Drop for SlotWait {
    fn drop(&mut self) {
        if self.taken {
            return;
        }
        if self.rx.try_recv().is_ok() {
            self.inner.release(&self.account);
        } else {
            // Whoever waited behind this place is one step closer now.
            self.inner.sched.notify_one();
        }
    }
}

impl Inner {
    fn release(&self, account: &AccountId) {
        let snapshot = {
            let mut st = self.st();
            st.accounts.get_mut(account).map(|a| {
                a.in_use = a.in_use.saturating_sub(1);
                a.clone()
            })
        };
        if let Some(a) = snapshot {
            self.emit_account(&a);
        }
        self.sched.notify_one();
    }

    pub fn next_seq(&self) -> u64 {
        self.alloc_id()
    }

    /// Joins the queue for a slot of `account`. The position is None when the slot was
    /// granted on the spot (the receiver then returns at once).
    pub fn enqueue(
        self: &Arc<Self>,
        thread: &ThreadId,
        account: &AccountId,
        class: Class,
        seq: u64,
    ) -> (SlotWait, Option<u32>) {
        let (tx, rx) = oneshot::channel();
        let (changed, position) = {
            let mut st = self.st();
            st.queue.push(Waiter {
                thread: thread.clone(),
                account: account.clone(),
                class,
                seq,
                tx,
            });
            let changed = dispatch(&mut st);
            let position = positions(&st).remove(thread);
            (changed, position)
        };
        for a in &changed {
            self.emit_account(a);
        }
        // Whoever was waiting before may now be one place further back.
        self.sched.notify_one();
        let wait = SlotWait {
            rx,
            inner: self.clone(),
            account: account.clone(),
            taken: false,
        };
        (wait, position)
    }

    /// Takes every waiter of an account out of the queue (their receivers see the end).
    pub fn drop_waiters(&self, account: &AccountId) {
        self.st().queue.retain(|w| &w.account != account);
    }
}

fn sort_key(st: &super::State, w: &Waiter) -> (Class, f64, u64) {
    let key = match w.class {
        Class::Todo => st
            .threads
            .get(&w.thread)
            .map_or(0.0, |rt| rt.thread.position),
        _ => 0.0,
    };
    (w.class, key, w.seq)
}

/// Grants slots in queue order. Returns the accounts whose `in_use` changed.
fn dispatch(st: &mut super::State) -> Vec<Account> {
    st.queue.retain(|w| !w.tx.is_closed());
    let mut order: Vec<usize> = (0..st.queue.len()).collect();
    order.sort_by(|&a, &b| {
        let (ka, kb) = (
            st.queue.get(a).map(|w| sort_key(st, w)),
            st.queue.get(b).map(|w| sort_key(st, w)),
        );
        match (ka, kb) {
            (Some(x), Some(y)) => x.0.cmp(&y.0).then(x.1.total_cmp(&y.1)).then(x.2.cmp(&y.2)),
            _ => std::cmp::Ordering::Equal,
        }
    });
    let mut granted = Vec::new();
    for index in order {
        let Some(w) = st.queue.get(index) else {
            continue;
        };
        let usable = st.accounts.get(&w.account).is_some_and(|a| {
            a.in_use < a.slots
                && !st.updating.contains(&a.provider)
                && match a.state {
                    AccountState::Ready => true,
                    // A limit whose time has passed is as good as gone.
                    AccountState::Limited {
                        resets_at: Some(at),
                    } => at <= super::now_ms(),
                    _ => false,
                }
        });
        if usable {
            granted.push(index);
            if let Some(a) = st.accounts.get_mut(&w.account) {
                a.in_use += 1;
            }
        }
    }
    let mut changed = Vec::new();
    // Remove from the back so indexes stay valid.
    granted.sort_unstable_by(|a, b| b.cmp(a));
    for index in granted {
        let w = st.queue.remove(index);
        let account = w.account.clone();
        if w.tx.send(()).is_err()
            && let Some(a) = st.accounts.get_mut(&account)
        {
            // The waiter left at that very moment.
            a.in_use = a.in_use.saturating_sub(1);
        }
        if let Some(a) = st.accounts.get(&account) {
            changed.push(a.clone());
        }
    }
    changed
}

/// Position (1 based) of each waiter among the waiters of its account.
fn positions(st: &super::State) -> std::collections::HashMap<ThreadId, u32> {
    let mut waiting: Vec<&Waiter> = st.queue.iter().filter(|w| !w.tx.is_closed()).collect();
    waiting.sort_by(|a, b| {
        let (x, y) = (sort_key(st, a), sort_key(st, b));
        x.0.cmp(&y.0).then(x.1.total_cmp(&y.1)).then(x.2.cmp(&y.2))
    });
    let mut per_account: std::collections::HashMap<&AccountId, u32> =
        std::collections::HashMap::new();
    let mut out = std::collections::HashMap::new();
    for w in waiting {
        let n = per_account.entry(&w.account).or_insert(0);
        *n += 1;
        out.insert(w.thread.clone(), *n);
    }
    out
}

/// Runs for the engine's whole life: serves the queue when a slot frees, and keeps the
/// "in queue" positions shown on the threads up to date.
pub(crate) async fn scheduler_task(inner: Arc<Inner>) {
    loop {
        inner.sched.notified().await;
        let (changed, positions) = {
            let mut st = inner.st();
            let changed = dispatch(&mut st);
            (changed, positions(&st))
        };
        for a in &changed {
            inner.emit_account(a);
        }
        for (thread, position) in positions {
            let shown = inner.thread(&thread).is_some_and(|t| {
                t.status == Status::Queued
                    && matches!(t.note, Note::InQueue { position: p } if p != position)
            });
            if shown {
                let _ = inner
                    .set_status(&thread, Status::Queued, Note::InQueue { position })
                    .await;
            }
        }
    }
}
