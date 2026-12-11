//! The credential-class matrix: every policy against every class, in one place.
#![cfg(feature = "test-util")]
#![expect(
    clippy::indexing_slicing,
    reason = "test target: a bad index should fail the test loudly, not be handled"
)]

use afd_auth::principal::PersonCredential;
use afd_http::auth::{AnyClass, ClassPolicy, FreshSessionClass, HumanClass, SignedInClass};

/// A session token with no workspace ceiling.
const SESSION: PersonCredential = PersonCredential::SessionToken {
    workspace_scope: None,
};

/// Whether `admits` carries `credential`'s class, by discriminant.
fn admits(admitted: &[PersonCredential], credential: &PersonCredential) -> bool {
    admitted
        .iter()
        .any(|a| std::mem::discriminant(a) == std::mem::discriminant(credential))
}

/// The three classes a person signs in with, in the matrix's column order.
const CLASSES: [PersonCredential; 3] = [
    SESSION,
    PersonCredential::CliCredential,
    PersonCredential::TenantApiKey,
];

/// The documented matrix (`docs/AUTH.md`, "One person, three credentials"):
/// each policy and whether it admits a session, a terminal and an API key.
/// Membership is the same for all three; these are the exceptions.
#[test]
fn every_policy_admits_exactly_the_documented_classes() {
    let matrix: [(&str, &[PersonCredential], [bool; 3]); 4] = [
        ("any", AnyClass::ADMITS, [true, true, true]),
        (
            "fresh session",
            FreshSessionClass::ADMITS,
            [true, false, false],
        ),
        ("human", HumanClass::ADMITS, [true, true, false]),
        ("signed in", SignedInClass::ADMITS, [true, true, false]),
    ];
    for (name, admitted, expected) in matrix {
        let actual = CLASSES.each_ref().map(|class| admits(admitted, class));
        assert_eq!(
            actual, expected,
            "{name} admits [session, terminal, API key] differently from the documented matrix"
        );
    }
}

/// The credential mint admits a browser/OAuth sign-in session and nothing else.
#[test]
fn the_session_only_policy_admits_exactly_one_class() {
    let admitted = FreshSessionClass::ADMITS;
    assert!(
        admits(admitted, &SESSION),
        "fresh session must admit a browser or OAuth sign-in session"
    );
    assert!(
        !admits(admitted, &PersonCredential::TenantApiKey),
        "fresh session must refuse an organisation's key"
    );
    assert!(
        !admits(admitted, &PersonCredential::CliCredential),
        "fresh session must refuse a credential minting its own successor"
    );
}

/// The revoke policy admits a terminal, so `logout` needs no browser.
#[test]
fn the_human_policy_admits_a_terminal_but_never_an_organisation() {
    assert!(
        admits(HumanClass::ADMITS, &PersonCredential::CliCredential),
        "a terminal must be able to end its own access without a browser"
    );
    assert!(
        admits(HumanClass::ADMITS, &SESSION),
        "a browser session can do anything a terminal can"
    );
    assert!(
        !admits(HumanClass::ADMITS, &PersonCredential::TenantApiKey),
        "an organisation's credential must not manage a person's"
    );
}

/// Every policy names a sentence and an event, and no two share an event.
#[test]
fn every_policy_is_diagnosable() {
    let events = [
        FreshSessionClass::EVENT,
        HumanClass::EVENT,
        SignedInClass::EVENT,
    ];
    for (index, event) in events.iter().enumerate() {
        assert!(!event.is_empty(), "a policy with no event cannot be traced");
        assert!(
            !events[index + 1..].contains(event),
            "{event} is claimed by two policies, so a log line cannot name which refused"
        );
    }
    for detail in [
        FreshSessionClass::DETAIL,
        HumanClass::DETAIL,
        SignedInClass::DETAIL,
    ] {
        assert!(
            !detail.is_empty(),
            "a refusal with no sentence tells the caller nothing"
        );
    }
}
