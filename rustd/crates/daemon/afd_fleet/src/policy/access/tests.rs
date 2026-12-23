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
}

#[test]
fn github_binding_projects_github_repos_and_extra_repo() {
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
    let write = repos.github_binding(Some("acme/extra"), Access::Write);
    let Some(write) = write else {
        unreachable!("binding built");
    };
    assert_eq!(
        write
            .repositories()
            .iter()
            .map(AsRef::as_ref)
            .collect::<Vec<_>>(),
        ["acme/api", "acme/extra"]
    );
    assert_eq!(write.base_for("acme/api"), Some("main"));
    assert_eq!(write.base_for("acme/extra"), None);

    let Some(read) = repos.github_binding(None, Access::Read) else {
        unreachable!("read binding");
    };
    assert_eq!(read.access(), Access::Read);
    assert_eq!(read.bases(), &std::collections::BTreeMap::new());

    // Case-insensitive duplicate `extra_repo` is not duplicated.
    let dedup = repos
        .github_binding(Some("ACME/API"), Access::Write)
        .unwrap_or_else(|| unreachable!("dedup binding"));
    assert_eq!(dedup.repositories().len(), 1);
}
