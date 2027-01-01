//! Which changes of the runs the person must know, also those that happened while the app was closed.

use scriptorium_protocol::{Run, RunId, RunState, StopReason};

use crate::settings::Seen;

/// A change that needs a notification.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub run: RunId,
    pub kind: NoticeKind,
    /// Reports that the run saved, and how many it wanted.
    pub saved: u32,
    pub of: u32,
}

/// Why a run needs a notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    Review,
    Finished,
    Stopped(StopReason),
}

/// Finds what is new. The first time in a place, nothing is.
///
/// `before` are the runs that the app showed until now, and `seen` is what it remembers since it was last open.
pub fn notices(seen: Option<&Seen>, before: &[Run], now: &[Run]) -> (Vec<Notice>, Seen) {
    let next = Seen {
        last: now.iter().map(|run| run.id).max().unwrap_or(0),
        open: now
            .iter()
            .filter(|run| !run.state.is_over())
            .map(|run| run.id)
            .collect(),
    };
    let Some(seen) = seen else {
        return (Vec::new(), next);
    };
    let found = now
        .iter()
        .filter(|run| run.id > seen.last || seen.open.contains(&run.id))
        .filter_map(|run| {
            let kind = match run.state {
                RunState::Review => {
                    let same = before.iter().any(|old| {
                        old.id == run.id && old.state == RunState::Review && old.saved == run.saved
                    });
                    (!same).then_some(NoticeKind::Review)?
                }
                RunState::Finished => NoticeKind::Finished,
                // The person did it, so it is not news.
                RunState::Stopped {
                    reason: StopReason::Person,
                } => return None,
                RunState::Stopped { reason } => NoticeKind::Stopped(reason),
                // The run goes on after a refusal, so it is not news yet.
                RunState::Requesting
                | RunState::Waiting { .. }
                | RunState::Resting { .. }
                | RunState::Refused { .. } => {
                    return None;
                }
            };
            Some(Notice {
                run: run.id,
                kind,
                saved: run.saved,
                of: run.plan.all(),
            })
        })
        .collect();
    (found, next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::samples::run;

    const REFUSED: RunState = RunState::Stopped {
        reason: StopReason::Refused,
    };

    #[test]
    fn a_new_place_has_no_news() {
        let (found, seen) = notices(None, &[], &[run(3, REFUSED), run(2, RunState::Finished)]);
        assert_eq!(found, []);
        assert_eq!(
            seen,
            Seen {
                last: 3,
                open: vec![]
            }
        );
    }

    #[test]
    fn a_stop_while_the_app_was_closed_is_news_once() {
        let seen = Seen {
            last: 3,
            open: vec![3],
        };
        let now = [run(4, RunState::Finished), run(3, REFUSED), run(1, REFUSED)];
        let (found, seen) = notices(Some(&seen), &[], &now);
        let kinds: Vec<_> = found
            .iter()
            .map(|notice| (notice.run, notice.kind))
            .collect();
        assert_eq!(
            kinds,
            [
                (4, NoticeKind::Finished),
                (3, NoticeKind::Stopped(StopReason::Refused))
            ]
        );
        assert_eq!(notices(Some(&seen), &now, &now).0, []);
    }

    #[test]
    fn each_review_is_news_and_a_stop_by_the_person_is_not() {
        let seen = Seen {
            last: 1,
            open: vec![1],
        };
        let mut first = run(1, RunState::Review);
        first.saved = 1;
        assert_eq!(
            notices(Some(&seen), &[], std::slice::from_ref(&first))
                .0
                .len(),
            1
        );
        let same = std::slice::from_ref(&first);
        assert_eq!(notices(Some(&seen), same, same).0, []);
        let mut second = first.clone();
        second.saved = 2;
        assert_eq!(notices(Some(&seen), same, &[second]).0.len(), 1);
        let stopped = run(
            1,
            RunState::Stopped {
                reason: StopReason::Person,
            },
        );
        assert_eq!(notices(Some(&seen), same, &[stopped]).0, []);
    }
}
