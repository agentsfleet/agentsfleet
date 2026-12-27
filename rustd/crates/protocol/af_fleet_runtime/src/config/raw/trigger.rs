//! What may wake a fleet, and how a signed delivery proves itself.

use af_validate::{TEXT_MAX_CHARS, charset, slug};
use af_wire::memory::INDEXED_TEXT_MAX_BYTES;
use garde::Validate;
use serde::{Deserialize, Deserializer};

use super::predicate::{is_not_reserved_source, is_repository, is_token};
use crate::error::Result;

/// Longest webhook `source` slug a trigger may declare (2,566 bytes).
///
/// Matches what fits in `loops.done_turns`' `UNIQUE (thread_id, producer, producer_key)`
/// beside the 8-byte tuple header, 16-byte `thread_id` UUID, 8-byte `"webhook"`
/// producer, 4-byte varlena header, 37-byte `<fleet_id>:` prefix, 1-byte `:`
/// separator, and 64-byte `replay_id`.
// limit: DB10
pub const WEBHOOK_SOURCE_MAX_BYTES: usize = 2704 - 8 - 16 - 4 - 37 - 1 - 64 - 8;

/// One way a fleet can start a run. `type` selects the kind.
//
// An internally-tagged enum, so `type` selects the variant and each variant
// carries only its own keys, where the compiler can check them. An
// unrecognised `type` becomes a serde error that NAMES the accepted variants.
#[derive(Debug, Deserialize, Validate)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Trigger {
    /// Starts on a signed delivery from an external provider.
    Webhook {
        /// The provider that sends the delivery, as a lowercase slug: it is the
        /// last segment of the URL the fleet's deliveries are sent to.
        #[garde(inner(
            length(bytes, min = 1, max = WEBHOOK_SOURCE_MAX_BYTES),
            custom(slug),
            custom(is_not_reserved_source)
        ))]
        source: Option<String>,
        /// The event names that start a run. Omit it to accept every event.
        // A list that is PRESENT and names nothing would subscribe to nothing,
        // so the minimum is one.
        #[garde(inner(
            length(min = 1),
            inner(length(chars, min = 1, max = TEXT_MAX_CHARS), custom(is_token))
        ))]
        events: Option<Vec<String>>,
        /// The repositories whose deliveries may start a run, as `owner/name`.
        #[garde(inner(
            length(min = 1),
            inner(length(chars, min = 1, max = TEXT_MAX_CHARS), custom(is_repository))
        ))]
        repositories: Option<Vec<String>>,
        /// A secret name to use instead of the provider's default, so two fleets
        /// on one provider can hold different secrets.
        #[garde(inner(length(chars, min = 1, max = TEXT_MAX_CHARS), custom(slug)))]
        credential_name: Option<String>,
        /// How the delivery proves it came from the provider.
        #[garde(dive)]
        verifier: Option<Verifier>,
    },
    /// Starts when someone mentions the bot in chat channels.
    Mention {
        /// The chat provider.
        // limit: DB10
        #[garde(inner(length(bytes, min = 1, max = INDEXED_TEXT_MAX_BYTES)))]
        source: Option<String>,
        /// The channel identifiers this trigger listens in (at least one).
        #[garde(inner(
            length(min = 1),
            inner(length(bytes, min = 1, max = INDEXED_TEXT_MAX_BYTES))
        ))]
        channels: Option<Vec<String>>,
    },
}

/// The complete signing recipe. Fixed-header recipes accept no extra fields.
#[derive(Debug, Deserialize, Validate)]
#[serde(tag = "scheme", deny_unknown_fields)]
pub(crate) enum Verifier {
    /// Raw body with a prefixed hex digest.
    #[serde(rename = "body-hex-sha256")]
    BodyHexSha256 {
        /// Header holding the signature.
        #[garde(inner(length(chars, min = 1, max = TEXT_MAX_CHARS), custom(charset(is_header_char))))]
        header: Option<String>,
    },
    /// Raw body with a bare hex digest.
    #[serde(rename = "body-hex")]
    BodyHex {
        /// Header holding the signature.
        #[garde(inner(length(chars, min = 1, max = TEXT_MAX_CHARS), custom(charset(is_header_char))))]
        header: Option<String>,
    },
    /// Raw body with a base64 digest.
    #[serde(rename = "body-base64-sha256")]
    BodyBase64Sha256 {
        /// Header holding the signature.
        #[garde(inner(length(chars, min = 1, max = TEXT_MAX_CHARS), custom(charset(is_header_char))))]
        header: Option<String>,
    },
    /// Fixed Slack headers with a signed timestamp.
    #[serde(rename = "slack-v0", deserialize_with = "fixed_headers")]
    SlackV0,
    /// Fixed Svix headers with a signed identifier and timestamp.
    #[serde(rename = "svix-v1", deserialize_with = "fixed_headers")]
    SvixV1,
}

// Serde's unit-variant reader ignores remaining keys. Fixed recipes accept only
// an empty map: its key type has no values. The scheme tag is already consumed.
fn fixed_headers<'de, D: Deserializer<'de>>(deserializer: D) -> Result<(), D::Error> {
    std::collections::BTreeMap::<ForbiddenHeader, serde_json::Value>::deserialize(deserializer)
        .map(|_headers| ())
}

/// A map key with no values: every authored header name is refused.
#[derive(Eq, Ord, PartialEq, PartialOrd)]
struct ForbiddenHeader(!);

impl<'de> Deserialize<'de> for ForbiddenHeader {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = std::borrow::Cow::<str>::deserialize(deserializer)?;
        Err(serde::de::Error::unknown_variant(&name, &[]))
    }
}

const fn is_header_char(character: char) -> bool {
    character.is_ascii_alphanumeric()
        || matches!(
            character,
            '!' | '#'
                | '$'
                | '%'
                | '&'
                | '\''
                | '*'
                | '+'
                | '-'
                | '.'
                | '^'
                | '_'
                | '`'
                | '|'
                | '~'
        )
}
