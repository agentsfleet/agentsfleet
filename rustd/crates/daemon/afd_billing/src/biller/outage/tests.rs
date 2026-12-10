use afd_db::error::database_answer;

use super::FailOpen;
use crate::Result;
use crate::biller::{Account, Ask, Balance, Biller, Funds, WorkKey};
use crate::error::query;

/// A biller whose `check` always fails the way it was built to.
#[derive(Debug)]
struct Failing(fn() -> sqlx::Error);

#[async_trait::async_trait]
impl Biller for Failing {
    async fn check(&self, _ask: &Ask) -> Result<Funds> {
        Err(query("read a balance")((self.0)()))
    }

    async fn balance(&self, _payer: &Account) -> Result<Balance> {
        Err(query("read a balance")((self.0)()))
    }
}

fn ask() -> Ask {
    let id = afd_db::test_util::mint_id();
    Ask {
        work: WorkKey::FleetRun(id.clone()),
        payer: Account {
            tenant: id.clone(),
            workspace: id,
        },
        next: crate::Nanos::from_i64(1),
    }
}

fn reset() -> sqlx::Error {
    sqlx::Error::Io(std::io::Error::new(
        std::io::ErrorKind::ConnectionReset,
        "reset by peer",
    ))
}

fn unique_violation() -> sqlx::Error {
    database_answer("23505")
}

#[tokio::test]
async fn a_connection_lost_mid_query_is_admitted_unconfirmed() {
    let open = FailOpen::new(Failing(reset));
    assert_eq!(open.check(&ask()).await.ok(), Some(Funds::Unconfirmed));
}

#[tokio::test]
async fn a_statement_defect_is_refused_not_admitted() {
    let biller = FailOpen::new(Failing(unique_violation));
    let refused = biller.check(&ask()).await.err();
    assert!(
        refused.is_some_and(|fault| !fault.is_datastore_unavailable()),
        "a constraint failure is a defect, refused"
    );
}

fn lock_wait_expired() -> sqlx::Error {
    database_answer("55P03")
}

fn statement_cancelled() -> sqlx::Error {
    database_answer("57014")
}

/// Contention on the wallet lock is the datastore answering "not now": not a
/// lost connection, but still a biller with no answer, so the work is admitted
/// exactly as it is for an outage.
#[tokio::test]
async fn a_lock_wait_past_its_timeout_is_admitted_unconfirmed() {
    for contended in [
        lock_wait_expired as fn() -> sqlx::Error,
        statement_cancelled,
    ] {
        let open = FailOpen::new(Failing(contended));
        assert_eq!(open.check(&ask()).await.ok(), Some(Funds::Unconfirmed));
    }
}

#[tokio::test]
async fn fail_open_forwards_tranche_and_hold_methods_and_default_biller_impls() {
    #[derive(Debug)]
    struct OkBiller;
    #[async_trait::async_trait]
    impl Biller for OkBiller {
        async fn check(&self, _ask: &Ask) -> Result<Funds> {
            Ok(Funds::Covered)
        }
        async fn balance(&self, _payer: &Account) -> Result<Balance> {
            Ok(Balance {
                balance: crate::Nanos::from_i64(100),
                exhausted_at: None,
            })
        }
    }
    let open = FailOpen::new(OkBiller);
    let id = afd_db::test_util::mint_id();
    let payer = Account {
        tenant: id.clone(),
        workspace: id.clone(),
    };
    let reserve_ask = crate::biller::ReserveAsk {
        work: WorkKey::FleetRun(id.clone()),
        payer: payer.clone(),
        posture: crate::Posture::Platform,
        floor: crate::Nanos::from_i64(1),
    };
    assert_eq!(open.reserve(&reserve_ask).await.ok(), Some(Funds::Covered));
    assert_eq!(
        open.deduct(
            &payer,
            None,
            crate::Nanos::from_i64(1),
            crate::Nanos::from_i64(1)
        )
        .await
        .ok(),
        Some(Funds::Covered)
    );
    assert_eq!(open.mark_attempt_settled(&id, false).await.ok(), Some(()));
    assert_eq!(open.release_all_tranches().await.ok(), Some(0));
}
