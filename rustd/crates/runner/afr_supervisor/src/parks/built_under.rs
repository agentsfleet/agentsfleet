//! The network policy, repository binding and resolved egress a parked sandbox
//! was built under, as part of its key: a run asking under any other gets a
//! fresh sandbox.

use std::borrow::Cow;

use af_wire::policy::{ExecutionPolicy, NetworkPolicy, RepositoryBinding};

use crate::egress::{Bound, Reach};

/// What a sandbox was built under, owned, so a park outlives the run that
/// parked it and a changed policy never runs in a sandbox built for the old
/// one. Compared field by field, as the wire types are.
///
/// The egress is what the runner's assignment reaches, by name: a sandbox
/// built to share the host's network, or to reach other names, never serves a
/// run the runner now assigns otherwise. The addresses are left out, so a
/// name that resolves elsewhere since keeps its park, and the resumed sandbox
/// takes the new addresses in place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BuiltUnder {
    network: NetworkPolicy,
    repositories: Option<RepositoryBinding<'static>>,
    egress: Reach,
}

impl BuiltUnder {
    /// What a run under `policy`, reaching what `egress` admits, builds its
    /// sandbox under.
    pub(crate) fn of(policy: &ExecutionPolicy<'_>, egress: &Bound) -> Self {
        Self {
            network: policy.network_policy,
            repositories: policy
                .repository_binding
                .as_ref()
                .map(|binding| RepositoryBinding {
                    repositories: owned(&binding.repositories),
                    access: binding.access,
                    bases: binding
                        .bases
                        .iter()
                        .map(|(repo, base)| {
                            (
                                Cow::Owned(repo.as_ref().to_owned()),
                                Cow::Owned(base.as_ref().to_owned()),
                            )
                        })
                        .collect(),
                    providers: binding
                        .providers
                        .iter()
                        .map(|(repo, provider)| {
                            (
                                Cow::Owned(repo.as_ref().to_owned()),
                                Cow::Owned(provider.as_ref().to_owned()),
                            )
                        })
                        .collect(),
                    origins: binding
                        .origins
                        .iter()
                        .map(|(repo, origin)| {
                            (
                                Cow::Owned(repo.as_ref().to_owned()),
                                Cow::Owned(origin.as_ref().to_owned()),
                            )
                        })
                        .collect(),
                    repair_branch: None,
                }),
            egress: egress.reach(),
        }
    }

    /// A policy under `network` and binding no repository, for a suite that
    /// files parks by hand.
    #[cfg(test)]
    pub(crate) fn with_network(network: NetworkPolicy) -> Self {
        Self {
            network,
            repositories: None,
            egress: Reach::Isolated,
        }
    }
}

/// `texts`, each its own copy.
fn owned(texts: &[Cow<'_, str>]) -> Vec<Cow<'static, str>> {
    texts
        .iter()
        .map(|text| Cow::Owned(text.as_ref().to_owned()))
        .collect()
}

#[cfg(test)]
#[path = "built_under_tests.rs"]
mod tests;
