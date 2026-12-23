//! Fixtures the policy modules' unit tests share.

use af_crypto::secret::SecretString;
use afd_billing::rates::Posture;
use afd_credential::provider::{Dialled, Resolved};

/// The provider key a resolution carries, so a test can assert it travelled.
pub(super) const KEY: &str = "sk-the-billed-key";

/// The context ceiling a resolved provider carries.
pub(super) const RESOLVED_CAP_TOKENS: u32 = 256_000;

/// A resolved platform provider, optionally dialling a custom endpoint.
pub(super) fn provider(endpoint: Option<Dialled>) -> Resolved {
    resolved_with("some-model", 0, endpoint)
}

/// A resolved provider pinning a model and a context ceiling.
pub(super) fn resolved_with(model: &str, cap_tokens: u32, endpoint: Option<Dialled>) -> Resolved {
    Resolved::new(
        Posture::Platform,
        "anthropic".into(),
        model.into(),
        cap_tokens,
        endpoint,
        SecretString::new(KEY.to_owned()),
    )
}
