//! Canonical entity identifiers: one spelling, checked at the boundary.
//!
//! The rule this type enforces: an identifier is 36 characters of LOWERCASE
//! dashed hex, with
//! version nibble `7` and an RFC 4122 variant. Uppercase is REJECTED, never
//! normalized — Postgres folds `::uuid` to lowercase, so an uppercase spelling
//! would be the same row there but a different key everywhere an identifier is
//! handled as text: dedupe keys, bus subjects, every `==` on a string.
//! One entity with two valid spellings is the bug the rejection prevents.
//!
//! # Why not the `uuid` crate
//!
//! `uuid::Uuid::parse_str` is case-insensitive and hands back a normalized
//! value, which is precisely the behaviour above forbids. A crate that cannot
//! express the invariant is not a shortcut to it, so identity is a newtype over
//! the validated text and this crate keeps one less dependency.
//!
//! # Why the text, not sixteen bytes
//!
//! A wire payload and a cache key want the canonical text. Storing the parsed
//! bytes would mean re-rendering it at each use and re-deriving the one
//! spelling this module exists to fix.
//!
//! Postgres is the exception: with the `sqlx` feature an identifier binds as,
//! and is read from, a native `uuid` (and `uuid[]`), so no statement casts an
//! identifier to or from text (owner's rule, Nov 08, 2026).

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

/// A validated version-7 UUID in its one canonical spelling.
///
/// Owned rather than borrowed: 36 bytes is a bounded allocation, and an
/// identity value outlives the buffer it was parsed from often enough that a
/// lifetime here would be infectious for no measured gain. The wire types in
/// `af_wire` deliberately keep identifiers as borrowed strings and validate at
/// the service boundary rather than at parse.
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
    /// Wanted by anything that renders an identifier in a form other than the
    /// canonical text — a compact reference in a branch name, a binary column
    /// — without going through a second parser with its own opinion about
    /// what canonical means.
    ///
    /// Decoded by the `uuid` crate, for the reason [`Uuid7::encode`] builds
    /// through it: hex decoding is a solved, tested thing, and hand-writing it
    /// here would re-derive one.
    ///
    /// The error arm is unreachable. [`first_violation`] admits only the
    /// canonical lowercase spelling, which is a strict subset of what
    /// `parse_str` accepts, so nothing that exists as a [`Uuid7`] can fail
    /// here. It answers the nil identifier rather than panicking because this
    /// runs on the request path, where an unreachable panic buys nothing and
    /// costs availability.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; BYTE_LEN] {
        uuid::Uuid::parse_str(&self.0)
            .unwrap_or_default()
            .into_bytes()
    }

    /// Mints one identifier from an explicit instant and caller-supplied entropy.
    ///
    /// Pure — it reads neither the clock nor an entropy source — so a test can
    /// assert the exact byte layout rather than only the shape. A caller draws
    /// `entropy` from `af_crypto::entropy::Entropy` and passes the instant it
    /// already has, which is also why this crate needs no dependency to mint.
    ///
    /// # One minter, not one per table
    ///
    /// A `mint_workspace_id`, `mint_fleet_id`, `mint_runner_id` family whose
    /// bodies all call this function would differ in name and nothing else:
    /// each would return the same type, so any one is accepted wherever another
    /// is expected and the compiler checks none of it. That is a naming
    /// convention wearing type safety's clothes. Where an identifier's ENTITY
    /// genuinely needs to be checked, the check belongs on the struct that
    /// carries it — named fields whose types a caller cannot transpose — not
    /// on a family of aliases for one function.
    ///
    /// # Why the bit layout is `uuid`'s and the spelling is ours
    ///
    /// `uuid::Builder::from_unix_timestamp_millis` takes exactly what this
    /// function takes — the 48-bit millisecond field and ten entropy bytes —
    /// and sets the version and variant nibbles. Hand-writing that shifting is
    /// re-deriving a solved, tested thing, so it is not written here.
    ///
    /// The canonical SPELLING is a different question, and it does stay here:
    /// `Uuid::parse_str` is case-insensitive and normalises, while this product
    /// REJECTS uppercase so that one entity cannot have two valid spellings.
    /// So the minted value is rendered and handed to [`Uuid7::parse`], which
    /// makes an encoded identifier canonical BY CONSTRUCTION — one definition
    /// of canonical, and no way for this function to emit a value the parser
    /// would refuse. Writing the text with one set of offsets and validating it
    /// with another would define "canonical" twice, and the two could drift.
    ///
    /// # Errors
    /// Returns `UZ-UUIDV7-009` when `at` precedes the Unix epoch: a negative
    /// instant would wrap into a far-future timestamp, so it fails loudly
    /// instead of minting an identifier that sorts wrongly forever. The 48-bit
    /// field runs to the year 10889, past the last instant a `Timestamp` holds,
    /// so the top end needs no check.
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
        // Through `String` rather than `&str`: a JSON encoder is free to escape
        // any character, and an escaped-but-canonical identifier must be
        // accepted. Borrowing would reject it, which would be a rejection
        // dressed up as an optimization.
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).map_err(serde::de::Error::custom)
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
            let text = match value.format() {
                PgValueFormat::Binary => uuid::Uuid::from_slice(value.as_bytes()?)?
                    .hyphenated()
                    .to_string(),
                PgValueFormat::Text => value.as_str()?.to_owned(),
            };
            Ok(Self::parse(&text)?)
        }
    }
}
