//! System notifications for the moments the user is needed. They are sent from here, not
//! from the UI, so they still work while the window is destroyed and the app sits in the tray.

use std::collections::HashMap;

use apex_core::model::{Note, Status, Thread, ThreadId};

use crate::labels::Labels;

/// What a thread is waiting for, as a notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alert {
    PlanReady,
    /// The number is part of the identity: a new PR on the same thread is a new alert.
    PrOpen(u32),
    NeedsPermission,
    Failed,
    TooManyRounds,
}

pub fn classify(thread: &Thread) -> Option<Alert> {
    match (&thread.note, thread.status) {
        (Note::PlanReady, _) => Some(Alert::PlanReady),
        (Note::PrOpen { number }, _) => Some(Alert::PrOpen(*number)),
        (Note::WaitingPermission, _) => Some(Alert::NeedsPermission),
        (Note::TooManyRounds { .. }, _) => Some(Alert::TooManyRounds),
        (Note::Failed { .. }, _) | (_, Status::Failed) => Some(Alert::Failed),
        _ => None,
    }
}

pub fn text(alert: Alert, labels: &Labels) -> String {
    match alert {
        Alert::PlanReady => labels.plan_ready.to_owned(),
        Alert::PrOpen(n) => labels.pr_open.replace("{n}", &n.to_string()),
        Alert::NeedsPermission => labels.needs_permission.to_owned(),
        Alert::Failed => labels.failed.to_owned(),
        Alert::TooManyRounds => labels.too_many_rounds.to_owned(),
    }
}

/// Remembers the last alert of every thread so each transition notifies once.
#[derive(Default)]
pub struct Tracker {
    seen: HashMap<ThreadId, Option<Alert>>,
}

impl Tracker {
    /// New baseline from a snapshot: what is already waiting is not news.
    pub fn reset(&mut self, threads: &[Thread]) {
        self.seen = threads
            .iter()
            .map(|t| (t.id.clone(), classify(t)))
            .collect();
    }

    /// The alert to send for this thread state, if it just changed to one.
    pub fn update(&mut self, thread: &Thread) -> Option<Alert> {
        let now = classify(thread);
        let before = self.seen.insert(thread.id.clone(), now);
        // A thread seen for the first time that is already waiting is a new transition.
        now.filter(|alert| before != Some(Some(*alert)))
    }

    pub fn remove(&mut self, id: &ThreadId) {
        self.seen.remove(id);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use apex_core::model::{AccountId, Permission, ProjectId, Selection};

    use super::*;
    use crate::labels::Lang;

    fn thread(id: &str, status: Status, note: Note) -> Thread {
        Thread {
            id: ThreadId(id.into()),
            project_id: ProjectId("p".into()),
            title: "t".into(),
            description: String::new(),
            status,
            note,
            selection: Selection {
                account_id: AccountId("a".into()),
                model: "m".into(),
                effort: None,
            },
            permission: Permission::Ask,
            stage: None,
            position: 0.0,
            branch: None,
            worktree: None,
            base: None,
            stage_models: BTreeMap::new(),
            review_rounds: 0,
            review: None,
            plan: None,
            research: None,
            pr: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn working() -> Note {
        Note::Working { activity: None }
    }

    #[test]
    fn only_the_five_moments_are_alerts() {
        assert_eq!(
            classify(&thread("a", Status::NeedsYou, Note::PlanReady)),
            Some(Alert::PlanReady)
        );
        assert_eq!(
            classify(&thread("a", Status::NeedsYou, Note::PrOpen { number: 7 })),
            Some(Alert::PrOpen(7))
        );
        assert_eq!(
            classify(&thread("a", Status::NeedsYou, Note::WaitingPermission)),
            Some(Alert::NeedsPermission)
        );
        assert_eq!(
            classify(&thread(
                "a",
                Status::NeedsYou,
                Note::TooManyRounds { rounds: 3 }
            )),
            Some(Alert::TooManyRounds)
        );
        assert_eq!(
            classify(&thread(
                "a",
                Status::Failed,
                Note::Failed {
                    message: "x".into()
                }
            )),
            Some(Alert::Failed)
        );
        assert_eq!(
            classify(&thread("a", Status::Failed, Note::None)),
            Some(Alert::Failed)
        );
        assert_eq!(classify(&thread("a", Status::Running, working())), None);
        assert_eq!(classify(&thread("a", Status::Done, Note::Answered)), None);
        assert_eq!(
            classify(&thread("a", Status::NeedsYou, Note::StoppedByUser)),
            None
        );
    }

    #[test]
    fn a_transition_notifies_once_and_repeats_are_silent() {
        let mut tracker = Tracker::default();
        assert_eq!(
            tracker.update(&thread("a", Status::Running, working())),
            None
        );
        let waiting = thread("a", Status::NeedsYou, Note::WaitingPermission);
        assert_eq!(tracker.update(&waiting), Some(Alert::NeedsPermission));
        // The same state again (any other field changed, or a reload): no second alert.
        assert_eq!(tracker.update(&waiting), None);
    }

    #[test]
    fn leaving_the_state_and_coming_back_notifies_again() {
        let mut tracker = Tracker::default();
        let waiting = thread("a", Status::NeedsYou, Note::WaitingPermission);
        assert!(tracker.update(&waiting).is_some());
        assert_eq!(
            tracker.update(&thread("a", Status::Running, working())),
            None
        );
        assert_eq!(tracker.update(&waiting), Some(Alert::NeedsPermission));
    }

    #[test]
    fn going_from_one_alert_to_another_notifies() {
        let mut tracker = Tracker::default();
        tracker.update(&thread("a", Status::NeedsYou, Note::PlanReady));
        let failed = thread(
            "a",
            Status::Failed,
            Note::Failed {
                message: "x".into(),
            },
        );
        assert_eq!(tracker.update(&failed), Some(Alert::Failed));
        // A different message on the same failure is not a new transition.
        let other = thread(
            "a",
            Status::Failed,
            Note::Failed {
                message: "y".into(),
            },
        );
        assert_eq!(tracker.update(&other), None);
        // A new pull request number is.
        tracker.update(&thread("a", Status::NeedsYou, Note::PrOpen { number: 1 }));
        assert_eq!(
            tracker.update(&thread("a", Status::NeedsYou, Note::PrOpen { number: 2 })),
            Some(Alert::PrOpen(2))
        );
    }

    #[test]
    fn threads_are_tracked_apart() {
        let mut tracker = Tracker::default();
        assert!(
            tracker
                .update(&thread("a", Status::NeedsYou, Note::PlanReady))
                .is_some()
        );
        assert!(
            tracker
                .update(&thread("b", Status::NeedsYou, Note::PlanReady))
                .is_some()
        );
        assert_eq!(
            tracker.update(&thread("a", Status::NeedsYou, Note::PlanReady)),
            None
        );
    }

    #[test]
    fn the_snapshot_baseline_is_not_news() {
        let mut tracker = Tracker::default();
        let waiting = thread("a", Status::NeedsYou, Note::PlanReady);
        tracker.reset(std::slice::from_ref(&waiting));
        assert_eq!(tracker.update(&waiting), None);
        // A thread created after the baseline that is already waiting does notify.
        assert!(
            tracker
                .update(&thread("new", Status::NeedsYou, Note::PlanReady))
                .is_some()
        );
        // Removing a thread forgets it.
        tracker.remove(&waiting.id);
        assert!(tracker.update(&waiting).is_some());
    }

    #[test]
    fn texts_come_in_both_languages() {
        let en = Lang::En.labels();
        let pt = Lang::PtBr.labels();
        assert_eq!(text(Alert::PrOpen(12), en), "PR 12 to review");
        assert_eq!(text(Alert::PrOpen(12), pt), "PR 12 para revisar");
        assert_eq!(text(Alert::PlanReady, pt), "Plano pronto para aprovar");
        for alert in [
            Alert::PlanReady,
            Alert::NeedsPermission,
            Alert::Failed,
            Alert::TooManyRounds,
        ] {
            assert_ne!(text(alert, en), text(alert, pt));
        }
    }
}
