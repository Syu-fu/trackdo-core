//! Operations: the unit of replication between replicas.

use crate::date::Date;
use crate::folder::{FolderChange, FolderId};
use crate::hlc::Hlc;
use crate::occurrence::OccurrenceChange;
use crate::tag::{TagChange, TagId};
use crate::task::{TaskChange, TaskId};
use crate::time_entry::{TimeEntryChange, TimeEntryId};

/// Unique per operation, so retransmitted operations can be deduplicated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OpId(pub u128);

/// Server-assigned position in the operation log. Strictly increasing per user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Seq(pub u64);

/// Identity of one server operation log. A new id means the log was replaced,
/// e.g. restored from a backup, so positions in the old log mean nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LogId(pub u128);

/// A write of one field of one entity at one point in time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Op {
    pub op_id: OpId,
    pub hlc: Hlc,
    pub target: OpTarget,
}

/// The entity an operation writes to, and the field change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpTarget {
    Task {
        task_id: TaskId,
        change: TaskChange,
    },
    /// Every time entry write carries its task, so an entry can be attributed
    /// even when its first write is the only one received so far.
    TimeEntry {
        entry_id: TimeEntryId,
        task_id: TaskId,
        change: TimeEntryChange,
    },
    Tag {
        tag_id: TagId,
        change: TagChange,
    },
    Folder {
        folder_id: FolderId,
        change: FolderChange,
    },
    /// An occurrence is identified by its task and the date it was due.
    Occurrence {
        task_id: TaskId,
        date: Date,
        change: OccurrenceChange,
    },
}

impl Op {
    pub const fn task(op_id: OpId, task_id: TaskId, hlc: Hlc, change: TaskChange) -> Self {
        Self {
            op_id,
            hlc,
            target: OpTarget::Task { task_id, change },
        }
    }

    pub const fn tag(op_id: OpId, tag_id: TagId, hlc: Hlc, change: TagChange) -> Self {
        Self {
            op_id,
            hlc,
            target: OpTarget::Tag { tag_id, change },
        }
    }

    pub const fn folder(op_id: OpId, folder_id: FolderId, hlc: Hlc, change: FolderChange) -> Self {
        Self {
            op_id,
            hlc,
            target: OpTarget::Folder { folder_id, change },
        }
    }

    pub const fn occurrence(
        op_id: OpId,
        task_id: TaskId,
        date: Date,
        hlc: Hlc,
        change: OccurrenceChange,
    ) -> Self {
        Self {
            op_id,
            hlc,
            target: OpTarget::Occurrence {
                task_id,
                date,
                change,
            },
        }
    }

    pub const fn time_entry(
        op_id: OpId,
        entry_id: TimeEntryId,
        task_id: TaskId,
        hlc: Hlc,
        change: TimeEntryChange,
    ) -> Self {
        Self {
            op_id,
            hlc,
            target: OpTarget::TimeEntry {
                entry_id,
                task_id,
                change,
            },
        }
    }
}
