//! A person's revocation against connection consent: consent never approves a
//! grant a person revoked, whether the revocation committed before consent
//! reached the grant or was still open when it did.

use af_crypto::entropy::Entropy;
use afd_approval::{IntegrationGrants, Requested, Revocation};
use serde_json::{Value, json};
use sqlx::Connection as _;

use super::access::Live;
use super::access_consent::{
    CONNECTION, ask_connected, connected_priya, inbox, raise_card, run_identity, turns,
};
use super::*;
use crate::grants::GITHUB;

/// The scope Turn 1's GitHub card asks for.
const LINKWARDEN_WRITE: &str = r#"{"repositories":["agentsfleet/linkwarden"],"access":"write"}"#;

/// Revokes grant `$1` at status `$2` as a person's Revoke does, inside the
/// caller's open transaction so the grant's row lock stays held, and names the
/// backend holding it.
const REVOKE_HELD: &str = "UPDATE connector.integration_grants \
    SET status = $2, revoked_at = now(), updated_at = now() \
    WHERE id = $1 RETURNING pg_backend_pid()";

/// Whether any backend waits on a lock that backend `$1` holds.
const WAITS_ON: &str = "SELECT EXISTS(SELECT 1 FROM pg_stat_activity \
    WHERE wait_event_type = 'Lock' AND $1 = ANY(pg_blocking_pids(pid)))";

// Value: protects=a person revoking a grant after grants.request commits and
// before connection consent resolves cannot be overwritten under lock;
// fails_when=resolve_by_connection approves a grant whose status became revoked;
// seam=IntegrationGrants::request -> revoke -> Inbox::resolve_by_connection over Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connection_consent_cannot_overwrite_a_person_revocation_under_lock() {
    let fixtures = Fixtures::create().await;
    let live = connected_priya(&fixtures).await;

    let grants = IntegrationGrants::new(fixtures.database.clone(), Entropy::new());
    let (grant, action) = fresh_card(&grants, &fixtures, &live).await;

    let revoked = grants
        .revoke(&live.workspace, &live.ready.fleet, &grant)
        .await
        .expect("person revoke succeeds");
    assert_eq!(revoked, Revocation::Revoked);

    let approved = inbox(&fixtures, turns(&fixtures))
        .resolve_by_connection(action.as_str(), CONNECTION, live.ready.fleet.as_str())
        .await
        .expect("resolve_by_connection completes");
    assert!(
        !approved,
        "connection consent must refuse when a person revoked the grant before lock"
    );
    assert_revocation_stands(&fixtures, &grant, &action).await;

    let scope_value = json!({"repositories": ["agentsfleet/linkwarden"], "access": "write"});
    assert_retries_stay_person_gated(&fixtures, &live, &scope_value).await;
    fixtures.cleanup().await;
}

// Value: protects=connection consent that reaches a grant while a person's
// revocation of it is still uncommitted waits on the grant's row lock, then
// reads the revocation and refuses; fails_when=resolve_gate.sql's grant_lock
// stops locking the grant, so consent decides on the row as it stood before
// the revocation and approves it once the revocation commits;
// seam=Inbox::resolve_by_connection against an open revoking transaction over Postgres.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connection_consent_waits_for_an_open_revocation_and_refuses() {
    let fixtures = Fixtures::create().await;
    let live = connected_priya(&fixtures).await;
    let grants = IntegrationGrants::new(fixtures.database.clone(), Entropy::new());
    let (grant, action) = fresh_card(&grants, &fixtures, &live).await;

    let mut holder = fixtures.database.acquire().await.expect("a connection");
    let mut revoking = holder
        .begin()
        .await
        .expect("the person's revoking transaction");
    let pid: i32 = sqlx::query_scalar(REVOKE_HELD)
        .bind(&grant)
        .bind(afd_api_wire::grant::status::REVOKED)
        .fetch_one(&mut *revoking)
        .await
        .expect("the open revocation holds the grant row");

    let consenting = inbox(&fixtures, turns(&fixtures));
    let (action_id, fleet) = (action.to_string(), live.ready.fleet.to_string());
    let mut consent = tokio::spawn(async move {
        consenting
            .resolve_by_connection(&action_id, CONNECTION, &fleet)
            .await
    });
    assert!(
        queues_behind(&fixtures, pid, &mut consent).await,
        "connection consent queues behind the open revocation's grant row lock"
    );
    revoking
        .commit()
        .await
        .expect("the person's revocation commits");

    let approved = consent
        .await
        .expect("the consent task finishes")
        .expect("resolve_by_connection completes");
    assert!(
        !approved,
        "connection consent must refuse a grant revoked while it waited"
    );
    assert_revocation_stands(&fixtures, &grant, &action).await;
    fixtures.cleanup().await;
}

/// Raises a fresh card at [`LINKWARDEN_WRITE`] and returns its grant and action.
async fn fresh_card(
    grants: &IntegrationGrants,
    fixtures: &Fixtures,
    live: &Live,
) -> (Uuid7, Uuid7) {
    let raised = raise_card(
        grants,
        fixtures,
        live,
        LINKWARDEN_WRITE,
        "grant card raises",
    )
    .await;
    let Requested::Raised {
        grant,
        action,
        reopened_revoked: false,
        ..
    } = raised
    else {
        unreachable!("expected fresh Raised card, got {raised:?}");
    };
    (grant, action)
}

/// Whether `work` queues behind a lock backend `pid` holds before it finishes,
/// read from a pooled connection outside any transaction; `work` keeps running.
async fn queues_behind<F: Future + Unpin>(fixtures: &Fixtures, pid: i32, work: &mut F) -> bool {
    let mut probe = fixtures.database.acquire().await.expect("a connection");
    let waiter = async {
        loop {
            let queued: bool = sqlx::query_scalar(WAITS_ON)
                .bind(pid)
                .fetch_one(&mut *probe)
                .await
                .expect("inspect the lock queue");
            if queued {
                return;
            }
            tokio::task::yield_now().await;
        }
    };
    tokio::select! {
        _ = work => false,
        () = waiter => true,
    }
}

/// Asserts the person's revocation stands: the grant stays revoked, and its
/// card stays unanswered for a person.
async fn assert_revocation_stands(fixtures: &Fixtures, grant: &Uuid7, action: &Uuid7) {
    let grant_status: String =
        sqlx::query_scalar("SELECT status FROM connector.integration_grants WHERE id = $1")
            .bind(grant)
            .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
            .await
            .expect("grant status loads");
    assert_eq!(
        grant_status,
        afd_api_wire::grant::status::REVOKED,
        "revoked grant must remain revoked"
    );
    let gate_status: String =
        sqlx::query_scalar("SELECT status FROM fleet.approval_gates WHERE action_id = $1")
            .bind(action)
            .fetch_one(&mut *fixtures.database.acquire().await.expect("a connection"))
            .await
            .expect("gate status loads");
    assert_eq!(
        gate_status,
        afd_api_wire::approval::status::PENDING,
        "gate stays unanswered for a person rather than flipping to approved"
    );
}

/// Retries `request_access` twice on the same turn after a person revoke and
/// asserts neither attempt auto-approves (verifying `request_grant.sql` strips
/// `connection_consent` atomically while reopening the revoked grant).
async fn assert_retries_stay_person_gated(fixtures: &Fixtures, live: &Live, scope_value: &Value) {
    let (run1_id, fence1) = run_identity(&live.payload);
    for attempt in [2_u8, 3_u8] {
        let retried = ask_connected(
            fixtures,
            &live.ready.runner,
            run1_id.clone(),
            fence1,
            GITHUB,
            Some(scope_value.clone()),
        )
        .await;
        assert!(
            !retried.approved_by_connection,
            "retry attempt {attempt} after person revoke must not auto-approve"
        );
        assert!(
            matches!(
                retried.requested,
                Requested::Pending {
                    retry_action: None,
                    ..
                }
            ),
            "retry attempt {attempt} must return Pending with retry_action: None, got {:?}",
            retried.requested
        );
    }
}
