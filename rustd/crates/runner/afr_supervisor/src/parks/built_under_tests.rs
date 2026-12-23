//! A park's policy key: the same run policy files the same key, and a
//! change to any field it carries files another.
#![expect(
    clippy::unwrap_used,
    reason = "test module: an allowlist the test built itself is under its cap"
)]

use std::borrow::Cow;
use std::net::Ipv4Addr;

use af_wire::policy::{ExecutionPolicy, RepositoryAccess, RepositoryBinding};
use afr_engine::Allowlist;

use super::BuiltUnder;
use crate::egress::Bound;
use crate::test_support::{FLEET_ID, RUN_ID, payload};

/// A host the fixture run does not reach, and another.
const HOST: &str = "api.github.com";
const OTHER_HOST: &str = "api.linear.app";
/// A repository a binding names, and another.
const REPOSITORY: &str = "agentsfleet/agentsfleet";
const OTHER_REPOSITORY: &str = "agentsfleet/docs";
/// The branch a binding writes on, and another.
const BRANCH: &str = "main";
const OTHER_BRANCH: &str = "release";

/// A policy change, applied to the fixture run's.
type Change = fn(&mut ExecutionPolicy<'static>);

/// The key the fixture run's policy files once `change` is applied.
fn key(change: Change) -> BuiltUnder {
    let mut policy = payload(RUN_ID, FLEET_ID).policy;
    change(&mut policy);
    BuiltUnder::of(&policy, &Bound::Isolated)
}

/// A binding with `access` to `repositories` on `branch`.
fn binding(
    repositories: &[&'static str],
    access: RepositoryAccess,
    branch: &'static str,
) -> RepositoryBinding<'static> {
    RepositoryBinding {
        repositories: repositories.iter().copied().map(Cow::Borrowed).collect(),
        access,
        bases: repositories
            .iter()
            .copied()
            .map(|repository| (Cow::Borrowed(repository), Cow::Borrowed(branch)))
            .collect(),
        providers: std::collections::BTreeMap::new(),
        origins: std::collections::BTreeMap::new(),
        repair_branch: None,
    }
}

fn unchanged(_policy: &mut ExecutionPolicy<'static>) {}

fn bound(policy: &mut ExecutionPolicy<'static>) {
    policy.repository_binding = Some(binding(&[REPOSITORY], RepositoryAccess::Read, BRANCH));
}

#[test]
fn the_same_policy_files_the_same_key() {
    assert_eq!(key(unchanged), key(unchanged));
    assert_eq!(key(bound), key(bound));
}

#[test]
fn a_change_to_any_network_field_files_another_key() {
    let changes: [Change; 2] = [
        |policy| policy.network_policy.http_egress = af_wire::policy::HttpEgress::Public,
        |policy| policy.network_policy.package_manager_domains = true,
    ];

    for (index, change) in changes.into_iter().enumerate() {
        assert_ne!(key(change), key(unchanged), "network change {index}");
    }
}

#[test]
fn a_change_to_the_repository_binding_files_another_key() {
    let changes: [Change; 6] = [
        |policy| policy.repository_binding = None,
        |policy| {
            let more = binding(
                &[REPOSITORY, OTHER_REPOSITORY],
                RepositoryAccess::Read,
                BRANCH,
            );
            policy.repository_binding = Some(more);
        },
        |policy| {
            let write = binding(&[REPOSITORY], RepositoryAccess::Write, BRANCH);
            policy.repository_binding = Some(write);
        },
        |policy| {
            let other = binding(&[REPOSITORY], RepositoryAccess::Read, OTHER_BRANCH);
            policy.repository_binding = Some(other);
        },
        |policy| {
            let mut gitlab = binding(&[REPOSITORY], RepositoryAccess::Read, BRANCH);
            gitlab
                .providers
                .insert(Cow::Borrowed(REPOSITORY), Cow::Borrowed("gitlab"));
            policy.repository_binding = Some(gitlab);
        },
        |policy| {
            let mut custom_origin = binding(&[REPOSITORY], RepositoryAccess::Read, BRANCH);
            custom_origin.origins.insert(
                Cow::Borrowed(REPOSITORY),
                Cow::Borrowed("https://git.acme.internal/"),
            );
            policy.repository_binding = Some(custom_origin);
        },
    ];

    for (index, change) in changes.into_iter().enumerate() {
        assert_ne!(key(change), key(bound), "binding change {index}");
    }
}

/// The runner's egress is part of the key: the same run policy under
/// another network the runner was assigned files another key.
#[test]
fn a_change_to_the_runners_egress_files_another_key() {
    let policy = payload(RUN_ID, FLEET_ID).policy;
    let under = |egress: Bound| BuiltUnder::of(&policy, &egress);

    assert_eq!(under(Bound::Host), under(Bound::Host));
    assert_ne!(under(Bound::Host), under(Bound::Isolated));
}

/// An allowlisted egress files its key by the names it reaches: the same
/// names at new addresses file the same key, so the park is kept and its
/// sandbox takes the new addresses; another name files another key.
#[test]
fn an_allowlist_files_its_key_by_name_not_address() {
    let policy = payload(RUN_ID, FLEET_ID).policy;
    let reaching = |names: &[&str], last: u8| {
        let entries = names
            .iter()
            .map(|name| ((*name).to_owned(), Ipv4Addr::new(192, 0, 2, last)))
            .collect();
        BuiltUnder::of(&policy, &Bound::Allowed(Allowlist::new(entries).unwrap()))
    };

    assert_eq!(reaching(&[HOST], 1), reaching(&[HOST], 2));
    assert_ne!(reaching(&[HOST], 1), reaching(&[HOST, OTHER_HOST], 1));
}
