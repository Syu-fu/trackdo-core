//! Folders: named, ordered groups that top-level tasks are filed in.

use thiserror::Error;

use crate::hlc::Hlc;
use crate::lww::{Lww, join, write};
use crate::position::Position;
use crate::tag::TagColor;
use crate::title::is_line_break;

/// Maximum folder name length, counted in Unicode scalar values.
pub const MAX_FOLDER_NAME_CHARS: usize = 100;

/// Namespace of the name-based UUIDs that [`FolderId::for_name`] derives.
const FOLDER_NAMESPACE: uuid::Uuid = uuid::uuid!("5d2c7a4e-91b3-4f68-a0d7-3e8b6c1f9a25");

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FolderId(pub u128);

impl FolderId {
    /// The id a folder created as `name` gets, so devices that create the
    /// same folder while offline end up with one folder. A UUIDv5 of the
    /// name, in a namespace of its own, so it differs from a tag's.
    pub fn for_name(name: &FolderName) -> Self {
        Self(uuid::Uuid::new_v5(&FOLDER_NAMESPACE, name.as_str().as_bytes()).as_u128())
    }
}

/// A single-line, non-empty, trimmed name of at most
/// [`MAX_FOLDER_NAME_CHARS`], compared exactly.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FolderName(String);

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FolderNameError {
    #[error("folder name must not be empty")]
    Empty,
    #[error("folder name must be a single line")]
    ContainsLineBreak,
    #[error("folder name must be at most {max} characters, got {actual}")]
    TooLong { max: usize, actual: usize },
}

impl FolderName {
    pub fn new(input: &str) -> Result<Self, FolderNameError> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(FolderNameError::Empty);
        }
        if trimmed.chars().any(is_line_break) {
            return Err(FolderNameError::ContainsLineBreak);
        }
        let len = trimmed.chars().count();
        if len > MAX_FOLDER_NAME_CHARS {
            return Err(FolderNameError::TooLong {
                max: MAX_FOLDER_NAME_CHARS,
                actual: len,
            });
        }
        Ok(Self(trimmed.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A write to a single folder field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderChange {
    Name(FolderName),
    Deleted(bool),
    /// `None` removes the color. Folders share the palette of tags.
    Color(Option<TagColor>),
    /// Where the folder is listed among the others.
    Position(Position),
}

/// The register of every folder field, `None` until its first write arrives.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderRegisters {
    pub name: Option<Lww<FolderName>>,
    pub deleted: Option<Lww<bool>>,
    pub color: Option<Lww<Option<TagColor>>>,
    pub position: Option<Lww<Position>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    id: FolderId,
    registers: FolderRegisters,
}

impl Folder {
    /// A folder that has not received any write yet.
    pub const fn empty(id: FolderId) -> Self {
        Self {
            id,
            registers: FolderRegisters {
                name: None,
                deleted: None,
                color: None,
                position: None,
            },
        }
    }

    /// Rebuilds a folder from previously exported registers.
    pub const fn from_registers(id: FolderId, registers: FolderRegisters) -> Self {
        Self { id, registers }
    }

    pub const fn id(&self) -> FolderId {
        self.id
    }

    pub const fn registers(&self) -> &FolderRegisters {
        &self.registers
    }

    /// `None` until a name write has been received.
    pub fn name(&self) -> Option<&FolderName> {
        self.registers.name.as_ref().map(Lww::value)
    }

    /// Deleted folders stay as tombstones; their tasks are listed as in no
    /// folder until the folder is restored.
    pub fn is_deleted(&self) -> bool {
        self.registers
            .deleted
            .as_ref()
            .is_some_and(|deleted| *deleted.value())
    }

    pub fn color(&self) -> Option<TagColor> {
        self.registers
            .color
            .as_ref()
            .and_then(|color| *color.value())
    }

    /// `None` until a position write has been received.
    pub fn position(&self) -> Option<&Position> {
        self.registers.position.as_ref().map(Lww::value)
    }

    /// Folder after applying `change` written at `hlc`. Stale writes are
    /// ignored.
    pub fn apply(&self, change: &FolderChange, hlc: Hlc) -> Self {
        let current = &self.registers;
        let registers = match change {
            FolderChange::Name(name) => FolderRegisters {
                name: Some(write(&current.name, name.clone(), hlc)),
                ..current.clone()
            },
            FolderChange::Deleted(deleted) => FolderRegisters {
                deleted: Some(write(&current.deleted, *deleted, hlc)),
                ..current.clone()
            },
            FolderChange::Color(color) => FolderRegisters {
                color: Some(write(&current.color, *color, hlc)),
                ..current.clone()
            },
            FolderChange::Position(position) => FolderRegisters {
                position: Some(write(&current.position, position.clone(), hlc)),
                ..current.clone()
            },
        };
        Self {
            id: self.id,
            registers,
        }
    }

    /// The write each field holds, as it would be sent again.
    pub(crate) fn writes(&self) -> impl Iterator<Item = (FolderChange, Hlc)> {
        let FolderRegisters {
            name,
            deleted,
            color,
            position,
        } = &self.registers;
        let name = name
            .as_ref()
            .map(|name| (FolderChange::Name(name.value().clone()), name.hlc()));
        let deleted = deleted
            .as_ref()
            .map(|deleted| (FolderChange::Deleted(*deleted.value()), deleted.hlc()));
        let color = color
            .as_ref()
            .map(|color| (FolderChange::Color(*color.value()), color.hlc()));
        let position = position.as_ref().map(|position| {
            let change = FolderChange::Position(position.value().clone());
            (change, position.hlc())
        });
        [name, deleted, color, position].into_iter().flatten()
    }

    /// Timestamp of the most recent write to any field.
    pub(crate) fn newest_hlc(&self) -> Option<Hlc> {
        self.writes().map(|(_, hlc)| hlc).max()
    }

    /// Field-wise join with another copy of the same folder.
    pub(crate) fn merge(&self, other: &Self) -> Self {
        debug_assert_eq!(self.id, other.id, "merging different folders");
        let (a, b) = (&self.registers, &other.registers);
        Self {
            id: self.id,
            registers: FolderRegisters {
                name: join(&a.name, &b.name),
                deleted: join(&a.deleted, &b.deleted),
                color: join(&a.color, &b.color),
                position: join(&a.position, &b.position),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hlc::DeviceId;
    use crate::tag::TagName;
    use proptest::prelude::*;

    const ID: FolderId = FolderId(42);

    fn name(s: &str) -> FolderName {
        FolderName::new(s).unwrap()
    }

    fn position(s: &str) -> Position {
        Position::parse(s).unwrap()
    }

    fn at(wall: u64) -> Hlc {
        Hlc::new(wall, 0, DeviceId(1))
    }

    #[test]
    fn name_is_trimmed_single_line_and_bounded() {
        assert_eq!(name("  work ").as_str(), "work");
        assert_eq!(FolderName::new(" "), Err(FolderNameError::Empty));
        assert_eq!(
            FolderName::new("a\nb"),
            Err(FolderNameError::ContainsLineBreak)
        );
        assert!(FolderName::new(&"あ".repeat(MAX_FOLDER_NAME_CHARS)).is_ok());
        assert_eq!(
            FolderName::new(&"a".repeat(MAX_FOLDER_NAME_CHARS + 1)),
            Err(FolderNameError::TooLong {
                max: MAX_FOLDER_NAME_CHARS,
                actual: MAX_FOLDER_NAME_CHARS + 1
            })
        );
    }

    #[test]
    fn id_for_name_is_a_stable_uuid_v5() {
        let id = FolderId::for_name(&name("work"));

        assert_eq!(id, FolderId::for_name(&name(" work")));
        assert_ne!(id, FolderId::for_name(&name("Work")));
        assert_ne!(
            id.0,
            crate::tag::TagId::for_name(&TagName::new("work").unwrap()).0
        );
        assert_eq!(uuid::Uuid::from_u128(id.0).get_version_num(), 5);
        // Pinned so that every release derives the same id.
        assert_eq!(
            uuid::Uuid::from_u128(id.0).to_string(),
            "224569af-9921-5dd0-9416-7bbcccfe3af8"
        );
    }

    #[test]
    fn apply_sets_fields_and_ignores_stale_writes() {
        let folder = Folder::empty(ID)
            .apply(&FolderChange::Name(name("new")), at(2))
            .apply(&FolderChange::Name(name("old")), at(1))
            .apply(&FolderChange::Color(Some(TagColor::Green)), at(3))
            .apply(&FolderChange::Position(position("k")), at(4))
            .apply(&FolderChange::Deleted(true), at(5));

        assert_eq!(folder.name(), Some(&name("new")));
        assert_eq!(folder.color(), Some(TagColor::Green));
        assert_eq!(folder.position(), Some(&position("k")));
        assert!(folder.is_deleted());
        assert_eq!(folder.newest_hlc(), Some(at(5)));
        assert_eq!(
            folder.writes().collect::<Vec<_>>(),
            vec![
                (FolderChange::Name(name("new")), at(2)),
                (FolderChange::Deleted(true), at(5)),
                (FolderChange::Color(Some(TagColor::Green)), at(3)),
                (FolderChange::Position(position("k")), at(4)),
            ]
        );
    }

    #[test]
    fn an_empty_folder_has_no_fields() {
        let folder = Folder::empty(ID);

        assert_eq!(folder.id(), ID);
        assert_eq!(folder.name(), None);
        assert_eq!(folder.color(), None);
        assert_eq!(folder.position(), None);
        assert!(!folder.is_deleted());
        assert_eq!(
            Folder::from_registers(ID, folder.registers().clone()),
            folder
        );
    }

    fn write_strategy() -> impl Strategy<Value = (FolderChange, Hlc)> {
        let change = prop_oneof![
            prop::sample::select(vec!["a", "b"]).prop_map(|s| FolderChange::Name(name(s))),
            any::<bool>().prop_map(FolderChange::Deleted),
            prop::option::of(prop::sample::select(TagColor::ALL.to_vec()))
                .prop_map(FolderChange::Color),
            prop::sample::select(vec!["F", "V", "k"])
                .prop_map(|s| FolderChange::Position(position(s))),
        ];
        (change, 0u64..4, 0u128..3)
            .prop_map(|(change, wall, device)| (change, Hlc::new(wall, 0, DeviceId(device))))
    }

    fn apply_all(writes: &[(FolderChange, Hlc)]) -> Folder {
        writes
            .iter()
            .fold(Folder::empty(ID), |folder, (change, hlc)| {
                folder.apply(change, *hlc)
            })
    }

    proptest! {
        #[test]
        fn merging_states_equals_applying_all_writes(
            left in prop::collection::vec(write_strategy(), 0..8),
            right in prop::collection::vec(write_strategy(), 0..8),
        ) {
            let both: Vec<_> = left.iter().chain(right.iter()).cloned().collect();

            prop_assert_eq!(apply_all(&left).merge(&apply_all(&right)), apply_all(&both));
            prop_assert_eq!(apply_all(&right).merge(&apply_all(&left)), apply_all(&both));
        }

        #[test]
        fn rewriting_its_own_writes_changes_nothing(
            writes in prop::collection::vec(write_strategy(), 0..8),
        ) {
            let folder = apply_all(&writes);
            let again: Vec<_> = folder.writes().collect();

            prop_assert_eq!(apply_all(&again), folder.clone());
        }
    }
}
