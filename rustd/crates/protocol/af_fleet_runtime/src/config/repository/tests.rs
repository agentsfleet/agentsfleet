#![expect(
    clippy::expect_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use super::{Access, RepositoryBinding};

#[test]
fn from_configured_builds_deduplicated_binding_and_preserves_providers_and_bases() {
    assert!(RepositoryBinding::from_configured(Vec::new(), Access::Write).is_none());
    assert!(
        RepositoryBinding::from_configured(
            [(
                "github".to_owned(),
                "   ".to_owned(),
                Some("main".to_owned())
            )],
            Access::Write
        )
        .is_none()
    );
    assert!(
        RepositoryBinding::from_configured(
            [("  ".to_owned(), "acme/app".to_owned(), None)],
            Access::Write
        )
        .is_none()
    );

    let write = RepositoryBinding::from_configured(
        [
            (
                "GitHub".to_owned(),
                "Acme/App".to_owned(),
                Some("main".to_owned()),
            ),
            (
                "github".to_owned(),
                "acme/app".to_owned(),
                Some("release".to_owned()),
            ),
            ("github".to_owned(), "ACME/APP".to_owned(), None),
            (
                "gitlab".to_owned(),
                "acme/docs".to_owned(),
                Some("  ".to_owned()),
            ),
        ],
        Access::Write,
    )
    .expect("non-empty binding");

    assert_eq!(write.access(), Access::Write);
    assert_eq!(
        write.repositories(),
        &[Box::from("Acme/App"), Box::from("acme/docs")]
    );
    assert_eq!(write.base_for("acme/app"), Some("release"));
    assert_eq!(write.base_for("acme/docs"), None);
    assert_eq!(write.provider_for("acme/app"), "github");
    assert_eq!(write.provider_for("acme/docs"), "gitlab");
    assert_eq!(write.provider_for("absent/repo"), "github");
    assert_eq!(write.bases().len(), 1);
    assert_eq!(write.providers().len(), 2);
}

#[test]
fn from_configured_drops_bases_for_read_only_mode() {
    let read = RepositoryBinding::from_configured(
        [(
            "gitlab".to_owned(),
            "acme/app".to_owned(),
            Some("main".to_owned()),
        )],
        Access::Read,
    )
    .expect("read binding");
    assert_eq!(read.access(), Access::Read);
    assert!(read.bases().is_empty());
    assert_eq!(read.provider_for("acme/app"), "gitlab");
}
