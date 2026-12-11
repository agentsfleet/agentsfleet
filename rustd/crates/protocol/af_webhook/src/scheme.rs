//! Declarative provider webhook specifications backed by verified [`Family`] recipes.

use af_crypto::mac::HmacSha256Tag;
use af_crypto::secret::SecretBytes;

use crate::family::Family;
use crate::freshness;
use crate::verdict::{Refusal, Verdict};

const GITHUB_PREFIX: &str = "sha256=";
const SLACK_PREFIX: &str = "v0=";
const SLACK_VERSION: &str = "v0";
const SLACK_SEPARATOR: &str = ":";

/// Static declarative descriptor binding a provider slug to its signing family and headers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WebhookSpec {
    /// Canonical provider slug (e.g. `"github"`, `"slack"`, `"linear"`).
    pub source: &'static str,
    /// Cryptographic verification recipe.
    pub family: Family,
    /// Lowercase HTTP header carrying the signature or token.
    pub signature_header: &'static str,
    /// Optional lowercase HTTP header carrying the signed timestamp.
    pub timestamp_header: Option<&'static str>,
}

/// Built-in signed delivery schemes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Scheme {
    /// GitHub `x-hub-signature-256` (`sha256=<hex>`).
    BodyHex,
    /// Linear `linear-signature` (`<hex>`).
    BodyHexBare,
    /// Slack `x-slack-signature` (`v0=<hex>` over `v0:{ts}:{body}`).
    SlackV0,
    /// Jira `x-hub-signature` (`sha256=<hex>`).
    JiraHub,
    /// Zoho Desk `x-zoho-webhook-signature` (`<hex>`).
    ZohoDesk,
}

impl Scheme {
    /// Every built-in scheme in declaration order.
    pub const ALL: &'static [Self] = &[
        Self::BodyHex,
        Self::BodyHexBare,
        Self::SlackV0,
        Self::JiraHub,
        Self::ZohoDesk,
    ];

    /// Declarative specification for this scheme.
    #[must_use]
    pub const fn spec(self) -> WebhookSpec {
        match self {
            Self::BodyHex => WebhookSpec {
                source: "github",
                family: Family::BodyHexSha256,
                signature_header: "x-hub-signature-256",
                timestamp_header: None,
            },
            Self::BodyHexBare => WebhookSpec {
                source: "linear",
                family: Family::BodyHex,
                signature_header: "linear-signature",
                timestamp_header: None,
            },
            Self::SlackV0 => WebhookSpec {
                source: "slack",
                family: Family::SlackV0,
                signature_header: "x-slack-signature",
                timestamp_header: Some("x-slack-request-timestamp"),
            },
            Self::JiraHub => WebhookSpec {
                source: "jira",
                family: Family::BodyHexSha256,
                signature_header: "x-hub-signature",
                timestamp_header: None,
            },
            Self::ZohoDesk => WebhookSpec {
                source: "zoho",
                family: Family::BodyHex,
                signature_header: "x-zoho-webhook-signature",
                timestamp_header: None,
            },
        }
    }

    /// Underlying cryptographic verification family.
    #[must_use]
    pub const fn family(self) -> Family {
        self.spec().family
    }

    /// Canonical trigger `source` slug for this scheme.
    #[must_use]
    pub const fn source(self) -> &'static str {
        self.spec().source
    }

    /// Looks up a built-in scheme by its trigger `source` slug.
    #[must_use]
    pub fn for_source(source: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|scheme| scheme.source() == source)
    }

    /// Lowercase HTTP signature header name.
    #[must_use]
    pub const fn signature_header(self) -> &'static str {
        self.spec().signature_header
    }

    /// Optional lowercase HTTP timestamp header name.
    #[must_use]
    pub const fn timestamp_header(self) -> Option<&'static str> {
        self.spec().timestamp_header
    }

    /// Header digest prefix stripped before hex decoding.
    #[must_use]
    pub const fn prefix(self) -> &'static str {
        match self.family() {
            Family::BodyHexSha256 => GITHUB_PREFIX,
            Family::SlackV0 => SLACK_PREFIX,
            Family::BodyHex | Family::BodyBase64Sha256 | Family::SvixV1 | Family::SharedToken => "",
        }
    }

    pub(crate) fn expected_tag(
        self,
        secret: &SecretBytes,
        timestamp: Option<&str>,
        body: &[u8],
    ) -> Option<HmacSha256Tag> {
        match self.family() {
            Family::BodyHexSha256 | Family::BodyHex => {
                Some(HmacSha256Tag::compute_peppered(secret, &[body]))
            }
            Family::SlackV0 => {
                let signed_at = timestamp?;
                Some(HmacSha256Tag::compute_peppered(
                    secret,
                    &[
                        SLACK_VERSION.as_bytes(),
                        SLACK_SEPARATOR.as_bytes(),
                        signed_at.as_bytes(),
                        SLACK_SEPARATOR.as_bytes(),
                        body,
                    ],
                ))
            }
            Family::BodyBase64Sha256 | Family::SvixV1 | Family::SharedToken => None,
        }
    }

    /// Verifies `presented` against `secret`, `timestamp`, and untouched `body` bytes.
    pub fn verify_at(
        self,
        secret: &SecretBytes,
        presented: Option<&str>,
        timestamp: Option<&str>,
        body: &[u8],
        now_unix_seconds: i64,
    ) -> Verdict {
        if secret.is_empty() {
            return Verdict::Refused(Refusal::Unconfigured);
        }
        let Some(presented) = presented else {
            return Verdict::Refused(Refusal::Signature);
        };
        if self.timestamp_header().is_some() {
            let Some(signed_at) = timestamp else {
                return Verdict::Refused(Refusal::StaleTimestamp);
            };
            if !freshness::is_fresh_at(signed_at, now_unix_seconds, freshness::MAX_DRIFT_SECONDS) {
                return Verdict::Refused(Refusal::StaleTimestamp);
            }
        }
        let Some(digest) = presented.strip_prefix(self.prefix()) else {
            return Verdict::Refused(Refusal::Signature);
        };
        let Some(expected) = self.expected_tag(secret, timestamp, body) else {
            return Verdict::Refused(Refusal::Signature);
        };
        match decode_tag(digest) {
            Some(offered) if expected.verify(&offered).is_ok() => Verdict::Verified,
            _ => Verdict::Refused(Refusal::Signature),
        }
    }
}

fn decode_tag(digest: &str) -> Option<HmacSha256Tag> {
    let bytes = hex::decode(digest).ok()?;
    HmacSha256Tag::from_slice(&bytes).ok()
}
