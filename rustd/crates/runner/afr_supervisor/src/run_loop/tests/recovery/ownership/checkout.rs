//! A native task narrows the run's checkout to the repository it works in.

use super::*;
use af_wire::policy::{RepositoryAccess, RepositoryBinding};

/// The fixture's run, offering `git` over `acme/widget` and `acme/gadget`.
fn bound(fixture: &mut Fixture) {
    fixture.run.policy.tools = vec![afr_tools::catalog::GIT.name().into()];
    fixture.run.policy.repository_binding = Some(RepositoryBinding {
        repositories: vec!["acme/widget".into(), "acme/gadget".into()],
        access: RepositoryAccess::Write,
        bases: std::collections::BTreeMap::from([
            ("acme/widget".into(), "main".into()),
            ("acme/gadget".into(), "main".into()),
        ]),
        providers: std::collections::BTreeMap::new(),
        origins: std::collections::BTreeMap::new(),
        repair_branch: None,
    });
}

fn target(fixture: &mut Fixture, target: DurableTaskTarget) -> Result<()> {
    fixture
        .prepared
        .inputs
        .current_durable_task
        .as_mut()
        .ok_or_else(|| error::config("fixture task missing"))?
        .target = target;
    Ok(())
}

fn pull_request(repository: &str) -> DurableTaskTarget {
    DurableTaskTarget::ExistingPr {
        repository: repository.to_owned(),
        repository_id: 42,
        number: 3,
        branch: "repair".to_owned(),
        base: "main".to_owned(),
        head: "a".repeat(40),
        tree: "b".repeat(40),
        url: format!("https://github.com/{repository}/pull/3"),
    }
}

#[tokio::test]
async fn an_api_only_durable_task_checks_nothing_out_even_with_bound_repositories() -> Result<()> {
    let mut fixture = Fixture::new(|_| None)?;
    bound(&mut fixture);
    target(&mut fixture, DurableTaskTarget::ApiOnly)?;
    let run = fixture.run()?;

    assert!(
        matches!(run.plan(None), Ok(Some(_))),
        "the run alone checks out"
    );
    assert!(matches!(run.plan(Some(&fixture.prepared)), Ok(None)));
    Ok(())
}

#[tokio::test]
async fn a_pull_request_durable_task_checks_out_only_its_repository_at_its_branch() -> Result<()> {
    let mut fixture = Fixture::new(|_| None)?;
    bound(&mut fixture);
    target(&mut fixture, pull_request("acme/gadget"))?;
    let run = fixture.run()?;

    let plan = run
        .plan(Some(&fixture.prepared))
        .map_err(|_ending| error::config("the task's repository was refused"))?
        .ok_or_else(|| error::config("the task's repository was not planned"))?;

    let planned: Vec<_> = plan
        .wanted
        .iter()
        .map(|checkout| (checkout.repository, checkout.base))
        .collect();
    assert_eq!(planned, [("acme/gadget", Some("repair"))]);
    Ok(())
}

#[tokio::test]
async fn a_pull_request_outside_the_checkout_policy_ends_the_run_at_startup() -> Result<()> {
    let mut fixture = Fixture::new(|_| None)?;
    bound(&mut fixture);
    target(&mut fixture, pull_request("acme/elsewhere"))?;
    let run = fixture.run()?;

    let refused = run.plan(Some(&fixture.prepared));

    let Err(ending) = refused else {
        return Err(error::config("a foreign repository was planned"));
    };
    assert!(matches!(
        *ending,
        Ending::Failed {
            detail: "a bound repository could not be checked out into the workspace",
            ..
        }
    ));
    Ok(())
}

#[tokio::test]
async fn a_pull_request_checks_out_via_mintable_github_and_refuses_invalid_path() -> Result<()> {
    let mut fixture = Fixture::new(|_| None)?;
    fixture.run.policy.tools = vec![afr_tools::catalog::GIT.name().into()];
    fixture.run.policy.repository_binding = None;
    fixture.run.policy.mintable = vec![af_wire::policy::Mintable {
        name: afr_tools::sandbox::CREDENTIAL_GITHUB.into(),
        integration: afr_tools::sandbox::CREDENTIAL_GITHUB.into(),
        allowed_hosts: vec!["api.github.com".into()],
    }];

    target(&mut fixture, pull_request("acme/elsewhere"))?;
    let run = fixture.run()?;
    let plan = run
        .plan(Some(&fixture.prepared))
        .map_err(|_ending| error::config("mintable github should allow ExistingPr checkout"))?
        .ok_or_else(|| error::config("mintable github should plan a checkout"))?;
    let planned: Vec<_> = plan
        .wanted
        .iter()
        .map(|checkout| (checkout.repository, checkout.base))
        .collect();
    assert_eq!(planned, [("acme/elsewhere", Some("repair"))]);

    target(&mut fixture, pull_request("../escape"))?;
    let run = fixture.run()?;
    let Err(ending) = run.plan(Some(&fixture.prepared)) else {
        return Err(error::config("invalid repository path must be refused"));
    };
    assert!(matches!(
        *ending,
        Ending::Failed {
            detail: "a bound repository could not be checked out into the workspace",
            ..
        }
    ));
    Ok(())
}
