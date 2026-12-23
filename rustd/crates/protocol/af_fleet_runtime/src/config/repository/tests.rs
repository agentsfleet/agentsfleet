#![expect(
    clippy::expect_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use super::{Access, RepositoryBinding};

#[test]
fn from_configured_builds_deduplicated_binding_and_preserves_bases_on_write() {
    assert!(RepositoryBinding::from_configured(Vec::new(), Access::Write).is_none());
    assert!(
        RepositoryBinding::from_configured(
            [("   ".to_owned(), Some("main".to_owned()))],
            Access::Write
        )
        .is_none()
    );

    let write = RepositoryBinding::from_configured(
        [
            ("Acme/App".to_owned(), Some("main".to_owned())),
            ("acme/app".to_owned(), Some("release".to_owned())),
            ("ACME/APP".to_owned(), None),
            ("acme/docs".to_owned(), Some("  ".to_owned())),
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
    assert_eq!(write.bases().len(), 1);
}

#[test]
fn from_configured_drops_bases_for_read_only_mode() {
    let read = RepositoryBinding::from_configured(
        [("acme/app".to_owned(), Some("main".to_owned()))],
        Access::Read,
    )
    .expect("read binding");
    assert_eq!(read.access(), Access::Read);
    assert!(read.bases().is_empty());
}
