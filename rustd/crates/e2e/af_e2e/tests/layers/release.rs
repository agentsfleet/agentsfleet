//! What the runner binary's shipped graph links: no datastore client, and as
//! released no guest crate.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::rules::RUNNER_BINARY;
use crate::rules::shipped;
use crate::workspace::{Kind, Layer, Member, Workspace};

/// The datastore clients no runner crate may name.
const DATASTORE_CLIENTS: [&str; 2] = ["sqlx", "async-nats"];

/// Every datastore client the runner binary's shipped graph links: a
/// required dependency on `sqlx` or `async-nats`, or an edge or a forwarded
/// feature that turns on a workspace crate's feature naming one, such as
/// `af_core`'s `sqlx`. An optional client behind a feature nothing turns on
/// is not linked, so its declaration alone is no violation.
pub(crate) fn runner_datastores(workspace: &Workspace) -> Vec<String> {
    let mut violations = Vec::new();
    for name in reach(workspace, RUNNER_BINARY) {
        let Some(member) = workspace.members.get(&name) else {
            continue;
        };
        for dep in member.deps.iter().filter(|dep| dep.kind != Kind::Dev) {
            if DATASTORE_CLIENTS.contains(&dep.name.as_str()) && !dep.optional {
                violations.push(format!("{name} names {}", dep.name));
            }
            for feature in dep
                .features
                .iter()
                .filter(|feature| storing(workspace, &dep.name, feature))
            {
                violations.push(format!("{name} turns on {}'s {feature} feature", dep.name));
            }
        }
        for (feature, on) in &member.features {
            let forwarded = on.iter().filter_map(|item| item.split_once('/'));
            for (target, enabled) in forwarded {
                if storing(workspace, target.trim_end_matches('?'), enabled) {
                    violations.push(format!(
                        "{name}'s feature {feature} turns on {target}/{enabled}"
                    ));
                }
            }
        }
    }
    violations
}

/// Whether `crate_name`'s feature `feature` turns a datastore client on.
fn storing(workspace: &Workspace, crate_name: &str, feature: &str) -> bool {
    workspace
        .members
        .get(crate_name)
        .and_then(|member| member.features.get(feature))
        .is_some_and(|on| on.iter().any(|item| names_client(item)))
}

fn names_client(item: &str) -> bool {
    let item = item.strip_prefix("dep:").unwrap_or(item);
    let item = item.split_once('/').map_or(item, |(head, _)| head);
    DATASTORE_CLIENTS.contains(&item.trim_end_matches('?'))
}

/// Every member reachable from `root` over normal and build edges, `root` too.
fn reach(workspace: &Workspace, root: &str) -> BTreeSet<String> {
    let mut seen = BTreeSet::from([root.to_owned()]);
    let mut queue = VecDeque::from([root.to_owned()]);
    while let Some(at) = queue.pop_front() {
        for next in shipped(workspace, &at) {
            if seen.insert(next.name.clone()) {
                queue.push_back(next.name.clone());
            }
        }
    }
    seen
}

/// Every guest crate that `agentsfleet_runner` links
/// when built with no feature of its own, as the release candidate builds it
/// (`--no-default-features`), each named with the first path that reaches it.
pub(crate) fn release_runner_guests(workspace: &Workspace) -> Vec<String> {
    release_reach(workspace, RUNNER_BINARY)
        .into_iter()
        .filter(|(name, _path)| {
            workspace
                .members
                .get(name)
                .and_then(|member| Layer::of(&member.dir))
                == Some(Layer::Guest)
        })
        .map(|(name, path)| {
            format!(
                "{RUNNER_BINARY}'s release build reaches {name}: {}",
                path.join(" → ")
            )
        })
        .collect()
}

/// Every member `root` links over normal and build edges when built with no
/// feature of its own, with the first path that reaches it. Features resolve
/// as cargo resolves them: an optional dependency counts once a feature that
/// is on enables it, and an edge turns on the features it names and, unless
/// it says otherwise, its target's `default`.
fn release_reach(workspace: &Workspace, root: &str) -> BTreeMap<String, Vec<String>> {
    let mut enabled: BTreeMap<String, BTreeSet<String>> =
        BTreeMap::from([(root.to_owned(), BTreeSet::new())]);
    let mut paths = BTreeMap::from([(root.to_owned(), vec![root.to_owned()])]);
    let mut changed = true;
    while changed {
        changed = false;
        for (name, features) in enabled.clone() {
            let Some(member) = workspace.members.get(&name) else {
                continue;
            };
            let (optional_on, forwarded) = expand(member, &features);
            let linked = member.deps.iter().filter(|dep| {
                dep.kind != Kind::Dev
                    && workspace.members.contains_key(&dep.name)
                    && (!dep.optional || optional_on.contains(&dep.name))
            });
            for dep in linked {
                let mut wanted: BTreeSet<String> = dep.features.iter().cloned().collect();
                let has_default = workspace
                    .members
                    .get(&dep.name)
                    .is_some_and(|target| target.features.contains_key("default"));
                if dep.default_features && has_default {
                    wanted.insert("default".to_owned());
                }
                wanted.extend(
                    forwarded
                        .iter()
                        .filter(|(target, _feature)| *target == dep.name)
                        .map(|(_target, feature)| feature.clone()),
                );
                let on = enabled.entry(dep.name.clone()).or_default();
                let before = on.len();
                on.extend(wanted);
                if !paths.contains_key(&dep.name) {
                    let mut path = paths.get(&name).cloned().unwrap_or_default();
                    path.push(dep.name.clone());
                    paths.insert(dep.name.clone(), path);
                    changed = true;
                }
                changed |= on.len() != before;
            }
        }
    }
    paths
}

/// The optional dependencies `features` turn on in `member`, and the
/// features they forward to its dependencies, following a feature that names
/// another. A name no feature declares is an optional dependency's implicit
/// feature.
fn expand(
    member: &Member,
    features: &BTreeSet<String>,
) -> (BTreeSet<String>, Vec<(String, String)>) {
    let mut seen = BTreeSet::new();
    let mut queue: Vec<String> = features.iter().cloned().collect();
    let mut optional_on = BTreeSet::new();
    let mut forwarded = Vec::new();
    while let Some(feature) = queue.pop() {
        if !seen.insert(feature.clone()) {
            continue;
        }
        let Some(items) = member.features.get(&feature) else {
            optional_on.insert(feature);
            continue;
        };
        for item in items {
            if let Some(dep) = item.strip_prefix("dep:") {
                optional_on.insert(dep.to_owned());
            } else if let Some((dep, on)) = item.split_once('/') {
                // `dep?/feature` forwards only to a dependency already on.
                if let Some(weak) = dep.strip_suffix('?') {
                    forwarded.push((weak.to_owned(), on.to_owned()));
                } else {
                    optional_on.insert(dep.to_owned());
                    forwarded.push((dep.to_owned(), on.to_owned()));
                }
            } else {
                queue.push(item.clone());
            }
        }
    }
    (optional_on, forwarded)
}

/// Each `cargo build` line of a release candidate recipe that builds with the
/// package's default features: a release binary links only what its
/// manifest names unconditionally.
pub(crate) fn defaulted_builds(recipe: &str) -> Vec<String> {
    recipe
        .lines()
        .filter(|line| line.contains("cargo build") && !line.contains("--no-default-features"))
        .map(|line| line.trim().to_owned())
        .collect()
}
