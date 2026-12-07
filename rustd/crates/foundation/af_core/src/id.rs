//! Canonical entity identifiers: one spelling, checked at the boundary.
//!
//! Enforces 36 characters of lowercase dashed hex with version nibble `7` and
//! an RFC 4122 variant. Uppercase is rejected, never normalized, so Postgres
//! `uuid` values and text keys never disagree. With the `sqlx` feature, `Uuid7`
//! encodes and decodes native Postgres `uuid` and `uuid[]` without text casts.

use std::fmt::{self, Display, Formatter};

use serde::{Deserialize, Serialize};

use crate::error::{Error, ErrorKind, Result};
use crate::lower_hex;
use jiff::Timestamp;

/// Length of canonical dashed UUID text: 32 hex characters plus 4 dashes.
pub const TEXT_LEN: usize = 36;

/// Random bytes a version-7 identifier carries after its timestamp.
///
/// The version nibble and the variant bits overwrite 6 of these 80 bits, so 74
/// are random. Public because the caller draws them: `af_core` links no
/// entropy source, which is what keeps `af_crypto`'s "one system call" claim
/// true and keeps this module pure enough to test byte-for-byte.
pub const ENTROPY_LEN: usize = 10;

/// The identifier's raw width, before it is spelled with dashes.
pub const BYTE_LEN: usize = 16;

/// Byte offsets carrying the dashes in canonical text.
const DASH_OFFSETS: [usize; 4] = [8, 13, 18, 23];

/// Offset of the version nibble, which must read `7` for a version-7 UUID.
const VERSION_OFFSET: usize = 14;

/// Offset of the variant nibble; RFC 4122 spells it `8`, `9`, `a` or `b`.
const VARIANT_OFFSET: usize = 19;

/// Byte offsets of each high hex nibble for the 16 raw UUID bytes in canonical text.
const HEX_OFFSETS: [usize; BYTE_LEN] = [0, 2, 4, 6, 9, 11, 14, 16, 19, 21, 24, 26, 28, 30, 32, 34];

/// A validated version-7 UUID in its one canonical spelling.
///
/// Kept as `Box<str>` (16 bytes inline) rather than `[u8; 36]` so async future
/// state machines holding multiple identifiers across `.await` boundaries stay
/// compact (`M265_002` NEW-5), while `Decode`, `Deserialize`, and `to_bytes`
/// avoid intermediate heap allocations and `uuid::Uuid::parse_str`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct Uuid7(Box<str>);

impl Uuid7 {
    /// Validates `text` and takes ownership of it as a canonical identifier.
    ///
    /// # Errors
    /// Returns an error whose [`Error::code`] is `UZ-UUIDV7-009` when `text` is
    /// the wrong length, carries a dash out of place, contains a character that
    /// is not lowercase hex, or is not a version-7 RFC 4122 UUID. Uppercase hex
    /// fails here rather than being folded to lowercase.
    pub fn parse(text: &str) -> Result<Self> {
        first_violation(text).map_or_else(
            || Ok(Self(Box::from(text))),
            |reason| Err(Error::from(ErrorKind::IdShape { reason })),
        )
    }

    /// The canonical text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The sixteen raw bytes behind the canonical text.
    ///
    /// Decodes directly from the validated lowercase ASCII hex bytes with zero allocation.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; BYTE_LEN] {
        let bytes = self.0.as_bytes();
        let mut out = [0u8; BYTE_LEN];
        for (slot, &offset) in out.iter_mut().zip(&HEX_OFFSETS) {
            let hi = bytes.get(offset).copied().map_or(0, hex_nibble);
            let lo = bytes.get(offset + 1).copied().map_or(0, hex_nibble);
            *slot = (hi << 4) | lo;
        }
        out
    }

    /// Mints one identifier from an explicit instant and caller-supplied entropy.
    ///
    /// Pure: reads neither the clock nor an entropy source. Delegates the RFC 9562
    /// bit layout to `uuid::Builder::from_unix_timestamp_millis` and validates the
    /// rendered text through [`Uuid7::parse`] so minted values are canonical by
    /// construction with zero heap allocation.
    ///
    /// # Errors
    /// Returns `UZ-UUIDV7-009` when `at` precedes the Unix epoch.
    pub fn encode(at: Timestamp, entropy: [u8; ENTROPY_LEN]) -> Result<Self> {
        let Ok(millis) = u64::try_from(at.as_millisecond()) else {
            return Err(Error::from(ErrorKind::IdShape {
                reason: "instant precedes the Unix epoch",
            }));
        };
        let minted = uuid::Builder::from_unix_timestamp_millis(millis, &entropy).into_uuid();
        // Into a stack buffer rather than through `to_string`: an identifier is
        // minted on the run path, and `parse` copies the text it is handed
        // anyway, so a heap `String` in between would be pure waste.
        let mut text = [0u8; TEXT_LEN];
        Self::parse(minted.hyphenated().encode_lower(&mut text))
    }
}

impl Display for Uuid7 {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The canonical text, moved out rather than copied: a caller that owes a
/// `String` to a wire type gives the identifier up and allocates nothing.
impl From<Uuid7> for String {
    fn from(id: Uuid7) -> Self {
        id.0.into_string()
    }
}

/// An identifier equals the text that spells it, so a wire answer that carries
/// the text compares with the identifier without parsing it.
impl PartialEq<str> for Uuid7 {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl std::borrow::Borrow<str> for Uuid7 {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl PartialEq<&str> for Uuid7 {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<String> for Uuid7 {
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other.as_str()
    }
}

impl PartialEq<Uuid7> for str {
    fn eq(&self, other: &Uuid7) -> bool {
        self == other.as_str()
    }
}

impl PartialEq<Uuid7> for &str {
    fn eq(&self, other: &Uuid7) -> bool {
        *self == other.as_str()
    }
}

impl PartialEq<std::borrow::Cow<'_, str>> for Uuid7 {
    fn eq(&self, other: &std::borrow::Cow<'_, str>) -> bool {
        self.as_str() == other.as_ref()
    }
}

impl PartialEq<Uuid7> for String {
    fn eq(&self, other: &Uuid7) -> bool {
        self.as_str() == other.as_str()
    }
}

impl From<Uuid7> for Box<str> {
    fn from(id: Uuid7) -> Self {
        id.0
    }
}

impl From<Uuid7> for std::borrow::Cow<'_, str> {
    fn from(id: Uuid7) -> Self {
        std::borrow::Cow::Owned(id.0.into_string())
    }
}

impl<'de> Deserialize<'de> for Uuid7 {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Uuid7Visitor;
        impl serde::de::Visitor<'_> for Uuid7Visitor {
            type Value = Uuid7;

            fn expecting(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
                formatter.write_str("a canonical lowercase UUIDv7 string")
            }

            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                Uuid7::parse(v).map_err(E::custom)
            }
        }
        // `deserialize_str` hands unescaped slices directly to `visit_str` without allocation,
        // and JSON deserializers unescape escaped strings into their scratch buffer first.
        deserializer.deserialize_str(Uuid7Visitor)
    }
}

const fn hex_nibble(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        _ => 0,
    }
}

/// Names the first rule `text` breaks, or `None` when it is canonical.
///
/// Returning the reason rather than a bare `bool` is what lets the error say
/// which rule failed.
fn first_violation(text: &str) -> Option<&'static str> {
    if text.len() != TEXT_LEN {
        return Some("expected 36 characters");
    }

    let mut bytes = text.bytes().enumerate();
    let misplaced = bytes.any(|(offset, byte)| {
        if DASH_OFFSETS.contains(&offset) {
            byte != b'-'
        } else {
            !lower_hex::is_digit(char::from(byte))
        }
    });
    if misplaced {
        return Some("expected lowercase hex with dashes at 8, 13, 18 and 23");
    }

    // Byte offsets are safe to compare directly: the loop above proved every
    // byte is ASCII, so a character boundary cannot fall inside one.
    if text.as_bytes().get(VERSION_OFFSET) != Some(&b'7') {
        return Some("version nibble is not 7");
    }
    match text.as_bytes().get(VARIANT_OFFSET) {
        Some(b'8' | b'9' | b'a' | b'b') => None,
        _ => Some("variant nibble is not an RFC 4122 variant"),
    }
}

#[cfg(feature = "sqlx")]
mod database {
    //! [`Uuid7`] as a Postgres `uuid`, in binary on the way in and out. A value
    //! read back is checked by [`Uuid7::parse`], so a column holding any other
    //! UUID version fails to decode rather than entering the system.

    use sqlx::encode::IsNull;
    use sqlx::error::BoxDynError;
    use sqlx::postgres::types::Oid;
    use sqlx::postgres::{
        PgArgumentBuffer, PgHasArrayType, PgTypeInfo, PgValueFormat, PgValueRef, Postgres,
    };

    use super::Uuid7;

    /// Postgres's `uuid` type.
    const UUID: Oid = Oid(2950);
    /// Postgres's `uuid[]` type.
    const UUID_ARRAY: Oid = Oid(2951);

    impl sqlx::Type<Postgres> for Uuid7 {
        fn type_info() -> PgTypeInfo {
            PgTypeInfo::with_oid(UUID)
        }
    }

    impl PgHasArrayType for Uuid7 {
        fn array_type_info() -> PgTypeInfo {
            PgTypeInfo::with_oid(UUID_ARRAY)
        }
    }

    impl sqlx::Encode<'_, Postgres> for Uuid7 {
        fn encode_by_ref(&self, buf: &mut PgArgumentBuffer) -> Result<IsNull, BoxDynError> {
            buf.extend_from_slice(&self.to_bytes());
            Ok(IsNull::No)
        }
    }

    impl sqlx::Decode<'_, Postgres> for Uuid7 {
        fn decode(value: PgValueRef<'_>) -> Result<Self, BoxDynError> {
            match value.format() {
                PgValueFormat::Binary => {
                    let mut buf = [0u8; super::TEXT_LEN];
                    let text = uuid::Uuid::from_slice(value.as_bytes()?)?
                        .hyphenated()
                        .encode_lower(&mut buf);
                    Ok(Self::parse(text)?)
                }
                PgValueFormat::Text => Ok(Self::parse(value.as_str()?)?),
            }
        }
    }
}

#[cfg(test)]
#[path = "id_tests.rs"]
mod tests;
