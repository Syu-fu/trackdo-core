//! Wire representation of occurrences and occurrence writes.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use trackdo_core::lww::Lww;
use trackdo_core::occurrence::{Occurrence, OccurrenceChange, Outcome, Resolution};
use trackdo_core::task::TaskId;
use trackdo_core::time_entry::Timestamp;

use crate::date::{decode_date, encode_date};
use crate::error::ProtocolError;
use crate::op::HlcDto;
use crate::snapshot::RegisterDto;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeDto {
    Done,
    Skipped,
}

/// How an occurrence was dealt with, and when, in Unix milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolutionDto {
    pub outcome: OutcomeDto,
    pub at: u64,
}

/// A write to one occurrence field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "field", content = "value", rename_all = "snake_case")]
pub enum OccurrenceChangeDto {
    /// `null` undoes an earlier resolution.
    Resolution(Option<ResolutionDto>),
}

/// An occurrence with every field's register, so receivers can merge it
/// exactly. It is identified by its task and the date it was due.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OccurrenceDto {
    pub task_id: Uuid,
    /// `YYYY-MM-DD`.
    pub date: String,
    pub resolution: Option<RegisterDto<Option<ResolutionDto>>>,
}

impl From<Outcome> for OutcomeDto {
    fn from(outcome: Outcome) -> Self {
        match outcome {
            Outcome::Done => Self::Done,
            Outcome::Skipped => Self::Skipped,
        }
    }
}

impl From<OutcomeDto> for Outcome {
    fn from(dto: OutcomeDto) -> Self {
        match dto {
            OutcomeDto::Done => Self::Done,
            OutcomeDto::Skipped => Self::Skipped,
        }
    }
}

impl From<Resolution> for ResolutionDto {
    fn from(resolution: Resolution) -> Self {
        Self {
            outcome: OutcomeDto::from(resolution.outcome),
            at: resolution.at.0,
        }
    }
}

impl From<ResolutionDto> for Resolution {
    fn from(dto: ResolutionDto) -> Self {
        Self {
            outcome: Outcome::from(dto.outcome),
            at: Timestamp(dto.at),
        }
    }
}

impl From<&OccurrenceChange> for OccurrenceChangeDto {
    fn from(change: &OccurrenceChange) -> Self {
        match change {
            OccurrenceChange::Resolution(resolution) => {
                Self::Resolution(resolution.map(ResolutionDto::from))
            }
        }
    }
}

impl From<OccurrenceChangeDto> for OccurrenceChange {
    fn from(dto: OccurrenceChangeDto) -> Self {
        match dto {
            OccurrenceChangeDto::Resolution(resolution) => {
                Self::Resolution(resolution.map(Resolution::from))
            }
        }
    }
}

impl From<&Occurrence> for OccurrenceDto {
    fn from(occurrence: &Occurrence) -> Self {
        Self {
            task_id: Uuid::from_u128(occurrence.task_id().0),
            date: encode_date(occurrence.date()),
            resolution: occurrence.resolution_register().map(|reg| RegisterDto {
                value: reg.value().map(ResolutionDto::from),
                hlc: HlcDto::from(reg.hlc()),
            }),
        }
    }
}

impl TryFrom<OccurrenceDto> for Occurrence {
    type Error = ProtocolError;

    fn try_from(dto: OccurrenceDto) -> Result<Self, Self::Error> {
        let resolution = dto
            .resolution
            .map(|reg| Lww::new(reg.value.map(Resolution::from), reg.hlc.into()));
        Ok(Self::from_registers(
            TaskId(dto.task_id.as_u128()),
            decode_date(&dto.date)?,
            resolution,
        ))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use proptest::prelude::*;
    use trackdo_core::date::Date;
    use trackdo_core::hlc::{DeviceId, Hlc};
    use trackdo_core::op::{Op, OpId};

    use crate::date::tests::any_date;
    use crate::op::OpDto;

    const DEVICE: DeviceId = DeviceId(0x0192_8f39_ffff_7abc_9def_0123_4567_89ab);
    const TASK: TaskId = TaskId(0x0192_8f3a_0000_7000_8000_0000_0000_0001);

    fn at(wall: u64) -> Hlc {
        Hlc::new(wall, 0, DEVICE)
    }

    fn day() -> Date {
        Date::new(2026, 11, 2).unwrap()
    }

    fn skipped() -> OccurrenceChange {
        OccurrenceChange::Resolution(Some(Resolution {
            outcome: Outcome::Skipped,
            at: Timestamp(1_730_000_000_000),
        }))
    }

    pub(crate) fn skipped_occurrence() -> Occurrence {
        Occurrence::empty(TASK, day()).apply(&skipped(), at(1_730_000_000_000))
    }

    #[test]
    fn occurrence_op_wire_format() {
        insta::assert_json_snapshot!(OpDto::from(&Op::occurrence(
            OpId(0x0192_8f3a_1b2c_7d4e_8f90_a1b2_c3d4_e5f6),
            TASK,
            day(),
            at(1_730_000_000_000),
            skipped(),
        )));
    }

    #[test]
    fn unskip_op_wire_format() {
        insta::assert_json_snapshot!(OpDto::from(&Op::occurrence(
            OpId(0x0192_8f3a_1b2c_7d4e_8f90_a1b2_c3d4_e5f7),
            TASK,
            day(),
            at(1_730_000_000_001),
            OccurrenceChange::Resolution(None),
        )));
    }

    #[test]
    fn occurrence_wire_format() {
        insta::assert_json_snapshot!(OccurrenceDto::from(&skipped_occurrence()));
    }

    #[test]
    fn rejects_malformed_date() {
        let mut dto = OccurrenceDto::from(&skipped_occurrence());
        dto.date = "2026-11-2".to_owned();

        assert_eq!(
            Occurrence::try_from(dto),
            Err(ProtocolError::InvalidDateFormat)
        );
    }

    fn any_change() -> impl Strategy<Value = OccurrenceChange> {
        prop::option::of((prop::bool::ANY, any::<u64>())).prop_map(|resolution| {
            OccurrenceChange::Resolution(resolution.map(|(done, at)| Resolution {
                outcome: if done {
                    Outcome::Done
                } else {
                    Outcome::Skipped
                },
                at: Timestamp(at),
            }))
        })
    }

    pub(crate) fn any_occurrence() -> impl Strategy<Value = Occurrence> {
        let write = (any_change(), any::<u64>(), any::<u128>())
            .prop_map(|(change, wall, device)| (change, Hlc::new(wall, 0, DeviceId(device))));
        (
            any::<u128>(),
            any_date(),
            prop::collection::vec(write, 0..3),
        )
            .prop_map(|(task, date, writes)| {
                writes.iter().fold(
                    Occurrence::empty(TaskId(task), date),
                    |occurrence, (change, hlc)| occurrence.apply(change, *hlc),
                )
            })
    }

    pub(crate) fn any_occurrence_op() -> impl Strategy<Value = Op> {
        (
            any::<u128>(),
            any::<u128>(),
            any_date(),
            any::<u64>(),
            any::<u128>(),
            any_change(),
        )
            .prop_map(|(op_id, task, date, wall, device, change)| {
                Op::occurrence(
                    OpId(op_id),
                    TaskId(task),
                    date,
                    Hlc::new(wall, 0, DeviceId(device)),
                    change,
                )
            })
    }

    proptest! {
        #[test]
        fn json_roundtrip_preserves_occurrence(occurrence in any_occurrence()) {
            let json = serde_json::to_string(&OccurrenceDto::from(&occurrence)).unwrap();
            let dto: OccurrenceDto = serde_json::from_str(&json).unwrap();

            prop_assert_eq!(Occurrence::try_from(dto), Ok(occurrence));
        }

        #[test]
        fn json_roundtrip_preserves_occurrence_op(op in any_occurrence_op()) {
            let json = serde_json::to_string(&OpDto::from(&op)).unwrap();
            let dto: OpDto = serde_json::from_str(&json).unwrap();

            prop_assert_eq!(Op::try_from(dto), Ok(op));
        }
    }
}
