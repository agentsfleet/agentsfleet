//! A foreign crate's failure lifted into this crate's error keeps its source,
//! and its code, sentence and outage class where that crate decided them.

use std::error::Error as _;

use super::Error;

/// The first error the database layer can produce, for lifting through a
/// downstream crate's `From`.
fn first_db_error() -> Result<afd_db::Error, &'static str> {
    afd_db::error::one_of_each_kind()
        .into_iter()
        .next()
        .map(|(_kind, error)| error)
        .ok_or("database test utility exposes no error")
}

/// The datastore and store-backed crates' failures, lifted.
fn lifted_stores() -> Result<[Error; 6], &'static str> {
    let database = afd_db::error::one_of_each_kind()
        .into_iter()
        .find(|(kind, _error)| *kind == "datastore unavailable")
        .map(|(_kind, error)| error)
        .ok_or("database test utility has no outage kind")?;
    Ok([
        Error::from(database),
        Error::from(afd_credential::Error::from(first_db_error()?)),
        Error::from(afd_billing::Error::from(first_db_error()?)),
        Error::from(afd_turns::view::Error::from(first_db_error()?)),
        Error::from(afd_turns::Error::from(first_db_error()?)),
        Error::from(afd_outbound::Error::from(first_db_error()?)),
    ])
}

/// An identifier, a config value and an entropy draw that failed, lifted.
fn lifted_inputs() -> Result<[Error; 3], &'static str> {
    let identifier = af_core::id::Uuid7::parse("not-an-id")
        .err()
        .ok_or("fixture id unexpectedly parsed")?;
    let config = af_fleet_runtime::FleetName::parse("")
        .err()
        .ok_or("fixture fleet name unexpectedly parsed")?;
    let (entropy, control) = af_crypto::entropy::Entropy::new_mocked();
    control.fail_next();
    let mut bytes = [0_u8; af_core::id::ENTROPY_LEN];
    let entropy = entropy
        .fill(&mut bytes)
        .err()
        .ok_or("the controlled entropy source unexpectedly answered")?;
    Ok([
        Error::from(identifier),
        Error::from(config),
        Error::from(entropy),
    ])
}

#[test]
fn foreign_datastore_queue_identifier_and_config_errors_lift_with_sources()
-> Result<(), &'static str> {
    let lifted = lifted_stores()?.into_iter().chain(lifted_inputs()?);
    for failure in lifted {
        let _unavailable = failure.is_datastore_unavailable();
        assert!(failure.source().is_some());
        assert!(!failure.detail().is_empty(), "{:?}", failure.detail());
        assert!(
            !failure.code().as_str().is_empty(),
            "{:?}",
            failure.code().as_str()
        );
    }
    Ok(())
}

/// A memory-store failure answers with the code, the sentence and the outage
/// class `afd_memory` decided; the run plane restates none of them.
#[test]
fn a_memory_store_failure_keeps_the_memory_crates_classification() -> Result<(), &'static str> {
    let outage = afd_db::error::one_of_each_kind()
        .into_iter()
        .find(|(kind, _error)| *kind == "datastore unavailable")
        .map(|(_kind, error)| error)
        .ok_or("database test utility has no outage kind")?;
    let unreadable_writer = af_core::id::Uuid7::parse("not-an-id")
        .err()
        .ok_or("fixture id unexpectedly parsed")?;

    for (memory, unavailable) in [
        (afd_memory::Error::from(outage), true),
        (afd_memory::Error::from(unreadable_writer), false),
    ] {
        let (code, detail) = (memory.code(), memory.detail());
        let lifted = Error::from(memory);

        assert_eq!(lifted.code(), code);
        assert_eq!(lifted.detail(), detail);
        assert_eq!(lifted.is_datastore_unavailable(), unavailable);
        assert!(lifted.source().is_some());
    }
    Ok(())
}

/// A vault failure answers with the code and the sentence the vault decided,
/// through the credential plane: one conversion, no restating.
///
/// The outage class is the credential family's, which the run plane has never
/// counted as a datastore outage (`classify/availability.rs`), so it is not
/// compared here.
#[test]
fn a_vault_failure_keeps_the_vault_crates_code_and_sentence() {
    for (kind, database) in afd_db::error::one_of_each_kind() {
        let vault = afd_vault::Error::from(database);
        let decided = (vault.code(), vault.detail());

        let lifted = Error::from(vault);

        assert_eq!((lifted.code(), lifted.detail()), decided, "{kind}");
        assert!(lifted.source().is_some(), "{kind} keeps its cause");
    }
}

/// A runner-host or setup-chat failure answers with the code, the sentence and
/// the outage class its own crate decided, for every kind that crate has: the
/// run plane restates none of them.
#[test]
fn runner_and_setup_failures_keep_their_crates_classification() {
    let runners = afd_runner::error::one_of_each_kind()
        .into_iter()
        .map(|(kind, runner)| {
            let decided = (
                runner.code(),
                runner.detail(),
                runner.is_datastore_unavailable(),
            );
            (kind, decided, Error::from(runner))
        });
    let triggers = afd_db::error::one_of_each_kind()
        .into_iter()
        .map(|(kind, database)| {
            let rows = afd_ingress::Error::from(database);
            let decided = (rows.code(), rows.detail(), rows.is_datastore_unavailable());
            (kind, decided, Error::from(rows))
        });

    let mut outages = 0;
    for (kind, decided, lifted) in runners.chain(triggers) {
        let read = (
            lifted.code(),
            lifted.detail(),
            lifted.is_datastore_unavailable(),
        );
        assert_eq!(read, decided, "{kind}");
        assert!(lifted.source().is_some(), "{kind} keeps its cause");
        outages += usize::from(read.2);
    }
    assert!(
        outages > 0,
        "an outage sample proves the class is carried, not defaulted"
    );
}

/// A scrub that could not be built answers the fixed operation failure: the
/// matcher's refusal is the runner's own fault, and its wording stays in the
/// log rather than reaching whoever asked.
#[test]
fn a_scrub_that_cannot_be_built_is_an_operation_failure() -> Result<(), &'static str> {
    let (_label, scrub) = af_secrets::error::one_of_each_kind()
        .into_iter()
        .find(|(label, _error)| *label == "matcher")
        .ok_or("the secrets sample has no matcher kind")?;
    let lifted = Error::from(scrub);

    let code = af_core::error_code::INTERNAL_OPERATION_FAILED;
    assert_eq!(lifted.code(), code);
    assert_eq!(lifted.detail(), af_core::error::DETAIL_OPERATION_FAILED);
    assert!(!lifted.is_datastore_unavailable());
    assert_eq!(
        lifted.source().map(ToString::to_string),
        Some(format!(
            "[{}] the secret scrub could not be built",
            code.as_str()
        ))
    );
    Ok(())
}

/// An approval-store failure answers with the code, the sentence and the
/// outage class `afd_approval` decided, for every kind the database layer has:
/// a run's access request restates none of them.
#[test]
fn an_approval_store_failure_keeps_the_approval_crates_classification() {
    let mut outages = 0;
    for (kind, database) in afd_db::error::one_of_each_kind() {
        let approval = afd_approval::Error::from(database);
        let decided = (
            approval.code(),
            approval.detail(),
            approval.is_datastore_unavailable(),
        );

        let lifted = Error::from(approval);

        let read = (
            lifted.code(),
            lifted.detail(),
            lifted.is_datastore_unavailable(),
        );
        assert_eq!(read, decided, "{kind}");
        assert!(lifted.source().is_some(), "{kind} keeps its cause");
        outages += usize::from(read.2);
    }
    assert!(
        outages > 0,
        "an outage sample proves the class is carried, not defaulted"
    );
}
