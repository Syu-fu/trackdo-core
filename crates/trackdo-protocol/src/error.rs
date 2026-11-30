//! Errors raised while decoding wire data into core types.

use thiserror::Error;

use trackdo_core::date::DateError;
use trackdo_core::estimate::EstimateError;
use trackdo_core::folder::{FolderName, FolderNameError};
use trackdo_core::note::{Note, NoteError};
use trackdo_core::position::PositionError;
use trackdo_core::recurrence::RecurrenceError;
use trackdo_core::rrule::RRuleError;
use trackdo_core::tag::{TagName, TagNameError};
use trackdo_core::title::{Title, TitleError};

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProtocolError {
    #[error("invalid title: {0}")]
    InvalidTitle(#[from] TitleError),
    /// Every replica must store the exact same value, so titles are not
    /// normalized on receipt.
    #[error("title is not in canonical form")]
    NonCanonicalTitle,
    #[error("invalid note: {0}")]
    InvalidNote(#[from] NoteError),
    /// Notes are not normalized on receipt either.
    #[error("note is not in canonical form")]
    NonCanonicalNote,
    #[error("invalid date: {0}")]
    InvalidDate(#[from] DateError),
    #[error("date is not `YYYY-MM-DD`")]
    InvalidDateFormat,
    #[error("invalid tag name: {0}")]
    InvalidTagName(#[from] TagNameError),
    /// Tag names are not normalized on receipt either.
    #[error("tag name is not in canonical form")]
    NonCanonicalTagName,
    #[error("invalid folder name: {0}")]
    InvalidFolderName(#[from] FolderNameError),
    /// Folder names are not normalized on receipt either.
    #[error("folder name is not in canonical form")]
    NonCanonicalFolderName,
    #[error("invalid position: {0}")]
    InvalidPosition(#[from] PositionError),
    #[error("invalid recurrence rule: {0}")]
    InvalidRecurrenceRule(#[from] RRuleError),
    /// Recurrence rules are not normalized on receipt either.
    #[error("recurrence rule is not in canonical form")]
    NonCanonicalRecurrenceRule,
    #[error("invalid recurrence: {0}")]
    InvalidRecurrence(#[from] RecurrenceError),
    #[error("invalid estimate: {0}")]
    InvalidEstimate(#[from] EstimateError),
    #[error("event id is not `<log_id>:<seq>`")]
    InvalidEventId,
}

pub(crate) fn decode_title(raw: &str) -> Result<Title, ProtocolError> {
    let title = Title::new(raw)?;
    if title.as_str() != raw {
        return Err(ProtocolError::NonCanonicalTitle);
    }
    Ok(title)
}

pub(crate) fn decode_note(raw: &str) -> Result<Note, ProtocolError> {
    let note = Note::new(raw)?;
    if note.as_str() != raw {
        return Err(ProtocolError::NonCanonicalNote);
    }
    Ok(note)
}

pub(crate) fn decode_folder_name(raw: &str) -> Result<FolderName, ProtocolError> {
    let name = FolderName::new(raw)?;
    if name.as_str() != raw {
        return Err(ProtocolError::NonCanonicalFolderName);
    }
    Ok(name)
}

pub(crate) fn decode_tag_name(raw: &str) -> Result<TagName, ProtocolError> {
    let name = TagName::new(raw)?;
    if name.as_str() != raw {
        return Err(ProtocolError::NonCanonicalTagName);
    }
    Ok(name)
}
