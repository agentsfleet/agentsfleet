//! The credential-class matrix: every policy against every class, in one place.
#![cfg(feature = "test-util")]

use afd_auth::principal::PersonCredential;
use afd_http::auth::{AnyClass, ClassPolicy, SignedInClass};

const SESSION: PersonCredential = PersonCredential::SessionToken {
    workspace_scope: None,
};

fn admits(admitted: &[PersonCredential], credential: &PersonCredential) -> bool {
    admitted
        .iter()
        .any(|a| std::mem::discriminant(a) == std::mem::discriminant(credential))
}

const CLASSES: [PersonCredential; 3] = [
    SESSION,
    PersonCredential::CliSession,
    PersonCredential::TenantApiKey,
];

#[test]
fn every_policy_admits_exactly_the_documented_classes() {
    let matrix: [(&str, &[PersonCredential], [bool; 3]); 2] = [
        ("any", AnyClass::ADMITS, [true, true, true]),
        ("signed in", SignedInClass::ADMITS, [true, true, false]),
    ];
    for (name, admitted, expected) in matrix {
        let actual = CLASSES.each_ref().map(|class| admits(admitted, class));
        assert_eq!(
            actual, expected,
            "{name} admits [session, cli_session, API key] differently from the documented matrix"
        );
    }
}

#[test]
fn signed_in_policy_admits_humans_and_refuses_api_keys() {
    assert!(admits(SignedInClass::ADMITS, &SESSION));
    assert!(admits(SignedInClass::ADMITS, &PersonCredential::CliSession));
    assert!(!admits(
        SignedInClass::ADMITS,
        &PersonCredential::TenantApiKey
    ));
}

#[test]
fn every_policy_is_diagnosable() {
    assert_ne!(AnyClass::EVENT, "");
    assert_ne!(SignedInClass::EVENT, "");
    assert_ne!(AnyClass::EVENT, SignedInClass::EVENT);
    assert_ne!(SignedInClass::DETAIL, "");
}
