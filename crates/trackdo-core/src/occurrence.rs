//! Occurrence: what became of one occurrence of a repeating task.

use crate::date::Date;
use crate::hlc::Hlc;
use crate::lww::{Lww, join, write};
use crate::task::TaskId;
use crate::time_entry::Timestamp;

/// How an occurrence was dealt with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Outcome {
    Done,
    Skipped,
}

/// The outcome of an occurrence and when it was decided. One register, so
/// a completion and a concurrent skip never mix into an outcome of one with
/// the time of the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Resolution {
    pub outcome: Outcome,
    pub at: Timestamp,
}

/// A write to a single occurrence field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OccurrenceChange {
    /// `None` undoes an earlier resolution, such as a skip made in advance.
    Resolution(Option<Resolution>),
}

/// One occurrence of a repeating task, identified by its task and the date
/// it was due. Devices that deal with the same occurrence concurrently write
/// to the same occurrence, so it is counted once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    task_id: TaskId,
    date: Date,
    resolution: Option<Lww<Option<Resolution>>>,
}

impl Occurrence {
    /// An occurrence that has not received any write yet.
    pub const fn empty(task_id: TaskId, date: Date) -> Self {
        Self::from_registers(task_id, date, None)
    }

    /// Rebuilds an occurrence from previously exported registers.
    pub const fn from_registers(
        task_id: TaskId,
        date: Date,
        resolution: Option<Lww<Option<Resolution>>>,
    ) -> Self {
        Self {
            task_id,
            date,
            resolution,
        }
    }

    pub const fn task_id(&self) -> TaskId {
        self.task_id
    }

    pub const fn date(&self) -> Date {
        self.date
    }

    /// The task and date, which identify the occurrence.
    pub const fn key(&self) -> (TaskId, Date) {
        (self.task_id, self.date)
    }

    pub const fn resolution_register(&self) -> Option<&Lww<Option<Resolution>>> {
        self.resolution.as_ref()
    }

    /// `None` until a resolution has been received, or once it is undone.
    pub fn resolution(&self) -> Option<Resolution> {
        self.resolution
            .as_ref()
            .and_then(|resolution| *resolution.value())
    }

    pub fn outcome(&self) -> Option<Outcome> {
        self.resolution().map(|resolution| resolution.outcome)
    }

    /// Occurrence after applying `change` written at `hlc`. Stale writes are
    /// ignored.
    pub fn apply(&self, change: &OccurrenceChange, hlc: Hlc) -> Self {
        match change {
            OccurrenceChange::Resolution(resolution) => Self {
                resolution: Some(write(&self.resolution, *resolution, hlc)),
                ..self.clone()
            },
        }
    }

    /// The write each field holds, as it would be sent again.
    pub(crate) fn writes(&self) -> impl Iterator<Item = (OccurrenceChange, Hlc)> {
        self.resolution
            .as_ref()
            .map(|resolution| {
                (
                    OccurrenceChange::Resolution(*resolution.value()),
                    resolution.hlc(),
                )
            })
            .into_iter()
    }

    /// Timestamp of the most recent write to any field.
    pub(crate) fn newest_hlc(&self) -> Option<Hlc> {
        self.resolution.as_ref().map(Lww::hlc)
    }

    /// Field-wise join with another copy of the same occurrence.
    pub(crate) fn merge(&self, other: &Self) -> Self {
        debug_assert_eq!(self.key(), other.key(), "merging different occurrences");
        Self {
            resolution: join(&self.resolution, &other.resolution),
            ..self.clone()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hlc::DeviceId;
    use proptest::prelude::*;

    const TASK: TaskId = TaskId(42);
    const A: DeviceId = DeviceId(1);
    const B: DeviceId = DeviceId(2);

    fn day() -> Date {
        Date::new(2026, 11, 2).unwrap()
    }

    fn at(wall: u64, device: DeviceId) -> Hlc {
        Hlc::new(wall, 0, device)
    }

    fn resolved(outcome: Outcome, at: u64) -> OccurrenceChange {
        OccurrenceChange::Resolution(Some(Resolution {
            outcome,
            at: Timestamp(at),
        }))
    }

    #[test]
    fn empty_occurrence_is_unresolved() {
        let occurrence = Occurrence::empty(TASK, day());

        assert_eq!(occurrence.task_id(), TASK);
        assert_eq!(occurrence.date(), day());
        assert_eq!(occurrence.key(), (TASK, day()));
        assert_eq!(occurrence.resolution(), None);
        assert_eq!(occurrence.outcome(), None);
        assert_eq!(occurrence.newest_hlc(), None);
        assert_eq!(occurrence.writes().count(), 0);
    }

    #[test]
    fn resolution_records_outcome_and_time() {
        let occurrence =
            Occurrence::empty(TASK, day()).apply(&resolved(Outcome::Done, 500), at(1, A));

        assert_eq!(occurrence.outcome(), Some(Outcome::Done));
        assert_eq!(
            occurrence.resolution(),
            Some(Resolution {
                outcome: Outcome::Done,
                at: Timestamp(500),
            })
        );
        assert_eq!(occurrence.newest_hlc(), Some(at(1, A)));
    }

    #[test]
    fn later_resolution_wins() {
        let occurrence = Occurrence::empty(TASK, day())
            .apply(&resolved(Outcome::Skipped, 900), at(2, B))
            .apply(&resolved(Outcome::Done, 500), at(1, A));

        assert_eq!(occurrence.outcome(), Some(Outcome::Skipped));
        assert_eq!(occurrence.resolution().unwrap().at, Timestamp(900));
    }

    #[test]
    fn a_cleared_resolution_leaves_the_occurrence_unresolved() {
        let occurrence = Occurrence::empty(TASK, day())
            .apply(&resolved(Outcome::Skipped, 500), at(1, A))
            .apply(&OccurrenceChange::Resolution(None), at(2, A));

        assert_eq!(occurrence.resolution(), None);
        assert_eq!(occurrence.outcome(), None);
        assert_eq!(occurrence.newest_hlc(), Some(at(2, A)));
    }

    #[test]
    fn writes_rebuild_the_occurrence() {
        let occurrence =
            Occurrence::empty(TASK, day()).apply(&resolved(Outcome::Done, 500), at(1, A));

        let rebuilt = occurrence
            .writes()
            .fold(Occurrence::empty(TASK, day()), |rebuilt, (change, hlc)| {
                rebuilt.apply(&change, hlc)
            });

        assert_eq!(rebuilt, occurrence);
    }

    #[test]
    fn from_registers_keeps_them() {
        let occurrence =
            Occurrence::empty(TASK, day()).apply(&resolved(Outcome::Done, 500), at(1, A));

        let rebuilt =
            Occurrence::from_registers(TASK, day(), occurrence.resolution_register().cloned());

        assert_eq!(rebuilt, occurrence);
    }

    fn any_change() -> impl Strategy<Value = OccurrenceChange> {
        prop::option::of((prop::bool::ANY, 0..10_000_u64)).prop_map(|resolution| {
            resolution.map_or(OccurrenceChange::Resolution(None), |(done, time)| {
                let outcome = if done {
                    Outcome::Done
                } else {
                    Outcome::Skipped
                };
                resolved(outcome, time)
            })
        })
    }

    fn any_writes() -> impl Strategy<Value = Vec<(OccurrenceChange, Hlc)>> {
        prop::collection::vec(
            (any_change(), 0..50_u64, prop::bool::ANY)
                .prop_map(|(change, wall, a)| (change, at(wall, if a { A } else { B }))),
            0..6,
        )
    }

    fn build(writes: &[(OccurrenceChange, Hlc)]) -> Occurrence {
        writes.iter().fold(
            Occurrence::empty(TASK, day()),
            |occurrence, (change, hlc)| occurrence.apply(change, *hlc),
        )
    }

    proptest! {
        #[test]
        fn merge_equals_applying_all_writes(left in any_writes(), right in any_writes()) {
            let all: Vec<_> = left.iter().chain(&right).cloned().collect();

            prop_assert_eq!(build(&left).merge(&build(&right)), build(&all));
        }
    }
}
