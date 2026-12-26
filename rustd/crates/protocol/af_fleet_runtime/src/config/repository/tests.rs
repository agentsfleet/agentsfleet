#![expect(
    clippy::expect_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use super::{Access, RepositoryBinding};

#[test]
fn from_configured_with_origins_builds_deduplicated_binding_and_preserves_providers_and_bases() {
    assert!(RepositoryBinding::from_configured_with_origins(Vec::new(), Access::Write).is_none());
    assert!(
        RepositoryBinding::from_configured_with_origins(
            [(
                "github".to_owned(),
                "   ".to_owned(),
                Some("main".to_owned()),
                None
            )],
            Access::Write
        )
        .is_none()
    );
    assert!(
        RepositoryBinding::from_configured_with_origins(
            [("  ".to_owned(), "acme/app".to_owned(), None, None)],
            Access::Write
        )
        .is_none()
    );

    let write = RepositoryBinding::from_configured_with_origins(
        [
            (
                "GitHub".to_owned(),
                "Acme/App".to_owned(),
                Some("main".to_owned()),
                None,
            ),
            (
                "github".to_owned(),
                "acme/app".to_owned(),
                Some("release".to_owned()),
                None,
            ),
            ("github".to_owned(), "ACME/APP".to_owned(), None, None),
            (
                "gitlab".to_owned(),
                "acme/docs".to_owned(),
                Some("  ".to_owned()),
                None,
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

    let read = RepositoryBinding::from_configured_with_origins(
        [(
            "gitlab".to_owned(),
            "acme/app".to_owned(),
            Some("main".to_owned()),
            None,
        )],
        Access::Read,
    )
    .expect("read binding");
    assert_eq!(read.access(), Access::Read);
    assert_eq!(read.base_for("acme/app"), Some("main"));
    assert_eq!(read.provider_for("acme/app"), "gitlab");
}

#[test]
fn from_configured_with_origins_clears_stale_origin_and_base_on_provider_overwrite() {
    let binding = RepositoryBinding::from_configured_with_origins(
        [
            (
                "gitlab".to_owned(),
                "acme/app".to_owned(),
                Some("develop".to_owned()),
                Some("https://git.corp.internal/".to_owned()),
            ),
            ("github".to_owned(), "acme/app".to_owned(), None, None),
            (
                "gitlab".to_owned(),
                "group/sub/svc".to_owned(),
                Some("main".to_owned()),
                Some("https://git.corp.internal".to_owned()),
            ),
        ],
        Access::Write,
    )
    .expect("binding");

    assert_eq!(binding.provider_for("acme/app"), "github");
    assert_eq!(binding.origin_for("acme/app"), None);
    assert_eq!(binding.base_for("acme/app"), None);
    assert_eq!(binding.provider_for("group/sub/svc"), "gitlab");
    assert_eq!(
        binding.origin_for("group/sub/svc"),
        Some("https://git.corp.internal")
    );
    assert_eq!(binding.base_for("group/sub/svc"), Some("main"));
    assert_eq!(binding.origins().len(), 1);
}
