//! Typed vault bags for Pushover app and workspace connection credentials.

use af_crypto::secret::SecretString;
use afd_connector::{Provider, subscription};
use afd_vault::Kind;
use afd_vault::bag::{self, Bag, BagFault};

#[derive(serde::Deserialize)]
pub(super) struct StoredAppBag {
    token: Option<SecretString>,
    subscription_code: Option<String>,
}

pub(super) struct PushoverAppBag {
    pub(super) token: SecretString,
}

impl Bag for PushoverAppBag {
    type Stored = StoredAppBag;

    fn from_stored(stored: StoredAppBag) -> Result<Self, BagFault> {
        let token = bag::secret(stored.token, "token")?;
        let code = bag::filled(stored.subscription_code, "subscription_code")?;
        if !subscription::is_valid_code(&code) {
            return Err(BagFault::Unparsed("subscription_code"));
        }
        Ok(Self { token })
    }
}

#[derive(serde::Deserialize)]
pub(super) struct StoredConnection {
    integration: Option<String>,
    user_key: Option<SecretString>,
}

pub(super) struct PushoverConnectionBag {
    pub(super) user_key: SecretString,
}

impl Bag for PushoverConnectionBag {
    const EXPECTED_KIND: Kind = Kind::Connection;
    type Stored = StoredConnection;

    fn from_stored(stored: StoredConnection) -> Result<Self, BagFault> {
        let integration = bag::filled(stored.integration, "integration")?;
        if integration != Provider::Pushover.id() {
            return Err(BagFault::Unparsed("integration"));
        }
        let user_key = bag::secret(stored.user_key, "user_key")?;
        Ok(Self { user_key })
    }
}
