//! Pausing and resuming repeating tasks.

use super::{CommandError, Replica};
use crate::env::{Clock, IdGen};
use crate::task::{Task, TaskChange, TaskId, TaskStatus};

impl<C: Clock, G: IdGen> Replica<C, G> {
    /// Stops `id` repeating for now. The task loses its due date and its
    /// schedule, so it shows up nowhere until it is resumed, and cannot be
    /// completed meanwhile. Pausing a paused task does nothing.
    pub fn pause_recurrence(&mut self, id: TaskId) -> Result<(), CommandError> {
        let task = self.repeating(id)?;
        if task.is_paused() {
            return Ok(());
        }
        let mut changes = vec![TaskChange::Paused(true), TaskChange::Due(None)];
        if task.scheduled_at().is_some() {
            changes.push(TaskChange::ScheduledAt(None));
        }
        self.emit_task(id, changes)
    }

    /// Lets a paused `id` repeat again from today, skipping the occurrences
    /// missed while paused and passing over ones skipped in advance. A new occurrence begins: the task becomes due
    /// on the date it would next be due if done today, and is to do. Once
    /// the rule has ended, the task stays without a due date. Resuming a
    /// task that is not paused does nothing.
    pub fn resume_recurrence(&mut self, id: TaskId) -> Result<(), CommandError> {
        let task = self.repeating(id)?;
        if !task.is_paused() {
            return Ok(());
        }
        let next = task.recurrence().and_then(|recurrence| {
            recurrence.next_due_except(None, self.clock.today(), |date| {
                self.is_dealt_with(id, date)
            })
        });
        let mut changes = vec![TaskChange::Paused(false)];
        if let Some(next) = next {
            changes.extend([
                TaskChange::Due(Some(next)),
                TaskChange::OccurrenceStart(self.now()),
            ]);
        }
        if task.status() == TaskStatus::Done {
            changes.push(TaskChange::Status(TaskStatus::Todo));
        }
        self.emit_task(id, changes)
    }

    /// The task `id`, editable and repeating.
    pub(super) fn repeating(&self, id: TaskId) -> Result<&Task, CommandError> {
        self.ensure_editable(id)?;
        let task = &self.tasks[&id];
        if task.recurrence().is_none() {
            return Err(CommandError::NotRepeating(id));
        }
        Ok(task)
    }
}

#[cfg(test)]
mod tests {
    use super::super::CommandError;
    use super::super::test_support::*;
    use crate::date::Date;
    use crate::hlc::Hlc;
    use crate::op::{Op, OpId, Seq};
    use crate::recurrence::RecurrenceBasis;
    use crate::task::{TaskChange, TaskId, TaskStatus};
    use crate::time_entry::Timestamp;

    const MILLIS_PER_DAY: u64 = 86_400_000;
    /// Tuesday, November 3rd.
    const TUESDAY: u64 = 20_760 * MILLIS_PER_DAY + 1;

    fn day(month: u8, day: u8) -> Date {
        Date::new(2026, month, day).unwrap()
    }

    /// A replica on Tuesday, November 3rd, with a task due Monday the 2nd
    /// repeating every Monday.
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

    fn paused_task(basis: RecurrenceBasis) -> (TestReplica, TaskId) {
        let (mut replica, id) = weekly_task(basis);
        replica.pause_recurrence(id).unwrap();
        (replica, id)
    }

    #[test]
    fn pausing_clears_the_due_date() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);
        let before = changes(&replica).len();

        replica.pause_recurrence(id).unwrap();

        let task = replica.task(id).unwrap();
        assert!(task.is_paused());
        assert_eq!(task.due(), None);
        assert_eq!(
            changes(&replica)[before..],
            [TaskChange::Paused(true), TaskChange::Due(None)]
        );
    }

    #[test]
    fn pausing_unschedules_the_task() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);
        replica.schedule(id, Some(Timestamp(TUESDAY))).unwrap();

        replica.pause_recurrence(id).unwrap();

        assert_eq!(replica.task(id).unwrap().scheduled_at(), None);
    }

    #[test]
    fn pausing_a_paused_task_writes_nothing() {
        let (mut replica, id) = paused_task(RecurrenceBasis::Due);
        let before = replica.pending_ops().len();

        replica.pause_recurrence(id).unwrap();

        assert_eq!(replica.pending_ops().len(), before);
    }

    #[test]
    fn pausing_needs_a_repeating_task() {
        let mut replica = replica();
        let id = replica.create("once").unwrap();

        assert_eq!(
            replica.pause_recurrence(id),
            Err(CommandError::NotRepeating(id))
        );
        assert_eq!(
            replica.resume_recurrence(id),
            Err(CommandError::NotRepeating(id))
        );
    }

    #[test]
    fn pausing_needs_an_editable_task() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);
        replica.delete(id).unwrap();

        assert_eq!(replica.pause_recurrence(id), Err(CommandError::Deleted(id)));
        assert_eq!(
            replica.resume_recurrence(id),
            Err(CommandError::Deleted(id))
        );
    }

    #[test]
    fn completing_a_paused_task_is_rejected() {
        let (mut replica, id) = paused_task(RecurrenceBasis::Due);
        replica.start(id).unwrap();
        let before = replica.pending_ops().len();

        assert_eq!(replica.complete(id), Err(CommandError::Paused(id)));
        assert_eq!(replica.pending_ops().len(), before);
        assert!(replica.is_in_progress(id));
    }

    #[test]
    fn resuming_starts_the_first_occurrence_from_today() {
        let (mut replica, id) = paused_task(RecurrenceBasis::Due);
        let wednesday = (20_760 + 15) * MILLIS_PER_DAY;
        set_now(&mut replica, wednesday);
        let before = changes(&replica).len();

        replica.resume_recurrence(id).unwrap();

        let task = replica.task(id).unwrap();
        assert!(!task.is_paused());
        assert_eq!(task.due(), Some(day(11, 23)));
        assert_eq!(
            changes(&replica)[before..],
            [
                TaskChange::Paused(false),
                TaskChange::Due(Some(day(11, 23))),
                TaskChange::OccurrenceStart(Timestamp(wednesday)),
            ]
        );
    }

    #[test]
    fn resuming_on_an_occurrence_makes_it_due_today() {
        let (mut replica, id) = paused_task(RecurrenceBasis::Due);
        set_now(&mut replica, (20_760 + 13) * MILLIS_PER_DAY);

        replica.resume_recurrence(id).unwrap();

        assert_eq!(replica.task(id).unwrap().due(), Some(day(11, 16)));
    }

    #[test]
    fn resuming_from_completion_counts_from_today() {
        let mut replica = replica();
        set_now(&mut replica, TUESDAY);
        let id = replica.create("haircut").unwrap();
        replica
            .set_recurrence(id, "FREQ=DAILY;INTERVAL=14", RecurrenceBasis::Completion)
            .unwrap();
        replica.pause_recurrence(id).unwrap();
        set_now(&mut replica, (20_760 + 3) * MILLIS_PER_DAY);

        replica.resume_recurrence(id).unwrap();

        assert_eq!(replica.task(id).unwrap().due(), Some(day(11, 20)));
    }

    #[test]
    fn resuming_an_ended_rule_leaves_the_task_without_a_due_date() {
        let mut replica = replica();
        set_now(&mut replica, TUESDAY);
        let id = replica.create("twice").unwrap();
        replica
            .set_recurrence(id, "FREQ=DAILY;COUNT=2", RecurrenceBasis::Due)
            .unwrap();
        replica.pause_recurrence(id).unwrap();
        set_now(&mut replica, (20_760 + 7) * MILLIS_PER_DAY);
        let before = changes(&replica).len();

        replica.resume_recurrence(id).unwrap();

        assert_eq!(replica.task(id).unwrap().due(), None);
        assert_eq!(changes(&replica)[before..], [TaskChange::Paused(false)]);
    }

    #[test]
    fn resuming_reopens_a_task_completed_elsewhere() {
        let (mut replica, id) = paused_task(RecurrenceBasis::Due);
        let done = Op::task(
            OpId(900),
            id,
            Hlc::new(TUESDAY + 1, 0, OTHER),
            TaskChange::Status(TaskStatus::Done),
        );
        replica.apply_remote(&done, Seq(1)).unwrap();

        replica.resume_recurrence(id).unwrap();

        assert_eq!(replica.task(id).unwrap().status(), TaskStatus::Todo);
    }

    #[test]
    fn resuming_a_running_task_writes_nothing() {
        let (mut replica, id) = weekly_task(RecurrenceBasis::Due);
        let before = replica.pending_ops().len();

        replica.resume_recurrence(id).unwrap();

        assert_eq!(replica.pending_ops().len(), before);
    }

    #[test]
    fn changing_the_rule_of_a_paused_task_keeps_it_paused() {
        let (mut replica, id) = paused_task(RecurrenceBasis::Due);

        replica
            .set_recurrence(id, "FREQ=DAILY", RecurrenceBasis::Due)
            .unwrap();

        let task = replica.task(id).unwrap();
        assert!(task.is_paused());
        assert_eq!(task.due(), None);
        assert_eq!(task.recurrence().unwrap().start(), day(11, 3));
    }

    #[test]
    fn clearing_the_rule_of_a_paused_task_unpauses_it() {
        let (mut replica, id) = paused_task(RecurrenceBasis::Due);

        replica.clear_recurrence(id).unwrap();
        replica
            .set_recurrence(id, "FREQ=DAILY", RecurrenceBasis::Due)
            .unwrap();

        let task = replica.task(id).unwrap();
        assert!(!task.is_paused());
        assert_eq!(task.due(), Some(day(11, 3)));
    }
}
