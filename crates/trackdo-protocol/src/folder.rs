//! Wire representation of folders and folder writes.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use trackdo_core::folder::{Folder, FolderChange, FolderId, FolderRegisters};
use trackdo_core::lww::Lww;
use trackdo_core::position::Position;
use trackdo_core::tag::TagColor;

use crate::error::{ProtocolError, decode_folder_name};
use crate::op::HlcDto;
use crate::snapshot::RegisterDto;
use crate::tag::TagColorDto;

/// A write to one folder field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "field", content = "value", rename_all = "snake_case")]
pub enum FolderChangeDto {
    Name(String),
    Deleted(bool),
    /// The palette of tags.
    Color(Option<TagColorDto>),
    /// A fractional index: base-62 digits (`0-9A-Za-z`) not ending in `0`.
    /// Folders are listed by position compared as strings, then by id.
    Position(String),
}

/// A folder with every field's register, so receivers can merge it exactly.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderDto {
    pub id: Uuid,
    pub name: Option<RegisterDto<String>>,
    pub deleted: Option<RegisterDto<bool>>,
    pub color: Option<RegisterDto<Option<TagColorDto>>>,
    pub position: Option<RegisterDto<String>>,
}

impl From<&FolderChange> for FolderChangeDto {
    fn from(change: &FolderChange) -> Self {
        match change {
            FolderChange::Name(name) => Self::Name(name.as_str().to_owned()),
            FolderChange::Deleted(deleted) => Self::Deleted(*deleted),
            FolderChange::Color(color) => Self::Color(color.map(TagColorDto::from)),
            FolderChange::Position(position) => Self::Position(position.as_str().to_owned()),
        }
    }
}

impl TryFrom<FolderChangeDto> for FolderChange {
    type Error = ProtocolError;

    fn try_from(dto: FolderChangeDto) -> Result<Self, Self::Error> {
        match dto {
            FolderChangeDto::Name(raw) => Ok(Self::Name(decode_folder_name(&raw)?)),
            FolderChangeDto::Deleted(deleted) => Ok(Self::Deleted(deleted)),
            FolderChangeDto::Color(color) => Ok(Self::Color(color.map(TagColor::from))),
            FolderChangeDto::Position(raw) => Ok(Self::Position(Position::parse(&raw)?)),
        }
    }
}

impl From<&Folder> for FolderDto {
    fn from(folder: &Folder) -> Self {
        let registers = folder.registers();
        Self {
            id: Uuid::from_u128(folder.id().0),
            name: registers.name.as_ref().map(|reg| RegisterDto {
                value: reg.value().as_str().to_owned(),
                hlc: HlcDto::from(reg.hlc()),
            }),
            deleted: registers.deleted.as_ref().map(|reg| RegisterDto {
                value: *reg.value(),
                hlc: HlcDto::from(reg.hlc()),
            }),
            color: registers.color.as_ref().map(|reg| RegisterDto {
                value: reg.value().map(TagColorDto::from),
                hlc: HlcDto::from(reg.hlc()),
            }),
            position: registers.position.as_ref().map(|reg| RegisterDto {
                value: reg.value().as_str().to_owned(),
                hlc: HlcDto::from(reg.hlc()),
            }),
        }
    }
}

impl TryFrom<FolderDto> for Folder {
    type Error = ProtocolError;

    fn try_from(dto: FolderDto) -> Result<Self, Self::Error> {
        let name = dto
            .name
            .map(|reg| {
                Ok::<_, ProtocolError>(Lww::new(decode_folder_name(&reg.value)?, reg.hlc.into()))
            })
            .transpose()?;
        let deleted = dto.deleted.map(|reg| Lww::new(reg.value, reg.hlc.into()));
        let color = dto
            .color
            .map(|reg| Lww::new(reg.value.map(TagColor::from), reg.hlc.into()));
        let position = dto
            .position
            .map(|reg| {
                Ok::<_, ProtocolError>(Lww::new(Position::parse(&reg.value)?, reg.hlc.into()))
            })
            .transpose()?;
        Ok(Self::from_registers(
            FolderId(dto.id.as_u128()),
            FolderRegisters {
                name,
                deleted,
                color,
                position,
            },
        ))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use proptest::prelude::*;
    use trackdo_core::folder::FolderName;
    use trackdo_core::hlc::{DeviceId, Hlc};
    use trackdo_core::op::{Op, OpId};
    use trackdo_core::position::PositionError;

    use crate::op::OpDto;

    const DEVICE: DeviceId = DeviceId(0x0192_8f39_ffff_7abc_9def_0123_4567_89ab);
    const FOLDER: FolderId = FolderId(0x2245_69af_9921_5dd0_9416_7bbc_ccfe_3af8);

    fn at(wall: u64) -> Hlc {
        Hlc::new(wall, 0, DEVICE)
    }

    fn name(s: &str) -> FolderName {
        FolderName::new(s).unwrap()
    }

    fn position(s: &str) -> Position {
        Position::parse(s).unwrap()
    }

    fn op(change: FolderChange) -> Op {
        Op::folder(
            OpId(0x0192_8f3a_1b2c_7d4e_8f90_a1b2_c3d4_e5f6),
            FOLDER,
            at(1_730_000_000_000),
            change,
        )
    }

    pub(crate) fn work_folder() -> Folder {
        Folder::empty(FOLDER)
            .apply(&FolderChange::Name(name("work")), at(1_730_000_000_000))
            .apply(
                &FolderChange::Position(position("V")),
                at(1_730_000_000_000),
            )
    }

    #[test]
    fn folder_name_op_wire_format() {
        insta::assert_json_snapshot!(OpDto::from(&op(FolderChange::Name(name("work")))));
    }

    #[test]
    fn folder_position_op_wire_format() {
        insta::assert_json_snapshot!(OpDto::from(&op(FolderChange::Position(position("V")))));
    }

    #[test]
    fn folder_color_op_wire_format() {
        insta::assert_json_snapshot!(OpDto::from(&op(FolderChange::Color(Some(TagColor::Green)))));
    }

    #[test]
    fn folder_wire_format() {
        let folder = work_folder().apply(&FolderChange::Deleted(true), at(1_730_000_100_000));

        insta::assert_json_snapshot!(FolderDto::from(&folder));
    }

    #[test]
    fn rejects_non_canonical_folder_name() {
        let json = serde_json::json!({ "field": "name", "value": " work" });
        let dto: FolderChangeDto = serde_json::from_value(json).unwrap();

        assert_eq!(
            FolderChange::try_from(dto),
            Err(ProtocolError::NonCanonicalFolderName)
        );
        assert!(matches!(
            FolderChange::try_from(FolderChangeDto::Name(String::new())),
            Err(ProtocolError::InvalidFolderName(_))
        ));
    }

    #[test]
    fn rejects_invalid_position() {
        let dto = FolderChangeDto::Position("V0".to_owned());

        assert_eq!(
            FolderChange::try_from(dto),
            Err(ProtocolError::InvalidPosition(PositionError::TrailingZero))
        );
    }

    #[test]
    fn rejects_invalid_registers() {
        let mut named = FolderDto::from(&work_folder());
        named.name = Some(RegisterDto {
            value: "work ".to_owned(),
            hlc: HlcDto::from(at(1)),
        });
        let mut positioned = FolderDto::from(&work_folder());
        positioned.position = Some(RegisterDto {
            value: String::new(),
            hlc: HlcDto::from(at(1)),
        });

        assert_eq!(
            Folder::try_from(named),
            Err(ProtocolError::NonCanonicalFolderName)
        );
        assert_eq!(
            Folder::try_from(positioned),
            Err(ProtocolError::InvalidPosition(PositionError::Empty))
        );
    }

    fn any_change() -> impl Strategy<Value = FolderChange> {
        prop_oneof![
            "[a-z]{1,8}( [a-z]{1,8})?".prop_map(|s| FolderChange::Name(name(&s))),
            any::<bool>().prop_map(FolderChange::Deleted),
            prop::option::of(prop::sample::select(TagColor::ALL.to_vec()))
                .prop_map(FolderChange::Color),
            "[0-9A-Za-z]{0,6}[1-9A-Za-z]".prop_map(|s| FolderChange::Position(position(&s))),
        ]
    }

    pub(crate) fn any_folder() -> impl Strategy<Value = Folder> {
        let write = (any_change(), any::<u64>(), any::<u128>())
            .prop_map(|(change, wall, device)| (change, Hlc::new(wall, 0, DeviceId(device))));
        (any::<u128>(), prop::collection::vec(write, 0..5)).prop_map(|(id, writes)| {
            writes
                .iter()
                .fold(Folder::empty(FolderId(id)), |folder, (change, hlc)| {
                    folder.apply(change, *hlc)
                })
        })
    }

    pub(crate) fn any_folder_op() -> impl Strategy<Value = Op> {
        (
            any::<u128>(),
            any::<u128>(),
            any::<u64>(),
            any::<u128>(),
            any_change(),
        )
            .prop_map(|(op_id, folder_id, wall, device, change)| {
                Op::folder(
                    OpId(op_id),
                    FolderId(folder_id),
                    Hlc::new(wall, 0, DeviceId(device)),
                    change,
                )
            })
    }

    proptest! {
        #[test]
        fn json_roundtrip_preserves_folder(folder in any_folder()) {
            let json = serde_json::to_string(&FolderDto::from(&folder)).unwrap();
            let dto: FolderDto = serde_json::from_str(&json).unwrap();

            prop_assert_eq!(Folder::try_from(dto), Ok(folder));
        }

        #[test]
        fn json_roundtrip_preserves_folder_op(op in any_folder_op()) {
            let json = serde_json::to_string(&OpDto::from(&op)).unwrap();
            let dto: OpDto = serde_json::from_str(&json).unwrap();

            prop_assert_eq!(Op::try_from(dto), Ok(op));
        }
    }
}
