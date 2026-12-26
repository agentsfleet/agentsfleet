//! Validated API-key names, provider key identifiers, and deactivation intents.

use af_validate::charset;
use af_wire::memory::INDEXED_TEXT_MAX_BYTES;
use garde::{Unvalidated, Valid, Validate};

use crate::Result;
use crate::error::{self, ApiKeyField};

/// The longest opaque provider key identifier accepted in URLs and cursors.
// not a limit: the provider makes these identifiers, 36 bytes long
const ID_MAX: usize = 128;

/// A key name that passed its bound and its character set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Validate)]
#[garde(transparent)]
pub struct KeyName<'a>(
    #[garde(length(bytes, min = 1, max = INDEXED_TEXT_MAX_BYTES), custom(charset(is_name_char)))]
    &'a str,
);

impl<'a> KeyName<'a> {
    /// The validated key name.
    #[must_use]
    pub const fn as_str(self) -> &'a str {
        self.0
    }

    /// Accepts a name of 1 to 2,668 characters from `[A-Za-z0-9_-]`.
    ///
    /// # Errors
    /// Refuses an empty name, one past the bound, or one holding any other character.
    pub fn parse(raw: &'a str) -> Result<Self> {
        proved(Self(raw), ApiKeyField::Name)
    }
}

/// An opaque provider-issued API-key identifier (e.g. Clerk `ak_...`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Validate)]
#[garde(transparent)]
pub struct KeyId<'a>(
    #[garde(length(bytes, min = 1, max = ID_MAX), custom(charset(is_name_char)))] &'a str,
);

impl<'a> KeyId<'a> {
    /// The validated opaque identifier.
    #[must_use]
    pub const fn as_str(self) -> &'a str {
        self.0
    }

    /// Accepts a provider key identifier of 1 to 128 characters from `[A-Za-z0-9_-]`.
    ///
    /// # Errors
    /// Refuses blank, oversized, or path-unsafe identifiers.
    pub fn parse(raw: &'a str) -> Result<Self> {
        proved(Self(raw), ApiKeyField::Id)
    }
}

/// A character a key name or opaque provider key id may carry: `[A-Za-z0-9_-]`.
const fn is_name_char(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '-' || character == '_'
}

/// Proves a field's bound, refusing with that field's own sentence.
fn proved<T: Validate<Context = ()>>(field: T, named: ApiKeyField) -> Result<T> {
    Unvalidated::new(field)
        .validate()
        .map(Valid::into_inner)
        .map_err(|_report| error::apikey_field(named))
}

/// The one mutation this surface accepts (`{"active": false}`), as a value that
/// proves it was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Deactivation(());

impl Deactivation {
    /// Accepts `active: false`, and only that.
    ///
    /// # Errors
    /// Refuses `active: true`.
    pub fn parse(active: bool) -> Result<Self> {
        if active {
            Err(error::apikey_readonly_field())
        } else {
            Ok(Self(()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use af_core::error_code::{self, ErrorCode};

    fn refusal<T>(result: Result<T>) -> Option<ErrorCode> {
        result.err().map(|error| error.code())
    }

    #[test]
    fn a_name_is_alphanumeric_with_hyphen_and_underscore() {
        for good in [
            "a",
            "ci-deploy",
            "ci_deploy",
            "Key9",
            &"k".repeat(INDEXED_TEXT_MAX_BYTES),
        ] {
            assert_eq!(refusal(KeyName::parse(good)), None, "name {good:?}");
        }
        for bad in [
            "",
            "ci deploy",
            "ci.deploy",
            "ci/deploy",
            "clé",
            &"k".repeat(INDEXED_TEXT_MAX_BYTES + 1),
        ] {
            assert_eq!(
                refusal(KeyName::parse(bad)),
                Some(error_code::INVALID_REQUEST),
                "name {bad:?}"
            );
        }
    }

    #[test]
    fn a_key_id_accepts_provider_identifiers_and_refuses_path_traversal() {
        for good in [
            "ak_2abcDEF123",
            "0195b4ba-8d3a-7f13-8abc-2b3e1e0f7031",
            &"x".repeat(ID_MAX),
        ] {
            assert_eq!(refusal(KeyId::parse(good)), None, "id {good:?}");
        }
        for bad in [
            "",
            "..",
            "ak/123",
            "ak?x=1",
            "ak 1",
            &"x".repeat(ID_MAX + 1),
        ] {
            assert_eq!(
                refusal(KeyId::parse(bad)),
                Some(error_code::INVALID_REQUEST),
                "id {bad:?}"
            );
        }
    }

    #[test]
    fn the_only_accepted_mutation_is_deactivation() {
        assert_eq!(refusal(Deactivation::parse(false)), None);
        assert_eq!(
            refusal(Deactivation::parse(true)),
            Some(error_code::APIKEY_READONLY_FIELD)
        );
    }
}
