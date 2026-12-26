//! Disconnect against the grant a connect landed: both rows go, or neither.
//!
//! The vault handle and the routing rows describe one installation, and a
//! reader that finds one without the other is wrong in a way nothing reports.
//! So every case ends by asking the store whether the two still agree.

use afd_connector::grant::{Grant, Install, InstallClaim};
use serde_json::{Map, Value};

use super::*;

mod race;
mod rollback;

/// The provider these cases connect: one with inbound routing rows.
pub(super) const PROVIDER: Provider = Provider::Slack;

/// The account the first connect routes, before [`account`] scopes it.
pub(super) const ACCOUNT_A: &str = "T0FIXTUREA";

/// The account a reconnect routes in its place.
pub(super) const ACCOUNT_B: &str = "T0FIXTUREB";

#[tokio::test]
async fn a_disconnect_removes_both_rows_atomically_and_repeats_cleanly() {
    let vendor = FakeAtlassian::serving().await;
    let round = Round::create(&vendor).await;
    let now = NOW;
    round
        .grants()
        .land(
            &round.tenant,
            PROVIDER,
            &grant(&account(&round, ACCOUNT_A)),
            now,
        )
        .await
        .expect("the first connect lands");
    assert_eq!(routing_rows(&round).await, 1);
    assert!(handle_held(&round).await);

    let first = round
        .grants()
        .forget(&round.tenant, PROVIDER)
        .await
        .expect("disconnect commits");
    assert_eq!(first, afd_connector::grant::Forgotten::Disconnected);
    assert_eq!(routing_rows(&round).await, 0);
    assert!(!handle_held(&round).await);

    let second = round
        .grants()
        .forget(&round.tenant, PROVIDER)
        .await
        .expect("repeat disconnect is idempotent");
    assert_eq!(second, afd_connector::grant::Forgotten::AlreadyAbsent);
    assert_both_or_neither(&round).await;

    round.cleanup().await;
}

/// The handle and the routing rows agree: both present or both gone.
async fn assert_both_or_neither(round: &Round) {
    let routed = routing_rows(round).await;
    let held = handle_held(round).await;
    assert_eq!(
        routed > 0,
        held,
        "routing rows ({routed}) and the handle (held: {held}) disagree"
    );
}

/// `label` scoped to this round's organization. Routing rows are unique by
/// provider and account across every organization, so two cases sharing an
/// account would repoint each other's rows when the lane runs them together.
pub(super) fn account(round: &Round, label: &str) -> String {
    format!("{label}-{}", round.tenant.as_str())
}

/// A Slack grant routing `account` to whichever organization lands it.
pub(super) fn grant(account: &str) -> Grant {
    let mut handle = Map::new();
    handle.insert(
        "bot_token".to_owned(),
        Value::from(format!("xoxb-{account}")),
    );
    Grant {
        external_person_id: None,
        handle,
        install: Some(Install {
            external_account_id: account.to_owned(),
            claim: InstallClaim::Repoint,
            metadata: Map::new(),
        }),
    }
}

/// How many routing rows send this provider's events to the round's organization.
async fn routing_rows(round: &Round) -> i64 {
    let mut connection = round.database.acquire().await.expect("a pooled connection");
    sqlx::query_scalar(
        "SELECT count(*) FROM connector.installs \
         WHERE provider = $1 AND tenant_id = $2",
    )
    .bind(PROVIDER.id())
    .bind(&round.tenant)
    .fetch_one(&mut *connection)
    .await
    .expect("the routing read runs")
}

/// Whether the round's organization still holds this provider's handle.
async fn handle_held(round: &Round) -> bool {
    round
        .vault
        .tenant_load_with_kind(&round.tenant, PROVIDER.grant_key())
        .await
        .expect("the vault read runs")
        .is_some()
}
