//! Skipping occurrences of repeating tasks and reading what became of them.

use super::{CommandError, Replica};
use crate::date::Date;
use crate::env::{Clock, IdGen};
use crate::occurrence::{Occurrence, OccurrenceChange, Outcome, Resolution};
use crate::op::OpTarget;
use crate::recurrence::RecurrenceBasis;
use crate::task::TaskId;

/// How many occurrences of a task were done and how many skipped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OccurrenceCounts {
    pub done: usize,
    pub skipped: usize,
}

impl<C: Clock, G: IdGen> Replica<C, G> {
    pub fn occurrence(&self, task_id: TaskId, date: Date) -> Option<&Occurrence> {
        self.occurrences.get(&(task_id, date))
    }

    /// All known occurrences, ordered by task and then date.
    pub fn occurrences(&self) -> impl Iterator<Item = &Occurrence> {
        self.occurrences.values()
    }

    /// Moves a repeating `id` on to its next occurrence as completing it
    /// does, recording the occurrence as skipped instead of done. A paused
    /// task cannot be skipped until it is resumed.
    pub fn skip_occurrence(&mut self, id: TaskId) -> Result<(), CommandError> {
        if self.repeating(id)?.is_paused() {
            return Err(CommandError::Paused(id));
        }
        let stops = self.stop_running(self.now(), |entry| entry.task_id() == id);
        let completion = self.completion(id, Outcome::Skipped);
        self.emit(stops.into_iter().chain(completion).collect())
    }

    /// Records the occurrence of a repeating `id` on `date` as skipped
    /// ahead of time, such as a day off, so moving on passes over it. On the
    /// date it is due, it is skipped now as [`Self::skip_occurrence`] does.
    /// An earlier date is recorded too, so it no longer counts as missed.
    /// Only occurrences of a rule from the due date are known in advance;
    /// a paused task can have them skipped while it waits.
    pub fn skip_occurrence_on(&mut self, id: TaskId, date: Date) -> Result<(), CommandError> {
        let task = self.repeating(id)?;
        let recurrence = task.recurrence().ok_or(CommandError::NotRepeating(id))?;
        if recurrence.basis() == RecurrenceBasis::Completion {
            return Err(CommandError::CountedFromCompletion(id));
        }
        if task.due() == Some(date) {
            return self.skip_occurrence(id);
        }
        if !recurrence.is_occurrence(date) {
            return Err(CommandError::NotAnOccurrence { task: id, date });
        }
        let skip = self.resolve(id, date, Some(Outcome::Skipped));
        self.emit(vec![skip])
    }

    /// Undoes the skip of the occurrence of `id` on `date`. The due date stays
    /// as it is, so an occurrence skipped when it was due counts as missed
    /// again.
    pub fn unskip_occurrence(&mut self, id: TaskId, date: Date) -> Result<(), CommandError> {
        self.repeating(id)?;
        let skipped = self
            .occurrence(id, date)
            .is_some_and(|occurrence| occurrence.outcome() == Some(Outcome::Skipped));
        if !skipped {
            return Err(CommandError::NotSkipped { task: id, date });
        }
        let undo = self.resolve(id, date, None);
        self.emit(vec![undo])
    }

    pub fn occurrence_counts(&self, id: TaskId) -> OccurrenceCounts {
        self.occurrences_of(id)
            .fold(
                OccurrenceCounts::default(),
                |counts, occurrence| match occurrence.outcome() {
                    Some(Outcome::Done) => OccurrenceCounts {
                        done: counts.done + 1,
                        ..counts
                    },
                    Some(Outcome::Skipped) => OccurrenceCounts {
                        skipped: counts.skipped + 1,
                        ..counts
                    },
                    None => counts,
                },
            )
    }

    /// The dates of the current rule that came before the occurrence `id`
    /// is due on, or before today when it has none, and were neither done
    /// nor skipped: passed over by a late completion, or while paused.
    ///
    /// Occurrences counted from completion have no dates fixed in advance,
    /// so none of them is ever missed.
    pub fn missed_occurrences(&self, id: TaskId) -> Vec<Date> {
        let Some(task) = self.tasks.get(&id) else {
            return Vec::new();
        };
        let Some(recurrence) = task
            .recurrence()
            .filter(|recurrence| recurrence.basis() == RecurrenceBasis::Due)
        else {
            return Vec::new();
        };
        let before = task.due().unwrap_or_else(|| self.clock.today());
        recurrence
            .rule()
            .occurrences(recurrence.start())
            .take_while(|&date| date < before)
            .filter(|&date| {
                self.occurrence(id, date)
                    .is_none_or(|occurrence| occurrence.outcome().is_none())
            })
            .collect()
    }

    /// The write recording `outcome` for the occurrence of `id` on `date`,
    /// or undoing its record when `None`.
    pub(super) fn resolve(&self, id: TaskId, date: Date, outcome: Option<Outcome>) -> OpTarget {
        OpTarget::Occurrence {
            task_id: id,
            date,
            change: OccurrenceChange::Resolution(outcome.map(|outcome| Resolution {
                outcome,
                at: self.now(),
            })),
        }
    }

    /// Whether the occurrence of `id` on `date` is recorded as done or
    /// skipped.
    pub(super) fn is_dealt_with(&self, id: TaskId, date: Date) -> bool {
        self.occurrence(id, date)
            .is_some_and(|occurrence| occurrence.outcome().is_some())
    }

    fn occurrences_of(&self, id: TaskId) -> impl Iterator<Item = &Occurrence> {
        self.occurrences
            .values()
            .filter(move |occurrence| occurrence.task_id() == id)
    }
}

#[cfg(test)]
mod tests {
    use super::super::CommandError;
    use super::super::test_support::*;
    use super::OccurrenceCounts;
    use crate::date::Date;
    use crate::occurrence::{Outcome, Resolution};
    use crate::recurrence::RecurrenceBasis;
    use crate::task::{TaskId, TaskStatus};
    use crate::time_entry::Timestamp;

    const MILLIS_PER_DAY: u64 = 86_400_000;
    /// Tuesday, November 3rd 2026, just after midnight.
    const TUESDAY: u64 = 20_760 * MILLIS_PER_DAY + 1;

    fn day(month: u8, day: u8) -> Date {
        Date::new(2026, month, day).unwrap()
    }

    /// Due every Monday from Monday, November 2nd, on Tuesday the 3rd.
    fn weekly_task(basis: RecurrenceBasis) -> (TestReplica, TaskId) {
        let mut replica = replica();
        set_now(&mut replica, TUESDAY);
        let id = replica.create("bins").unwrap();
        replica.set_due(id, Some(day(11, 2))).unwrap();
        replica
            .set_recurrence(id, "FREQ=WEEKLY;BYDAY=MO", basis)
            .unwrap();
        (replica, id)
    }

    fn resolution(outcome: Outcome, at: u64) -> Option<Resolution> {
        Some(Resolution {
            outcome,
            at: Timestamp(at),
        })
    }

    #[test]
    fn completing_a_repeating_task_records_the_occurrence_as_done() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);

        replica.complete(id).unwrap();

        let occurrence = replica.occurrence(id, day(11, 2)).unwrap();
        assert_eq!(occurrence.resolution(), resolution(Outcome::Done, TUESDAY));
        assert_eq!(replica.task(id).unwrap().due(), Some(day(11, 9)));
    }

    #[test]
    fn completing_a_task_that_does_not_repeat_records_nothing() {
        let mut replica = replica();
        let id = replica.create("milk").unwrap();
        replica.set_due(id, Some(day(11, 2))).unwrap();

        replica.complete(id).unwrap();

        assert_eq!(replica.occurrences().count(), 0);
    }

    #[test]
    fn completing_the_last_occurrence_records_it() {
        let mut replica = replica();
        set_now(&mut replica, TUESDAY);
        let id = replica.create("course").unwrap();
        replica.set_due(id, Some(day(11, 2))).unwrap();
        replica
            .set_recurrence(id, "FREQ=WEEKLY;COUNT=1", RecurrenceBasis::Due)
            .unwrap();

        replica.complete(id).unwrap();

        assert_eq!(replica.task(id).unwrap().status(), TaskStatus::Done);
        let occurrence = replica.occurrence(id, day(11, 2)).unwrap();
        assert_eq!(occurrence.outcome(), Some(Outcome::Done));
    }

    #[test]
    fn an_occurrence_without_a_due_date_is_recorded_on_today() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);
        replica.set_due(id, None).unwrap();

        replica.complete(id).unwrap();

        assert!(replica.occurrence(id, day(11, 3)).is_some());
    }

    #[test]
    fn skipping_moves_to_the_next_occurrence_and_records_the_skip() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);

        replica.skip_occurrence(id).unwrap();

        let task = replica.task(id).unwrap();
        assert_eq!(task.due(), Some(day(11, 9)));
        assert_eq!(task.status(), TaskStatus::Todo);
        assert_eq!(task.occurrence_start(), Some(Timestamp(TUESDAY)));
        let occurrence = replica.occurrence(id, day(11, 2)).unwrap();
        assert_eq!(
            occurrence.resolution(),
            resolution(Outcome::Skipped, TUESDAY)
        );
    }

    #[test]
    fn skipping_from_completion_counts_from_today() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Completion);

        replica.skip_occurrence(id).unwrap();

        assert_eq!(replica.task(id).unwrap().due(), Some(day(11, 9)));
    }

    #[test]
    fn skipping_stops_the_timer_and_reopens_subtasks() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);
        let step = replica.create("take out").unwrap();
        replica.set_parent(step, Some(id)).unwrap();
        replica.complete(step).unwrap();
        let entry = replica.start(id).unwrap();

        replica.skip_occurrence(id).unwrap();

        assert!(!replica.time_entry(entry).unwrap().is_running());
        assert_eq!(replica.task(step).unwrap().status(), TaskStatus::Todo);
    }

    #[test]
    fn skipping_needs_an_editable_repeating_task_that_is_not_paused() {
        let mut replica = replica();
        let once = replica.create("milk").unwrap();
        let (mut weekly, paused) = weekly_task(RecurrenceBasis::Due);
        weekly.pause_recurrence(paused).unwrap();
        let pending = weekly.pending_ops().len();

        assert_eq!(
            replica.skip_occurrence(once),
            Err(CommandError::NotRepeating(once))
        );
        assert_eq!(
            replica.skip_occurrence(TaskId(99)),
            Err(CommandError::NotFound(TaskId(99)))
        );
        assert_eq!(
            weekly.skip_occurrence(paused),
            Err(CommandError::Paused(paused))
        );
        assert_eq!(weekly.pending_ops().len(), pending);
    }

    #[test]
    fn a_later_skip_of_the_same_occurrence_wins_over_the_completion() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);
        replica.complete(id).unwrap();
        replica.set_due(id, Some(day(11, 2))).unwrap();

        replica.skip_occurrence(id).unwrap();

        assert_eq!(replica.occurrences().count(), 1);
        let occurrence = replica.occurrence(id, day(11, 2)).unwrap();
        assert_eq!(occurrence.outcome(), Some(Outcome::Skipped));
    }

    #[test]
    fn counts_occurrences_by_outcome() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);
        set_now(&mut replica, TUESDAY + 7 * MILLIS_PER_DAY);
        replica.complete(id).unwrap();
        replica.skip_occurrence(id).unwrap();
        replica.complete(id).unwrap();
        let other = replica.create("other").unwrap();

        assert_eq!(
            replica.occurrence_counts(id),
            OccurrenceCounts {
                done: 2,
                skipped: 1,
            }
        );
        assert_eq!(
            replica.occurrence_counts(other),
            OccurrenceCounts::default()
        );
    }

    #[test]
    fn occurrences_passed_over_without_a_record_are_missed() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);
        set_now(&mut replica, TUESDAY + 21 * MILLIS_PER_DAY);

        replica.complete(id).unwrap();

        assert_eq!(replica.task(id).unwrap().due(), Some(day(11, 30)));
        assert_eq!(
            replica.missed_occurrences(id),
            vec![day(11, 9), day(11, 16), day(11, 23)]
        );
    }

    #[test]
    fn the_occurrence_due_now_is_not_missed() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);
        set_now(&mut replica, TUESDAY + 21 * MILLIS_PER_DAY);

        assert_eq!(replica.missed_occurrences(id), Vec::<Date>::new());
    }

    #[test]
    fn a_paused_task_misses_the_occurrences_until_today() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);
        replica.pause_recurrence(id).unwrap();
        set_now(&mut replica, TUESDAY + 14 * MILLIS_PER_DAY);

        assert_eq!(
            replica.missed_occurrences(id),
            vec![day(11, 2), day(11, 9), day(11, 16)]
        );
    }

    #[test]
    fn occurrences_counted_from_completion_are_never_missed() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Completion);
        set_now(&mut replica, TUESDAY + 21 * MILLIS_PER_DAY);
        replica.complete(id).unwrap();

        assert_eq!(replica.missed_occurrences(id), Vec::<Date>::new());
        assert_eq!(replica.missed_occurrences(TaskId(99)), Vec::<Date>::new());
    }

    #[test]
    fn skipping_a_later_occurrence_in_advance_records_it_and_keeps_the_due_date() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);

        replica.skip_occurrence_on(id, day(11, 16)).unwrap();

        assert_eq!(replica.task(id).unwrap().due(), Some(day(11, 2)));
        let occurrence = replica.occurrence(id, day(11, 16)).unwrap();
        assert_eq!(
            occurrence.resolution(),
            resolution(Outcome::Skipped, TUESDAY)
        );
    }

    #[test]
    fn moving_on_passes_over_occurrences_skipped_in_advance() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);
        replica.skip_occurrence_on(id, day(11, 9)).unwrap();
        replica.skip_occurrence_on(id, day(11, 16)).unwrap();

        replica.complete(id).unwrap();
        assert_eq!(replica.task(id).unwrap().due(), Some(day(11, 23)));

        replica.skip_occurrence_on(id, day(11, 30)).unwrap();
        replica.skip_occurrence(id).unwrap();
        assert_eq!(replica.task(id).unwrap().due(), Some(day(12, 7)));
    }

    #[test]
    fn skipping_the_occurrence_due_on_its_date_moves_on() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);

        replica.skip_occurrence_on(id, day(11, 2)).unwrap();

        assert_eq!(replica.task(id).unwrap().due(), Some(day(11, 9)));
        let occurrence = replica.occurrence(id, day(11, 2)).unwrap();
        assert_eq!(occurrence.outcome(), Some(Outcome::Skipped));
    }

    #[test]
    fn skipping_a_missed_occurrence_resolves_it() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);
        set_now(&mut replica, TUESDAY + 21 * MILLIS_PER_DAY);
        replica.complete(id).unwrap();

        replica.skip_occurrence_on(id, day(11, 16)).unwrap();

        assert_eq!(replica.task(id).unwrap().due(), Some(day(11, 30)));
        assert_eq!(
            replica.missed_occurrences(id),
            vec![day(11, 9), day(11, 23)]
        );
    }

    #[test]
    fn a_paused_task_resumes_past_occurrences_skipped_in_advance() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);
        replica.pause_recurrence(id).unwrap();

        replica.skip_occurrence_on(id, day(11, 9)).unwrap();
        replica.resume_recurrence(id).unwrap();

        assert_eq!(replica.task(id).unwrap().due(), Some(day(11, 16)));
    }

    #[test]
    fn skipping_in_advance_needs_an_occurrence_of_a_rule_from_the_due_date() {
        let mut replica = replica();
        let once = replica.create("milk").unwrap();
        let (mut weekly, id) = weekly_task(RecurrenceBasis::Due);
        let (mut haircut, from_completion) = weekly_task(RecurrenceBasis::Completion);
        let pending = weekly.pending_ops().len();

        assert_eq!(
            replica.skip_occurrence_on(once, day(11, 9)),
            Err(CommandError::NotRepeating(once))
        );
        assert_eq!(
            haircut.skip_occurrence_on(from_completion, day(11, 9)),
            Err(CommandError::CountedFromCompletion(from_completion))
        );
        for date in [day(11, 3), day(10, 26)] {
            assert_eq!(
                weekly.skip_occurrence_on(id, date),
                Err(CommandError::NotAnOccurrence { task: id, date })
            );
        }
        assert_eq!(weekly.pending_ops().len(), pending);
    }

    #[test]
    fn undoing_a_skip_in_advance_lets_the_task_become_due_then() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);
        replica.skip_occurrence_on(id, day(11, 9)).unwrap();

        replica.unskip_occurrence(id, day(11, 9)).unwrap();

        assert_eq!(replica.occurrence(id, day(11, 9)).unwrap().outcome(), None);
        assert_eq!(replica.occurrence_counts(id), OccurrenceCounts::default());
        replica.complete(id).unwrap();
        assert_eq!(replica.task(id).unwrap().due(), Some(day(11, 9)));
    }

    #[test]
    fn undoing_a_skip_keeps_the_due_date_and_leaves_the_occurrence_missed() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);
        replica.skip_occurrence(id).unwrap();

        replica.unskip_occurrence(id, day(11, 2)).unwrap();

        assert_eq!(replica.task(id).unwrap().due(), Some(day(11, 9)));
        assert_eq!(replica.missed_occurrences(id), vec![day(11, 2)]);
    }

    #[test]
    fn only_a_skipped_occurrence_can_be_unskipped() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);
        replica.complete(id).unwrap();
        let pending = replica.pending_ops().len();

        for date in [day(11, 2), day(11, 16)] {
            assert_eq!(
                replica.unskip_occurrence(id, date),
                Err(CommandError::NotSkipped { task: id, date })
            );
        }
        assert_eq!(replica.pending_ops().len(), pending);
    }
}
