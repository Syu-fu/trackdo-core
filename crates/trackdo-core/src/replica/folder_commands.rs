//! Commands on and queries of folders.

use std::cmp::Ordering;

use super::{CommandError, Replica};
use crate::env::{Clock, IdGen};
use crate::folder::{Folder, FolderChange, FolderId, FolderName};
use crate::hierarchy::Hierarchy;
use crate::op::OpTarget;
use crate::position::Position;
use crate::tag::TagColor;
use crate::task::{Task, TaskChange, TaskId};

impl<C: Clock, G: IdGen> Replica<C, G> {
    /// Creates a folder named `name`, listed last, and returns its id, or
    /// returns the id of the folder already named so.
    ///
    /// As with tags, a new folder takes the id derived from its name, so
    /// devices creating the same folder offline get one folder. Should a
    /// renamed or deleted folder hold that id, the new folder takes a fresh
    /// id instead.
    pub fn create_folder(&mut self, name: &str) -> Result<FolderId, CommandError> {
        let name = FolderName::new(name)?;
        if let Some(existing) = self.live_folder_named(&name) {
            return Ok(existing);
        }
        let derived = FolderId::for_name(&name);
        let id = if self.folders.contains_key(&derived) {
            self.ids.folder_id()
        } else {
            derived
        };
        let last = self
            .folders_in_order()
            .into_iter()
            .filter_map(Folder::position)
            .max();
        let position = Position::between(last, None);
        self.emit_folder(
            id,
            vec![FolderChange::Name(name), FolderChange::Position(position)],
        )?;
        Ok(id)
    }

    /// Fails with [`CommandError::FolderNameTaken`] when another folder has
    /// the name.
    pub fn rename_folder(&mut self, id: FolderId, name: &str) -> Result<(), CommandError> {
        self.ensure_folder_editable(id)?;
        let name = FolderName::new(name)?;
        if let Some(other) = self.live_folder_named(&name).filter(|&other| other != id) {
            return Err(CommandError::FolderNameTaken(other));
        }
        self.emit_folder(id, vec![FolderChange::Name(name)])
    }

    /// `None` removes the color.
    pub fn set_folder_color(
        &mut self,
        id: FolderId,
        color: Option<TagColor>,
    ) -> Result<(), CommandError> {
        self.ensure_folder_editable(id)?;
        self.emit_folder(id, vec![FolderChange::Color(color)])
    }

    /// Lists `id` right after the folder `after`, or first for `None`.
    pub fn move_folder(
        &mut self,
        id: FolderId,
        after: Option<FolderId>,
    ) -> Result<(), CommandError> {
        self.ensure_folder_editable(id)?;
        if let Some(after) = after {
            self.ensure_folder_editable(after)?;
        }
        if after == Some(id) {
            return Ok(());
        }
        let others: Vec<&Folder> = self
            .folders_in_order()
            .into_iter()
            .filter(|folder| folder.id() != id)
            .collect();
        let next = match after {
            Some(after) => others
                .iter()
                .position(|folder| folder.id() == after)
                .map(|i| i + 1),
            None => Some(0),
        };
        let before = after
            .and_then(|after| self.folders.get(&after))
            .and_then(Folder::position);
        let next = next
            .and_then(|i| others.get(i))
            .and_then(|folder| folder.position());
        let position = Position::between(before, next);
        self.emit_folder(id, vec![FolderChange::Position(position)])
    }

    /// The folder stays in storage as a tombstone. Its tasks are listed in no
    /// folder, and back in it should it be restored.
    pub fn delete_folder(&mut self, id: FolderId) -> Result<(), CommandError> {
        self.ensure_folder_editable(id)?;
        self.emit_folder(id, vec![FolderChange::Deleted(true)])
    }

    /// Files the top-level task `task` in `folder`, or in none for `None`.
    /// Tasks below it go along; they cannot be filed themselves.
    pub fn set_folder(
        &mut self,
        task: TaskId,
        folder: Option<FolderId>,
    ) -> Result<(), CommandError> {
        self.ensure_editable(task)?;
        if self.hierarchy().parent(task).is_some() {
            return Err(CommandError::NotTopLevel(task));
        }
        if let Some(folder) = folder {
            self.ensure_folder_editable(folder)?;
        }
        self.emit_task(task, vec![TaskChange::Folder(folder)])
    }

    /// The folder `task` is listed in: that of its top-level ancestor, or its
    /// own at the top level. `None` when that folder is deleted or not
    /// received yet.
    pub fn folder_of(&self, task: TaskId) -> Option<FolderId> {
        self.listed_folder(&self.hierarchy(), task)
    }

    /// Tasks listed in `folder`, or in no folder for `None`, ordered by id.
    /// Includes deleted tasks, as [`Self::tasks_tagged`] does.
    pub fn tasks_in_folder(&self, folder: Option<FolderId>) -> Vec<TaskId> {
        let tree = self.hierarchy();
        self.tasks
            .keys()
            .copied()
            .filter(|&task| self.listed_folder(&tree, task) == folder)
            .collect()
    }

    pub fn folder(&self, id: FolderId) -> Option<&Folder> {
        self.folders.get(&id)
    }

    /// All known folders, including deleted ones, ordered by id.
    pub fn folders(&self) -> impl Iterator<Item = &Folder> {
        self.folders.values()
    }

    /// Folders that are not deleted, as they are listed: by position, then
    /// by id. Folders whose position has not been received come last.
    pub fn folders_in_order(&self) -> Vec<&Folder> {
        let mut listed: Vec<&Folder> = self
            .folders
            .values()
            .filter(|folder| !folder.is_deleted())
            .collect();
        listed.sort_by(|a, b| by_position(a, b).then(a.id().cmp(&b.id())));
        listed
    }

    fn listed_folder(&self, tree: &Hierarchy, task: TaskId) -> Option<FolderId> {
        let top = tree.ancestors(task).last().unwrap_or(task);
        let filed = self.tasks.get(&top).and_then(Task::folder)?;
        self.folders
            .get(&filed)
            .filter(|folder| !folder.is_deleted())
            .map(Folder::id)
    }

    fn live_folder_named(&self, name: &FolderName) -> Option<FolderId> {
        self.folders
            .values()
            .find(|folder| !folder.is_deleted() && folder.name() == Some(name))
            .map(Folder::id)
    }

    fn ensure_folder_editable(&self, id: FolderId) -> Result<(), CommandError> {
        match self.folders.get(&id) {
            None => Err(CommandError::FolderNotFound(id)),
            Some(folder) if folder.is_deleted() => Err(CommandError::FolderDeleted(id)),
            Some(_) => Ok(()),
        }
    }

    fn emit_folder(
        &mut self,
        folder_id: FolderId,
        changes: Vec<FolderChange>,
    ) -> Result<(), CommandError> {
        self.emit(
            changes
                .into_iter()
                .map(|change| OpTarget::Folder { folder_id, change })
                .collect(),
        )
    }
}

/// Positioned folders first, in order of position.
fn by_position(a: &Folder, b: &Folder) -> Ordering {
    match (a.position(), b.position()) {
        (Some(a), Some(b)) => a.cmp(b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

#[cfg(test)]
mod tests {
    use super::super::CommandError;
    use super::super::test_support::*;
    use crate::folder::{FolderChange, FolderId, FolderName, FolderNameError};
    use crate::hlc::Hlc;
    use crate::op::{Op, OpId, OpTarget, Seq};
    use crate::tag::TagColor;
    use crate::task::{TaskChange, TaskId};

    fn name(s: &str) -> FolderName {
        FolderName::new(s).unwrap()
    }

    fn listed(replica: &TestReplica) -> Vec<&str> {
        replica
            .folders_in_order()
            .into_iter()
            .map(|folder| folder.name().unwrap().as_str())
            .collect()
    }

    fn folder_writes(replica: &TestReplica, from: usize) -> Vec<FolderChange> {
        replica.pending_ops()[from..]
            .iter()
            .filter_map(|op| match &op.target {
                OpTarget::Folder { change, .. } => Some(change.clone()),
                OpTarget::Task { .. }
                | OpTarget::TimeEntry { .. }
                | OpTarget::Tag { .. }
                | OpTarget::Occurrence { .. } => None,
            })
            .collect()
    }

    fn remote_folder_op(seq: u64, id: FolderId, change: FolderChange) -> (Op, Seq) {
        let op = Op::folder(
            OpId(900 + u128::from(seq)),
            id,
            Hlc::new(NOW + seq, 0, OTHER),
            change,
        );
        (op, Seq(seq))
    }

    #[test]
    fn created_folders_are_listed_in_order_of_creation() {
        let mut replica = replica();

        let work = replica.create_folder(" work ").unwrap();
        let home = replica.create_folder("home").unwrap();

        assert_eq!(work, FolderId::for_name(&name("work")));
        assert_ne!(work, home);
        assert_eq!(listed(&replica), ["work", "home"]);
        assert!(matches!(
            folder_writes(&replica, 0)[..],
            [FolderChange::Name(_), FolderChange::Position(_), ..]
        ));
    }

    #[test]
    fn create_folder_returns_the_folder_already_named_so() {
        let mut replica = replica();
        let work = replica.create_folder("work").unwrap();
        let before = replica.pending_ops().len();

        assert_eq!(replica.create_folder("work"), Ok(work));
        assert_eq!(replica.pending_ops().len(), before);
    }

    #[test]
    fn create_folder_takes_a_fresh_id_when_the_derived_one_is_taken() {
        let mut replica = replica();
        let old = replica.create_folder("work").unwrap();
        replica.delete_folder(old).unwrap();

        let new = replica.create_folder("work").unwrap();

        assert_ne!(new, old);
        assert_eq!(listed(&replica), ["work"]);
    }

    #[test]
    fn create_folder_rejects_invalid_names() {
        let mut replica = replica();

        assert_eq!(
            replica.create_folder(" "),
            Err(CommandError::FolderName(FolderNameError::Empty))
        );
        assert!(replica.pending_ops().is_empty());
    }

    #[test]
    fn rename_folder_rejects_a_name_taken_by_another_folder() {
        let mut replica = replica();
        let work = replica.create_folder("work").unwrap();
        let home = replica.create_folder("home").unwrap();

        assert_eq!(
            replica.rename_folder(home, "work"),
            Err(CommandError::FolderNameTaken(work))
        );
        replica.rename_folder(work, "work").unwrap();
        replica.rename_folder(home, "house").unwrap();
        assert_eq!(listed(&replica), ["work", "house"]);
    }

    #[test]
    fn set_folder_color_sets_and_removes_the_color() {
        let mut replica = replica();
        let work = replica.create_folder("work").unwrap();

        replica
            .set_folder_color(work, Some(TagColor::Green))
            .unwrap();
        assert_eq!(replica.folder(work).unwrap().color(), Some(TagColor::Green));

        replica.set_folder_color(work, None).unwrap();
        assert_eq!(replica.folder(work).unwrap().color(), None);
    }

    #[test]
    fn move_folder_places_it_after_another_or_first() {
        let mut replica = replica();
        let a = replica.create_folder("a").unwrap();
        replica.create_folder("b").unwrap();
        let c = replica.create_folder("c").unwrap();

        let before = replica.pending_ops().len();
        replica.move_folder(c, None).unwrap();
        assert_eq!(listed(&replica), ["c", "a", "b"]);
        assert!(matches!(
            folder_writes(&replica, before)[..],
            [FolderChange::Position(_)]
        ));

        replica.move_folder(c, Some(a)).unwrap();
        assert_eq!(listed(&replica), ["a", "c", "b"]);

        replica.move_folder(a, Some(c)).unwrap();
        assert_eq!(listed(&replica), ["c", "a", "b"]);
    }

    #[test]
    fn moving_a_folder_after_itself_writes_nothing() {
        let mut replica = replica();
        let a = replica.create_folder("a").unwrap();
        let before = replica.pending_ops().len();

        replica.move_folder(a, Some(a)).unwrap();

        assert_eq!(replica.pending_ops().len(), before);
    }

    #[test]
    fn folder_commands_need_a_live_folder() {
        let mut replica = replica();
        let a = replica.create_folder("a").unwrap();
        let b = replica.create_folder("b").unwrap();
        let task = replica.create("t").unwrap();
        replica.delete_folder(b).unwrap();
        let unknown = FolderId(12_345);

        assert_eq!(
            replica.rename_folder(b, "c"),
            Err(CommandError::FolderDeleted(b))
        );
        assert_eq!(
            replica.set_folder_color(unknown, None),
            Err(CommandError::FolderNotFound(unknown))
        );
        assert_eq!(
            replica.move_folder(a, Some(b)),
            Err(CommandError::FolderDeleted(b))
        );
        assert_eq!(
            replica.delete_folder(b),
            Err(CommandError::FolderDeleted(b))
        );
        assert_eq!(
            replica.set_folder(task, Some(unknown)),
            Err(CommandError::FolderNotFound(unknown))
        );
    }

    #[test]
    fn folders_without_a_position_are_listed_last() {
        let mut replica = replica();
        let (named, seq) = remote_folder_op(1, FolderId(1), FolderChange::Name(name("inbox")));
        replica.apply_remote(&named, seq).unwrap();

        replica.create_folder("work").unwrap();

        assert_eq!(listed(&replica), ["work", "inbox"]);
    }

    #[test]
    fn subtasks_are_in_the_folder_of_their_top_level_task() {
        let mut replica = replica();
        let work = replica.create_folder("work").unwrap();
        let parent = replica.create("parent").unwrap();
        let child = replica.create("child").unwrap();
        let other = replica.create("other").unwrap();
        replica.set_parent(child, Some(parent)).unwrap();

        replica.set_folder(parent, Some(work)).unwrap();

        assert_eq!(replica.folder_of(parent), Some(work));
        assert_eq!(replica.folder_of(child), Some(work));
        assert_eq!(replica.folder_of(other), None);
        assert_eq!(replica.tasks_in_folder(Some(work)), [parent, child]);
        assert_eq!(replica.tasks_in_folder(None), [other]);
        assert_eq!(
            changes(&replica).last(),
            Some(&TaskChange::Folder(Some(work)))
        );
    }

    #[test]
    fn set_folder_rejects_subtasks() {
        let mut replica = replica();
        let work = replica.create_folder("work").unwrap();
        let parent = replica.create("parent").unwrap();
        let child = replica.create("child").unwrap();
        replica.set_parent(child, Some(parent)).unwrap();

        assert_eq!(
            replica.set_folder(child, Some(work)),
            Err(CommandError::NotTopLevel(child))
        );
        assert_eq!(
            replica.set_folder(child, None),
            Err(CommandError::NotTopLevel(child))
        );
    }

    #[test]
    fn a_task_moved_to_the_top_level_returns_to_its_own_folder() {
        let mut replica = replica();
        let work = replica.create_folder("work").unwrap();
        let home = replica.create_folder("home").unwrap();
        let parent = replica.create("parent").unwrap();
        let task = replica.create("task").unwrap();
        replica.set_folder(parent, Some(work)).unwrap();
        replica.set_folder(task, Some(home)).unwrap();

        replica.set_parent(task, Some(parent)).unwrap();
        assert_eq!(replica.folder_of(task), Some(work));

        replica.set_parent(task, None).unwrap();
        assert_eq!(replica.folder_of(task), Some(home));
    }

    #[test]
    fn tasks_of_a_deleted_folder_are_in_no_folder_until_it_is_restored() {
        let mut replica = replica();
        let work = replica.create_folder("work").unwrap();
        let task = replica.create("task").unwrap();
        replica.set_folder(task, Some(work)).unwrap();

        replica.delete_folder(work).unwrap();

        assert_eq!(replica.folder_of(task), None);
        assert_eq!(replica.tasks_in_folder(None), [task]);
        assert!(replica.tasks_in_folder(Some(work)).is_empty());
        assert!(listed(&replica).is_empty());
        assert_eq!(replica.task(task).unwrap().folder(), Some(work));

        let (restored, seq) = remote_folder_op(10_000, work, FolderChange::Deleted(false));
        replica.apply_remote(&restored, seq).unwrap();

        assert_eq!(replica.folder_of(task), Some(work));
    }

    #[test]
    fn set_folder_needs_an_editable_task() {
        let mut replica = replica();
        let work = replica.create_folder("work").unwrap();
        let task = replica.create("task").unwrap();
        replica.delete(task).unwrap();

        assert_eq!(
            replica.set_folder(task, Some(work)),
            Err(CommandError::Deleted(task))
        );
        assert_eq!(
            replica.set_folder(TaskId(12_345), None),
            Err(CommandError::NotFound(TaskId(12_345)))
        );
    }
}
