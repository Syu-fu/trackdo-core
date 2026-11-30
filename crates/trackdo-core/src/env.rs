//! Environment capabilities injected by the host, keeping the core free of I/O.

use crate::date::Date;
use crate::folder::FolderId;
use crate::op::OpId;
use crate::tag::TagId;
use crate::task::TaskId;
use crate::time_entry::TimeEntryId;

/// Source of physical time.
pub trait Clock {
    /// Milliseconds since the Unix epoch. May go backwards; the HLC absorbs it.
    fn now_millis(&self) -> u64;
    /// The date where the device is, which only the host knows the time zone
    /// of. See [`Date::from_unix_days`].
    fn today(&self) -> Date;
}

/// Source of globally unique identifiers, typically UUIDv7.
pub trait IdGen {
    fn task_id(&mut self) -> TaskId;
    fn time_entry_id(&mut self) -> TimeEntryId;
    /// For a tag whose name-derived id is taken; see
    /// [`TagId::for_name`].
    fn tag_id(&mut self) -> TagId;
    /// For a folder whose name-derived id is taken; see
    /// [`FolderId::for_name`].
    fn folder_id(&mut self) -> FolderId;
    fn op_id(&mut self) -> OpId;
}
