use std::collections::BTreeMap;

use af_fleet_runtime::config::Access;

use super::{CheckoutRepo, CheckoutRepositories, Restrictions};

#[test]
fn restrictions_separate_vault_and_mcp_namespaces() {
    let restrictions = Restrictions::from_parts(["github", "sentry"], ["notion-mcp"]);
    assert!(restrictions.is_vault_restricted("github"));
    assert!(restrictions.is_vault_restricted("sentry"));
    assert!(!restrictions.is_vault_restricted("notion-mcp"));
    assert!(restrictions.is_mcp_restricted("notion-mcp"));
    assert!(!restrictions.is_mcp_restricted("github"));

    let mut inserted = Restrictions::default();
    inserted.insert("vault", "github".to_owned());
    inserted.insert("mcp", "notion-mcp".to_owned());
    inserted.insert("unknown", "ignored".to_owned());
    assert!(inserted.is_vault_restricted("github"));
    assert!(inserted.is_mcp_restricted("notion-mcp"));
    assert!(!inserted.is_vault_restricted("ignored"));
    assert!(!inserted.is_mcp_restricted("ignored"));
}

#[test]
fn binding_projects_only_connected_available_providers_and_connector_origins() {
    let repos = CheckoutRepositories(vec![
        CheckoutRepo {
            provider: "github".to_owned(),
            repository: "acme/api".to_owned(),
            base_branch: Some("main".to_owned()),
        },
        CheckoutRepo {
            provider: "gitlab".to_owned(),
            repository: "acme/other".to_owned(),
            base_branch: Some("trunk".to_owned()),
        },
    ]);
    let only_github = BTreeMap::from([("github", None)]);
    let write = repos.binding(&only_github, Access::Write);
    let Some(write) = write else {
        unreachable!("binding built");
    };
    assert_eq!(
        write
            .repositories()
            .iter()
            .map(AsRef::as_ref)
            .collect::<Vec<_>>(),
        ["acme/api"]
    );
    assert_eq!(write.base_for("acme/api"), Some("main"));
    assert_eq!(write.provider_for("acme/api"), "github");
    assert_eq!(write.origin_for("acme/api"), None);

    let both = BTreeMap::from([
        ("github", None),
        ("gitlab", Some("https://git.acme.internal/")),
    ]);
    let Some(read) = repos.binding(&both, Access::Read) else {
        unreachable!("read binding");
    };
    assert_eq!(read.access(), Access::Read);
    assert_eq!(read.base_for("acme/api"), Some("main"));
    assert_eq!(read.base_for("acme/other"), Some("trunk"));
    assert_eq!(read.provider_for("acme/api"), "github");
    assert_eq!(read.provider_for("acme/other"), "gitlab");
    assert_eq!(
        read.origin_for("acme/other"),
        Some("https://git.acme.internal/")
    );

    assert!(repos.binding(&BTreeMap::new(), Access::Write).is_none());
}
