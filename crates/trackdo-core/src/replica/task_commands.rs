//! Commands on tasks.

use super::{CommandError, Replica};
use crate::date::Date;
use crate::env::{Clock, IdGen};
use crate::estimate::Estimate;
use crate::note::Note;
use crate::occurrence::Outcome;
use crate::op::OpTarget;
use crate::task::{TaskChange, TaskId, TaskPriority, TaskStatus};
use crate::time_entry::Timestamp;
use crate::title::Title;

impl<C: Clock, G: IdGen> Replica<C, G> {
    pub fn create(&mut self, title: &str) -> Result<TaskId, CommandError> {
        let title = Title::new(title)?;
        let id = self.ids.task_id();
        self.emit_task(
            id,
            vec![
                TaskChange::Title(title),
                TaskChange::Status(TaskStatus::Todo),
            ],
        )?;
        Ok(id)
    }

    pub fn rename(&mut self, id: TaskId, title: &str) -> Result<(), CommandError> {
        self.ensure_editable(id)?;
        let title = Title::new(title)?;
        self.emit_task(id, vec![TaskChange::Title(title)])
    }

    /// Also stops the task's running timer. A repeating task moves to its
    /// next occurrence instead; see [`Replica::set_recurrence`]. A paused one
    /// cannot be completed until it is resumed.
    pub fn complete(&mut self, id: TaskId) -> Result<(), CommandError> {
        self.ensure_editable(id)?;
        if self.tasks[&id].is_paused() {
            return Err(CommandError::Paused(id));
        }
        let stops = self.stop_running(self.now(), |entry| entry.task_id() == id);
        let completion = self.completion(id, Outcome::Done);
        self.emit(stops.into_iter().chain(completion).collect())
    }

    pub fn reopen(&mut self, id: TaskId) -> Result<(), CommandError> {
        self.ensure_editable(id)?;
        self.emit_task(id, vec![TaskChange::Status(TaskStatus::Todo)])
    }

    pub fn set_priority(&mut self, id: TaskId, priority: TaskPriority) -> Result<(), CommandError> {
        self.ensure_editable(id)?;
        self.emit_task(id, vec![TaskChange::Priority(priority)])
    }

    /// An empty or whitespace-only note removes the note.
    pub fn set_note(&mut self, id: TaskId, note: &str) -> Result<(), CommandError> {
        self.ensure_editable(id)?;
        let note = Note::new(note)?;
        self.emit_task(id, vec![TaskChange::Note(note)])
    }

    /// `None` clears the due date.
    pub fn set_due(&mut self, id: TaskId, due: Option<Date>) -> Result<(), CommandError> {
        self.ensure_editable(id)?;
        self.emit_task(id, vec![TaskChange::Due(due)])
    }

    /// Plans the task for `at`, which may be in the past; `None` unschedules
    /// it.
    pub fn schedule(&mut self, id: TaskId, at: Option<Timestamp>) -> Result<(), CommandError> {
        self.ensure_editable(id)?;
        self.emit_task(id, vec![TaskChange::ScheduledAt(at)])
    }

    /// `None` clears the estimate.
    pub fn set_estimate(
        &mut self,
        id: TaskId,
        estimate: Option<Estimate>,
    ) -> Result<(), CommandError> {
        self.ensure_editable(id)?;
        self.emit_task(id, vec![TaskChange::Estimate(estimate)])
    }

    /// Deletes the task together with every task below it, stopping their
    /// running timers.
    pub fn delete(&mut self, id: TaskId) -> Result<(), CommandError> {
        self.ensure_editable(id)?;
        self.delete_subtree(id)
    }

    /// Also stops running timers of the task and of every task below it.
    fn delete_subtree(&mut self, id: TaskId) -> Result<(), CommandError> {
        let tree = self.hierarchy();
        let stops = self.stop_running(self.now(), |entry| tree.is_within(entry.task_id(), id));
        self.emit_with_stops(stops, id, TaskChange::Deleted(true))
    }

    fn emit_with_stops(
        &mut self,
        stops: Vec<OpTarget>,
        id: TaskId,
        change: TaskChange,
    ) -> Result<(), CommandError> {
        let task = OpTarget::Task {
            task_id: id,
            change,
        };
        self.emit(stops.into_iter().chain([task]).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;
    use super::*;
    use crate::note::{MAX_NOTE_CHARS, NoteError};
    use crate::title::TitleError;

    #[test]
    fn create_adds_todo_task_with_title() {
        let mut replica = replica();

        let id = replica.create("  buy milk ").unwrap();

        let task = replica.task(id).unwrap();
        assert_eq!(task.title(), Some(&title("buy milk")));
        assert_eq!(task.status(), TaskStatus::Todo);
        assert!(!task.is_deleted());
    }

    #[test]
    fn create_emits_title_and_status_ops() {
        let mut replica = replica();

        let id = replica.create("buy milk").unwrap();

        assert_eq!(
            changes(&replica),
            vec![
                TaskChange::Title(title("buy milk")),
                TaskChange::Status(TaskStatus::Todo),
            ]
        );
        assert!(replica.pending_ops().iter().all(|op| matches!(
            op.target,
            OpTarget::Task { task_id, .. } if task_id == id
        )));
    }

    #[test]
    fn create_rejects_invalid_title_without_side_effects() {
        let mut replica = replica();

        let result = replica.create("   ");

        assert_eq!(result, Err(CommandError::Title(TitleError::Empty)));
        assert_eq!(replica.tasks().count(), 0);
        assert!(replica.pending_ops().is_empty());
    }

    #[test]
    fn emitted_ops_have_unique_ids_and_increasing_timestamps() {
        let mut replica = replica();

        let id = replica.create("a").unwrap();
        replica.rename(id, "b").unwrap();
        replica.complete(id).unwrap();

        let ops = replica.pending_ops();
        assert!(ops.windows(2).all(|w| w[0].hlc < w[1].hlc));
        assert!(ops.windows(2).all(|w| w[0].op_id != w[1].op_id));
        assert!(ops.iter().all(|op| op.hlc.device() == DEVICE));
        assert!(ops.iter().all(|op| op.hlc.wall_ms() == NOW));
    }

    #[test]
    fn rename_updates_title() {
        let mut replica = replica();
        let id = replica.create("old").unwrap();

        replica.rename(id, "new").unwrap();

        assert_eq!(replica.task(id).unwrap().title(), Some(&title("new")));
        assert_eq!(
            changes(&replica).last(),
            Some(&TaskChange::Title(title("new")))
        );
    }

    #[test]
    fn rename_rejects_invalid_title() {
        let mut replica = replica();
        let id = replica.create("old").unwrap();

        let result = replica.rename(id, "a\nb");

        assert_eq!(
            result,
            Err(CommandError::Title(TitleError::ContainsLineBreak))
        );
        assert_eq!(replica.task(id).unwrap().title(), Some(&title("old")));
    }

    #[test]
    fn complete_and_reopen_toggle_status() {
        let mut replica = replica();
        let id = replica.create("a").unwrap();

        replica.complete(id).unwrap();
        assert_eq!(replica.task(id).unwrap().status(), TaskStatus::Done);

        replica.reopen(id).unwrap();
        assert_eq!(replica.task(id).unwrap().status(), TaskStatus::Todo);
    }

    #[test]
    fn set_priority_updates_priority() {
        let mut replica = replica();
        let id = replica.create("a").unwrap();

        replica.set_priority(id, TaskPriority::High).unwrap();

        assert_eq!(replica.task(id).unwrap().priority(), TaskPriority::High);
        assert_eq!(
            changes(&replica).last(),
            Some(&TaskChange::Priority(TaskPriority::High))
        );
    }

    #[test]
    fn set_note_updates_and_clears_note() {
        let mut replica = replica();
        let id = replica.create("a").unwrap();

        replica.set_note(id, "ask for\r\nthe receipt \n").unwrap();
        assert_eq!(
            replica.task(id).unwrap().note().map(Note::as_str),
            Some("ask for\nthe receipt")
        );

        replica.set_note(id, "  ").unwrap();
        assert_eq!(replica.task(id).unwrap().note(), None);
        assert_eq!(
            changes(&replica).last(),
            Some(&TaskChange::Note(Note::default()))
        );
    }

    #[test]
    fn set_due_sets_and_clears_due_date() {
        let mut replica = replica();
        let id = replica.create("a").unwrap();
        let due = Date::new(2026, 10, 31).unwrap();

        replica.set_due(id, Some(due)).unwrap();
        assert_eq!(replica.task(id).unwrap().due(), Some(due));

        replica.set_due(id, None).unwrap();
        assert_eq!(replica.task(id).unwrap().due(), None);
        assert_eq!(changes(&replica).last(), Some(&TaskChange::Due(None)));
    }

    #[test]
    fn set_estimate_sets_and_clears_estimate() {
        let mut replica = replica();
        let id = replica.create("a").unwrap();
        let estimate = Estimate::from_minutes(45).unwrap();

        replica.set_estimate(id, Some(estimate)).unwrap();
        assert_eq!(replica.task(id).unwrap().estimate(), Some(estimate));

        replica.set_estimate(id, None).unwrap();
        assert_eq!(replica.task(id).unwrap().estimate(), None);
        assert_eq!(changes(&replica).last(), Some(&TaskChange::Estimate(None)));
    }

    #[test]
    fn schedule_sets_and_clears_scheduled_time() {
        let mut replica = replica();
        let id = replica.create("a").unwrap();
        let at = Timestamp(NOW + 3_600_000);

        replica.schedule(id, Some(at)).unwrap();
        assert_eq!(replica.task(id).unwrap().scheduled_at(), Some(at));

        replica.schedule(id, None).unwrap();
        assert_eq!(replica.task(id).unwrap().scheduled_at(), None);
        assert_eq!(
            changes(&replica).last(),
            Some(&TaskChange::ScheduledAt(None))
        );
    }

    #[test]
    fn set_note_rejects_too_long_note() {
        let mut replica = replica();
        let id = replica.create("a").unwrap();
        let pending_before = replica.pending_ops().len();

        let result = replica.set_note(id, &"a".repeat(MAX_NOTE_CHARS + 1));

        assert!(matches!(
            result,
            Err(CommandError::Note(NoteError::TooLong { .. }))
        ));
        assert_eq!(replica.pending_ops().len(), pending_before);
    }

    #[test]
    fn delete_marks_task_as_deleted() {
        let mut replica = replica();
        let id = replica.create("a").unwrap();

        replica.delete(id).unwrap();

        assert!(replica.task(id).unwrap().is_deleted());
        assert_eq!(changes(&replica).last(), Some(&TaskChange::Deleted(true)));
    }

    #[test]
    fn commands_on_unknown_task_fail() {
        let mut replica = replica();
        let unknown = TaskId(999);

        assert_eq!(
            replica.rename(unknown, "a"),
            Err(CommandError::NotFound(unknown))
        );
        assert_eq!(
            replica.complete(unknown),
            Err(CommandError::NotFound(unknown))
        );
        assert_eq!(
            replica.reopen(unknown),
            Err(CommandError::NotFound(unknown))
        );
        assert_eq!(
            replica.delete(unknown),
            Err(CommandError::NotFound(unknown))
        );
        assert_eq!(
            replica.set_priority(unknown, TaskPriority::Low),
            Err(CommandError::NotFound(unknown))
        );
        assert_eq!(
            replica.set_note(unknown, "a"),
            Err(CommandError::NotFound(unknown))
        );
        assert_eq!(
            replica.set_due(unknown, None),
            Err(CommandError::NotFound(unknown))
        );
        assert_eq!(
            replica.schedule(unknown, None),
            Err(CommandError::NotFound(unknown))
        );
        assert!(replica.pending_ops().is_empty());
    }

    #[test]
    fn commands_on_deleted_task_fail() {
        let mut replica = replica();
        let id = replica.create("a").unwrap();
        replica.delete(id).unwrap();
        let pending_before = replica.pending_ops().len();

        assert_eq!(replica.rename(id, "b"), Err(CommandError::Deleted(id)));
        assert_eq!(replica.complete(id), Err(CommandError::Deleted(id)));
        assert_eq!(replica.reopen(id), Err(CommandError::Deleted(id)));
        assert_eq!(replica.delete(id), Err(CommandError::Deleted(id)));
        assert_eq!(
            replica.set_priority(id, TaskPriority::Low),
            Err(CommandError::Deleted(id))
        );
        assert_eq!(replica.set_note(id, "a"), Err(CommandError::Deleted(id)));
        assert_eq!(replica.set_due(id, None), Err(CommandError::Deleted(id)));
        assert_eq!(replica.schedule(id, None), Err(CommandError::Deleted(id)));
        assert_eq!(
            replica.set_estimate(id, None),
            Err(CommandError::Deleted(id))
        );
        assert_eq!(replica.pending_ops().len(), pending_before);
    }
}
