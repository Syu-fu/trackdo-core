//! Sending writes again when the server's log was replaced.

use std::collections::BTreeMap;

use super::{Replica, Snapshot};
use crate::env::{Clock, IdGen};
use crate::folder::Folder;
use crate::hlc::Hlc;
use crate::occurrence::Occurrence;
use crate::op::{Op, OpTarget};
use crate::tag::Tag;
use crate::task::Task;
use crate::time_entry::TimeEntry;

impl<C: Clock, G: IdGen> Replica<C, G> {
    /// Queues every write this replica holds that `snapshot`, of a replaced
    /// log, lacks: writes acknowledged by the old log may be lost with it.
    ///
    /// Writes keep their original timestamps, so they never override what
    /// was written after them, and replicas sending the same write again
    /// change nothing. Writes still pending are sent anyway.
    pub(super) fn republish(&mut self, snapshot: &Snapshot) {
        let missing: Vec<(OpTarget, Hlc)> = self
            .missing_task_writes(&snapshot.tasks)
            .chain(self.missing_entry_writes(&snapshot.time_entries))
            .chain(self.missing_tag_writes(&snapshot.tags))
            .chain(self.missing_folder_writes(&snapshot.folders))
            .chain(self.missing_occurrence_writes(&snapshot.occurrences))
            .filter(|(target, hlc)| {
                !self
                    .pending
                    .iter()
                    .any(|op| op.hlc == *hlc && op.target == *target)
            })
            .collect();
        for (target, hlc) in missing {
            let op_id = self.ids.op_id();
            self.pending.push(Op { op_id, hlc, target });
        }
    }

    fn missing_task_writes(&self, snapshot: &[Task]) -> impl Iterator<Item = (OpTarget, Hlc)> {
        let known: BTreeMap<_, _> = snapshot.iter().map(|task| (task.id(), task)).collect();
        self.tasks.values().flat_map(move |task| {
            let held = known
                .get(&task.id())
                .map_or_else(|| Task::empty(task.id()), |&task| task.clone());
            task.writes()
                .filter(move |(change, hlc)| held.apply(change, *hlc) != held)
                .map(|(change, hlc)| {
                    let task_id = task.id();
                    (OpTarget::Task { task_id, change }, hlc)
                })
        })
    }

    fn missing_tag_writes(&self, snapshot: &[Tag]) -> impl Iterator<Item = (OpTarget, Hlc)> {
        let known: BTreeMap<_, _> = snapshot.iter().map(|tag| (tag.id(), tag)).collect();
        self.tags.values().flat_map(move |tag| {
            let held = known
                .get(&tag.id())
                .map_or_else(|| Tag::empty(tag.id()), |&tag| tag.clone());
            tag.writes()
                .filter(move |(change, hlc)| held.apply(change, *hlc) != held)
                .map(|(change, hlc)| {
                    let tag_id = tag.id();
                    (OpTarget::Tag { tag_id, change }, hlc)
                })
        })
    }

    fn missing_folder_writes(&self, snapshot: &[Folder]) -> impl Iterator<Item = (OpTarget, Hlc)> {
        let known: BTreeMap<_, _> = snapshot
            .iter()
            .map(|folder| (folder.id(), folder))
            .collect();
        self.folders.values().flat_map(move |folder| {
            let held = known
                .get(&folder.id())
                .map_or_else(|| Folder::empty(folder.id()), |&folder| folder.clone());
            folder
                .writes()
                .filter(move |(change, hlc)| held.apply(change, *hlc) != held)
                .map(|(change, hlc)| {
                    let folder_id = folder.id();
                    (OpTarget::Folder { folder_id, change }, hlc)
                })
        })
    }

    fn missing_occurrence_writes(
        &self,
        snapshot: &[Occurrence],
    ) -> impl Iterator<Item = (OpTarget, Hlc)> {
        let known: BTreeMap<_, _> = snapshot
            .iter()
            .map(|occurrence| (occurrence.key(), occurrence))
            .collect();
        self.occurrences.values().flat_map(move |occurrence| {
            let (task_id, date) = occurrence.key();
            let held = known.get(&occurrence.key()).map_or_else(
                || Occurrence::empty(task_id, date),
                |&occurrence| occurrence.clone(),
            );
            occurrence
                .writes()
                .filter(move |(change, hlc)| held.apply(change, *hlc) != held)
                .map(move |(change, hlc)| {
                    let target = OpTarget::Occurrence {
                        task_id,
                        date,
                        change,
                    };
                    (target, hlc)
                })
        })
    }

    fn missing_entry_writes(
        &self,
        snapshot: &[TimeEntry],
    ) -> impl Iterator<Item = (OpTarget, Hlc)> {
        let known: BTreeMap<_, _> = snapshot.iter().map(|entry| (entry.id(), entry)).collect();
        self.entries.values().flat_map(move |entry| {
            let held = known.get(&entry.id()).map_or_else(
                || TimeEntry::empty(entry.id(), entry.task_id()),
                |&entry| entry.clone(),
            );
            entry
                .writes()
                .filter(move |(change, hlc)| held.apply(change, *hlc) != held)
                .map(|(change, hlc)| {
                    let target = OpTarget::TimeEntry {
                        entry_id: entry.id(),
                        task_id: entry.task_id(),
                        change,
                    };
                    (target, hlc)
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::Snapshot;
    use super::super::test_support::*;
    use crate::date::Date;
    use crate::folder::{Folder, FolderChange, FolderId, FolderName};
    use crate::hlc::Hlc;
    use crate::occurrence::{OccurrenceChange, Outcome, Resolution};
    use crate::op::{LogId, Op, OpId, OpTarget, Seq};
    use crate::tag::{Tag, TagChange, TagId, TagName};
    use crate::task::{Task, TaskChange, TaskId, TaskStatus};
    use crate::time_entry::{TimeEntry, TimeEntryChange, TimeEntryId, Timestamp};

    const RESTORED: LogId = LogId(2);
    const TASK: TaskId = TaskId(500);

    fn snapshot(log_id: LogId, tasks: Vec<Task>, time_entries: Vec<TimeEntry>) -> Snapshot {
        Snapshot {
            log_id,
            tasks,
            time_entries,
            tags: Vec::new(),
            folders: Vec::new(),
            occurrences: Vec::new(),
            seq: None,
        }
    }

    fn task_op(op_id: u128, wall: u64, change: TaskChange) -> Op {
        Op::task(OpId(op_id), TASK, Hlc::new(wall, 0, OTHER), change)
    }

    /// A replica on `LOG` that received `ops` from the server and has
    /// nothing pending.
    fn synced(ops: &[Op]) -> TestReplica {
        let mut replica = replica();
        replica
            .apply_snapshot(&snapshot(LOG, Vec::new(), Vec::new()))
            .unwrap();
        for (seq, op) in ops.iter().enumerate() {
            replica.apply_remote(op, Seq(seq as u64 + 1)).unwrap();
        }
        replica
    }

    fn writes(replica: &TestReplica) -> Vec<(OpTarget, Hlc)> {
        replica
            .pending_ops()
            .iter()
            .map(|op| (op.target.clone(), op.hlc))
            .collect()
    }

    #[test]
    fn republishes_writes_a_replaced_log_lacks() {
        let renamed = task_op(900, NOW - 10, TaskChange::Title(title("milk")));
        let mut replica = synced(&[renamed.clone()]);

        replica
            .apply_snapshot(&snapshot(RESTORED, Vec::new(), Vec::new()))
            .unwrap();

        assert_eq!(writes(&replica), vec![(renamed.target, renamed.hlc)]);
        assert_ne!(replica.pending_ops()[0].op_id, renamed.op_id);
    }

    #[test]
    fn republishes_tag_writes_a_replaced_log_lacks() {
        let named = Op::tag(
            OpId(900),
            TagId(7),
            Hlc::new(NOW - 10, 0, OTHER),
            TagChange::Name(TagName::new("work").unwrap()),
        );
        let deleted = Op::tag(
            OpId(901),
            TagId(7),
            Hlc::new(NOW - 5, 0, OTHER),
            TagChange::Deleted(true),
        );
        let mut replica = synced(&[named.clone(), deleted.clone()]);
        let restored = Snapshot {
            tags: vec![
                Tag::empty(TagId(7))
                    .apply(&TagChange::Name(TagName::new("work").unwrap()), named.hlc),
            ],
            ..snapshot(RESTORED, Vec::new(), Vec::new())
        };

        replica.apply_snapshot(&restored).unwrap();

        assert_eq!(writes(&replica), vec![(deleted.target, deleted.hlc)]);
    }

    #[test]
    fn republishes_folder_writes_a_replaced_log_lacks() {
        let named = Op::folder(
            OpId(900),
            FolderId(7),
            Hlc::new(NOW - 10, 0, OTHER),
            FolderChange::Name(FolderName::new("work").unwrap()),
        );
        let deleted = Op::folder(
            OpId(901),
            FolderId(7),
            Hlc::new(NOW - 5, 0, OTHER),
            FolderChange::Deleted(true),
        );
        let mut replica = synced(&[named.clone(), deleted.clone()]);
        let restored = Snapshot {
            folders: vec![Folder::empty(FolderId(7)).apply(
                &FolderChange::Name(FolderName::new("work").unwrap()),
                named.hlc,
            )],
            ..snapshot(RESTORED, Vec::new(), Vec::new())
        };

        replica.apply_snapshot(&restored).unwrap();

        assert_eq!(writes(&replica), vec![(deleted.target, deleted.hlc)]);
    }

    #[test]
    fn republishes_occurrence_writes_a_replaced_log_lacks() {
        let skipped = Op::occurrence(
            OpId(900),
            TASK,
            Date::new(2026, 11, 2).unwrap(),
            Hlc::new(NOW - 10, 0, OTHER),
            OccurrenceChange::Resolution(Some(Resolution {
                outcome: Outcome::Skipped,
                at: Timestamp(NOW - 10),
            })),
        );
        let mut replica = synced(&[skipped.clone()]);

        replica
            .apply_snapshot(&snapshot(RESTORED, Vec::new(), Vec::new()))
            .unwrap();

        assert_eq!(writes(&replica), vec![(skipped.target, skipped.hlc)]);
    }

    #[test]
    fn republishes_only_registers_newer_than_the_snapshot() {
        let renamed = task_op(900, NOW - 10, TaskChange::Title(title("milk")));
        let done = task_op(901, NOW - 10, TaskChange::Status(TaskStatus::Done));
        let mut replica = synced(&[renamed, done.clone()]);
        let restored = Task::empty(TASK)
            .apply(
                &TaskChange::Title(title("eggs")),
                Hlc::new(NOW - 5, 0, OTHER),
            )
            .apply(
                &TaskChange::Status(TaskStatus::Todo),
                Hlc::new(NOW - 20, 0, OTHER),
            );

        replica
            .apply_snapshot(&snapshot(RESTORED, vec![restored], Vec::new()))
            .unwrap();

        assert_eq!(writes(&replica), vec![(done.target, done.hlc)]);
        assert_eq!(replica.task(TASK).unwrap().title(), Some(&title("eggs")));
    }

    #[test]
    fn republishes_time_entries() {
        let entry = TimeEntryId(600);
        let started = Op::time_entry(
            OpId(900),
            entry,
            TASK,
            Hlc::new(NOW - 10, 0, OTHER),
            TimeEntryChange::StartedAt(Timestamp(NOW - 100)),
        );
        let stopped = Op::time_entry(
            OpId(901),
            entry,
            TASK,
            Hlc::new(NOW - 10, 1, OTHER),
            TimeEntryChange::StoppedAt(Some(Timestamp(NOW - 50))),
        );
        let mut replica = synced(&[started.clone(), stopped.clone()]);

        replica
            .apply_snapshot(&snapshot(RESTORED, Vec::new(), Vec::new()))
            .unwrap();

        assert_eq!(
            writes(&replica),
            vec![(started.target, started.hlc), (stopped.target, stopped.hlc)]
        );
    }

    #[test]
    fn pending_writes_are_not_republished() {
        let mut replica = replica();
        replica.create("milk").unwrap();
        let pending = replica.pending_ops().to_vec();

        replica
            .apply_snapshot(&snapshot(RESTORED, Vec::new(), Vec::new()))
            .unwrap();

        assert_eq!(replica.pending_ops(), pending.as_slice());
    }

    #[test]
    fn snapshot_of_the_same_log_republishes_nothing() {
        let renamed = task_op(900, NOW - 10, TaskChange::Title(title("milk")));
        let mut replica = synced(&[renamed]);

        replica
            .apply_snapshot(&snapshot(LOG, Vec::new(), Vec::new()))
            .unwrap();

        assert!(replica.pending_ops().is_empty());
    }
}
