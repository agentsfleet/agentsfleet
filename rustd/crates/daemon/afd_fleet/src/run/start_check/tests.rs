//! The payer gate and the unowned-workspace refusal, which decide without a
//! datastore.

#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking on an unmet precondition"
)]

use super::{Declined, Refusal, Transient, payer_gate, unowned_workspace};
use af_core::id::Uuid7;

/// A workspace identifier. Its VALUE is immaterial here — `unowned_workspace`
/// reads it only to name the workspace in the line it logs.
fn workspace() -> Uuid7 {
    Uuid7::parse("019329c5-0000-7000-8000-0000000000f1").expect("the fixture id is canonical")
}

/// A workspace naming no tenant ends the event rather than retrying it.
///
/// The distinction the whole [`super::StartCheck`] enum exists for: a broken
/// foreign key is not a datastore that will answer next time. Waiting does
/// not fix it, and answering `Retry` would leave the delivery leasable
/// forever — every poll re-reading the same missing row.
#[test]
fn a_workspace_that_resolves_to_no_tenant_is_refused_terminally() {
    let decided = unowned_workspace(&workspace());

    assert_eq!(
        decided,
        Declined::Refuse(Refusal::labelled(
            af_core::turn::label::TENANT_RESOLVE_FAILED
        )),
        "an unowned workspace must end the event, not leave it leasable"
    );
    assert!(
        !matches!(decided, Declined::Retry(_)),
        "a missing foreign key is not something a later poll repairs"
    );
}

/// The refusal carries the label the events table stores.
///
/// `failure_label` is what an operator filters a dashboard on, so an empty
/// one would make these refusals invisible among every other ended event.
#[test]
fn the_refusal_carries_the_stored_failure_label() {
    let expected = Refusal::labelled(af_core::turn::label::TENANT_RESOLVE_FAILED);

    assert_eq!(unowned_workspace(&workspace()), Declined::Refuse(expected));
    assert!(!expected.label.is_empty(), "{:?}", expected.label);
}

/// A found payer is the tenant the gates bill.
#[test]
fn a_found_payer_is_the_tenant_to_bill() {
    let tenant = workspace();
    let judged = payer_gate(Ok(Some(tenant.clone())), &workspace()).expect("no fault to raise");
    assert_eq!(judged, Ok(tenant));
}

/// A workspace with no tenant is declined with the stored refusal label.
#[test]
fn an_unowned_payer_is_declined_as_a_refusal() {
    let judged = payer_gate(Ok(None), &workspace()).expect("no fault to raise");
    assert_eq!(
        judged,
        Err(Declined::Refuse(Refusal::labelled(
            af_core::turn::label::TENANT_RESOLVE_FAILED
        )))
    );
}

/// A payer read that failed retries under the payer gate's own name, rather
/// than ending an event a later read would bill or starting one nobody pays.
#[test]
fn an_unread_payer_retries_under_the_payer_gate() {
    let fault: afd_billing::Error = afd_db::error::missing_url(afd_db::DbRole::Default).into();
    let judged = payer_gate(Err(fault), &workspace()).expect("the payer gate absorbs its fault");
    assert_eq!(
        judged,
        Err(Declined::Retry(Transient {
            at: "run_tenant_lookup_failed"
        }))
    );
}

/// The money gates over a ledger nobody answers on, for a tenant already
/// found: what they decide under `posture`, and the lines they logged.
#[cfg(feature = "test-util")]
#[expect(
    clippy::future_not_send,
    reason = "a thread-local trace `Capture` lives across `.await`; one thread polls it"
)]
async fn decided_on_a_dead_ledger(
    posture: afd_billing::rates::Posture,
) -> (super::StartCheck, af_core::test_util::trace::Capture) {
    use af_core::test_util::trace::Capture;

    use super::{Request, money_gates};
    use crate::run::test_dead;

    let log = Capture::install();
    let (workspace, fleet, tenant) = (test_dead::id(2), test_dead::id(1), test_dead::id(3));
    let event = test_dead::id(5);
    let accounts = afd_billing::Accounts::new(test_dead::database());
    let biller = test_dead::biller();
    let decided = money_gates(
        &accounts,
        &biller,
        Ok(Some(tenant)),
        Request {
            workspace_id: &workspace,
            fleet_id: &fleet,
            turn_id: &event,
            posture,
            provider: "anthropic",
            model: "claude-fixture",
        },
        test_dead::AT,
    )
    .await
    .expect("every fault here is absorbed into a decision");
    (decided, log)
}

/// Asserts the dead-ledger outcome: the balance gate failed closed into a retry
/// under its own name, carrying the registry code and the cause's own code.
#[cfg(feature = "test-util")]
fn assert_balance_gate_fails_closed(
    decided: &super::StartCheck,
    log: &af_core::test_util::trace::Capture,
) {
    assert_eq!(
        *decided,
        super::StartCheck::Retry(Transient {
            at: "run_balance_unavailable"
        }),
        "an unreadable ledger fails closed into retry: {decided:?}"
    );
    let event = "run_balance_unavailable";
    let line = log.only(event).fields;
    assert_eq!(
        line.get("error_code").map(String::as_str),
        Some(af_core::error_code::INTERNAL_DB_QUERY.as_str()),
        "{event} names the registry code"
    );
    let reason = line.get("reason").map_or("", String::as_str);
    assert!(
        !reason.is_empty() && !reason.contains("[UZ-"),
        "{event}'s reason is the fault's sentence, its code kept out of it: {reason}"
    );
    assert!(
        line.get("cause_error_code")
            .is_some_and(|code| code.starts_with("UZ-")),
        "{event}: the ledger fault's own code rides `cause_error_code`: {line:?}"
    );
}

/// With the ledger unreachable, the catalogue read fails first: the balance
/// gate fails closed into a retry rather than admitting unfunded work.
#[cfg(feature = "test-util")]
#[tokio::test]
async fn an_unreadable_catalogue_fails_closed_into_retry() {
    let (decided, log) = decided_on_a_dead_ledger(afd_billing::rates::Posture::Platform).await;
    assert_balance_gate_fails_closed(&decided, &log);
}

/// With a priced estimate already known, a dead balance store fails closed on
/// `reserve` into a retry under `run_balance_unavailable`.
#[cfg(feature = "test-util")]
#[tokio::test]
async fn an_unreadable_balance_fails_closed_into_retry() {
    use af_core::test_util::trace::Capture;

    use super::{Request, money_gates_with};
    use crate::run::test_dead;

    let log = Capture::install();
    let (workspace, fleet, tenant) = (test_dead::id(2), test_dead::id(1), test_dead::id(3));
    let event = test_dead::id(5);
    let biller = test_dead::biller();
    let estimate: Result<afd_billing::rates::Estimate, &afd_billing::Error> = Ok(
        afd_billing::rates::Estimate::Priced(afd_billing::Nanos::from_i64(1_000)),
    );
    let decided = money_gates_with(
        &biller,
        Ok(Some(tenant)),
        Request {
            workspace_id: &workspace,
            fleet_id: &fleet,
            turn_id: &event,
            posture: afd_billing::rates::Posture::Platform,
            provider: "anthropic",
            model: "claude-fixture",
        },
        estimate,
    )
    .await
    .expect("every fault here is absorbed into a decision");
    assert_balance_gate_fails_closed(&decided, &log);
}

/// Self-managed (BYOK) runs skip credit holds and tranches altogether.
#[cfg(feature = "test-util")]
#[tokio::test]
async fn a_self_managed_run_skips_holds_and_starts() {
    let (decided, _log) = decided_on_a_dead_ledger(afd_billing::rates::Posture::SelfManaged).await;
    assert!(
        matches!(decided, super::StartCheck::Start(_)),
        "self-managed runs bypass credit holds: {decided:?}"
    );
}
