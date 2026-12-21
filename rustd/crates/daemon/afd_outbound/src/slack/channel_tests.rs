use std::sync::Arc;
use std::time::Duration;

use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use afd_connector::Grants;
use afd_connector::slack::ChannelTarget;
use afd_db::test_util::{mint_id, unreachable_db};
use afd_vault::Vault;

use super::{ChannelResolveFailure, SlackPoster};

#[tokio::test]
async fn resolve_channel_target_returns_unavailable_on_bot_identity_store_error()
-> Result<(), Box<dyn std::error::Error>> {
    let db = unreachable_db();
    let vault = Vault::new(
        db.clone(),
        Arc::new(Kek::from_bytes([0x5a; 32])),
        Entropy::new(),
    );
    let grants = Grants::new(vault, db, Entropy::new());
    #[expect(
        clippy::disallowed_methods,
        reason = "test client never connects because bot_identity fails first"
    )]
    let poster = SlackPoster::new(
        grants,
        reqwest::Client::new(),
        "http://127.0.0.1:1".to_owned(),
    );
    let target = ChannelTarget::parse("#ops")?;

    let result = poster
        .resolve_channel_target(&mint_id(), &target, Duration::from_secs(1))
        .await;
    assert_eq!(
        result,
        Err(ChannelResolveFailure::Unavailable),
        "datastore errors must never collapse into NotConnected"
    );
    Ok(())
}
