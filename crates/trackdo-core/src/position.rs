//! Places in a list that replicas reorder independently.

use thiserror::Error;

/// Longest position accepted, in digits.
pub const MAX_POSITION_CHARS: usize = 1000;

/// The digits in ascending order, which is also their order as characters.
const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// A fractional index: the digits after the point of a base-62 fraction,
/// most significant first. Positions order as strings, so an item moves by
/// one write of a position between its new neighbours. Never empty and
/// never ending in `0`, so there is always room between two positions.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Position(String);

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PositionError {
    #[error("position must not be empty")]
    Empty,
    #[error("position must consist of base-62 digits, got {0:?}")]
    InvalidDigit(char),
    #[error("position must not end in 0")]
    TrailingZero,
    #[error("position must be at most {max} digits, got {actual}")]
    TooLong { max: usize, actual: usize },
}

impl Position {
    pub fn parse(input: &str) -> Result<Self, PositionError> {
        if let Some(invalid) = input.chars().find(|c| !c.is_ascii_alphanumeric()) {
            return Err(PositionError::InvalidDigit(invalid));
        }
        match input.len() {
            0 => Err(PositionError::Empty),
            len if len > MAX_POSITION_CHARS => Err(PositionError::TooLong {
                max: MAX_POSITION_CHARS,
                actual: len,
            }),
            _ if input.ends_with('0') => Err(PositionError::TrailingZero),
            _ => Ok(Self(input.to_owned())),
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// A position after `before` and before `after`, where `None` is the
    /// start or the end of the list. When `after` is not after `before`, as
    /// with two items given the same position on different replicas, it is
    /// ignored.
    pub fn between(before: Option<&Self>, after: Option<&Self>) -> Self {
        let after = after.filter(|after| before.is_none_or(|before| before < after));
        let digits = midpoint(
            &before.map(Self::digits).unwrap_or_default(),
            after.map(Self::digits).as_deref(),
        );
        Self(digits.into_iter().map(|d| char::from(DIGITS[d])).collect())
    }

    fn digits(&self) -> Vec<usize> {
        self.0
            .bytes()
            .map(|c| DIGITS.iter().position(|&d| d == c).unwrap_or(0))
            .collect()
    }
}

/// Digits of a fraction strictly between the fractions `low` and `high`,
/// where `None` stands for one. Neither ends in zero, and `low < high`.
fn midpoint(low: &[usize], high: Option<&[usize]>) -> Vec<usize> {
    let digit = |digits: &[usize], i: usize| digits.get(i).copied().unwrap_or(0);
    if let Some(high) = high {
        let common = (0..high.len())
            .take_while(|&i| digit(low, i) == high[i])
            .count();
        if common > 0 {
            let rest = midpoint(low.get(common..).unwrap_or_default(), Some(&high[common..]));
            return [&high[..common], &rest].concat();
        }
    }
    let first_low = digit(low, 0);
    let first_high = high.map_or(DIGITS.len(), |high| high[0]);
    if first_high - first_low > 1 {
        return vec![(first_low + first_high) / 2];
    }
    match high {
        // The longer `high` exceeds its first digit, which is above `low`.
        Some(high) if high.len() > 1 => vec![high[0]],
        _ => {
            let rest = midpoint(low.get(1..).unwrap_or_default(), None);
            [&[first_low][..], &rest].concat()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn position(s: &str) -> Position {
        Position::parse(s).unwrap()
    }

    fn between(before: Option<&str>, after: Option<&str>) -> String {
        let (before, after) = (before.map(position), after.map(position));
        Position::between(before.as_ref(), after.as_ref()).0
    }

    #[test]
    fn parse_accepts_base_62_digits() {
        assert_eq!(position("09AZaz").as_str(), "09AZaz");
        assert_eq!(Position::parse(""), Err(PositionError::Empty));
        assert_eq!(
            Position::parse("a-b"),
            Err(PositionError::InvalidDigit('-'))
        );
        assert_eq!(Position::parse("a0"), Err(PositionError::TrailingZero));
        assert!(Position::parse(&"V".repeat(MAX_POSITION_CHARS)).is_ok());
        assert_eq!(
            Position::parse(&"V".repeat(MAX_POSITION_CHARS + 1)),
            Err(PositionError::TooLong {
                max: MAX_POSITION_CHARS,
                actual: MAX_POSITION_CHARS + 1
            })
        );
    }

    #[test]
    fn the_first_position_is_in_the_middle() {
        assert_eq!(between(None, None), "V");
    }

    #[test]
    fn between_takes_the_middle_digit_when_there_is_room() {
        assert_eq!(between(Some("A"), Some("C")), "B");
        assert_eq!(between(None, Some("V")), "F");
        assert_eq!(between(Some("V"), None), "k");
    }

    #[test]
    fn between_adjacent_digits_goes_one_digit_deeper() {
        assert_eq!(between(Some("A"), Some("B")), "AV");
        assert_eq!(between(Some("z"), None), "zV");
        assert_eq!(between(None, Some("1")), "0V");
    }

    #[test]
    fn between_keeps_a_common_prefix() {
        assert_eq!(between(Some("AB"), Some("AD")), "AC");
        assert_eq!(between(None, Some("01")), "00V");
        assert_eq!(between(Some("A"), Some("AB")), "A5");
    }

    #[test]
    fn between_uses_a_shorter_upper_bound_when_it_can() {
        assert_eq!(between(Some("AV"), Some("BV")), "B");
    }

    #[test]
    fn between_ignores_an_upper_bound_not_after_the_lower_one() {
        assert_eq!(between(Some("V"), Some("V")), "k");
        assert_eq!(between(Some("k"), Some("V")), "s");
    }

    proptest! {
        /// Inserting anywhere keeps the list in order, with valid positions.
        #[test]
        fn insertions_keep_the_list_ordered(slots in prop::collection::vec(any::<usize>(), 1..200)) {
            let mut list: Vec<Position> = Vec::new();
            for slot in slots {
                let index = slot % (list.len() + 1);
                let before = index.checked_sub(1).map(|i| &list[i]);
                let inserted = Position::between(before, list.get(index));
                prop_assert_eq!(Position::parse(inserted.as_str()), Ok(inserted.clone()));
                list.insert(index, inserted);
            }
            prop_assert!(list.windows(2).all(|pair| pair[0] < pair[1]));
        }
    }
}
