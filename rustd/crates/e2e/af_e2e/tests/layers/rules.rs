//! The layer rule over a [`Workspace`]: each check answers one line per
//! violation, naming the crates and folders, so an empty answer is the pass.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::workspace::{Dep, Kind, Layer, Workspace};

/// The runner binary's package, whose graph must name no datastore client.
pub(crate) const RUNNER_BINARY: &str = "agentsfleet_runner";

/// What every sandbox engine crate's name starts with; the seam they meet,
/// `afr_engine`, does not.
pub(crate) const ENGINE_PREFIX: &str = "afr_engine_";

/// The crates that may name an engine: the runner binary, which builds the
/// one its operator chose, and the e2e crate, which drives each.
const ENGINE_NAMERS: [&str; 2] = [RUNNER_BINARY, "af_e2e"];

/// Every workspace edge that points to a higher layer, crosses between
/// `runner/` and `daemon/`, leads into `e2e/`, touches the standalone harness
/// the wrong way, or crosses into or out of `guest/` where it may not, in any
/// table.
pub(crate) fn layer_edges(workspace: &Workspace) -> Vec<String> {
    let mut violations = Vec::new();
    for member in workspace.members.values() {
        let Some(from) = Layer::of(&member.dir) else {
            continue;
        };
        for dep in &member.deps {
            let Some(target) = workspace.members.get(&dep.name) else {
                continue;
            };
            let Some(to) = Layer::of(&target.dir) else {
                continue;
            };
            let why = if from == Layer::Guest || to == Layer::Guest {
                guest_refusal(dep, from, to)
            } else {
                refusal(from, to)
            };
            if let Some(why) = why {
                violations.push(format!(
                    "{} ({}) {:?} → {} ({}): {why}",
                    member.name, member.dir, dep.kind, target.name, target.dir
                ));
            }
        }
    }
    violations
}

/// Why an edge into or out of `guest/` is refused, if it is: `guest/` links
/// only `foundation/`, `protocol/` and its own layer (Indy, Nov 27, 2026),
/// `daemon/` never links it, `runner/` links it only in a dev table, and
/// every other layer as the general rule says.
fn guest_refusal(dep: &Dep, from: Layer, to: Layer) -> Option<&'static str> {
    match (from, to) {
        (Layer::Guest, Layer::Foundation | Layer::Protocol | Layer::Guest) => None,
        (Layer::Guest, _) => Some("guest/ depends only on foundation/ and protocol/"),
        (Layer::Daemon, _) => Some("daemon/ never depends on guest/"),
        (Layer::Runner, _) if dep.kind == Kind::Dev => None,
        (Layer::Runner, _) => Some("runner/ reaches guest/ only in a dev table"),
        _ => refusal(from, to),
    }
}

/// Why an edge from layer `from` to layer `to` is refused, if it is.
fn refusal(from: Layer, to: Layer) -> Option<&'static str> {
    match (from, to) {
        // guffbolt depends on guffbolt-ai; the reverse is a cycle cargo refuses.
        (Layer::Standalone, Layer::Standalone) => None,
        (Layer::Standalone, _) => Some("the standalone harness depends on no layered crate"),
        (_, Layer::Standalone) | (Layer::E2e, _) => None,
        (_, Layer::E2e) => Some("nothing depends on e2e/"),
        (Layer::Runner, Layer::Daemon) | (Layer::Daemon, Layer::Runner) => {
            Some("runner/ and daemon/ never depend on each other")
        }
        _ if rank(to) > rank(from) => Some("a crate depends on its own layer or a lower one"),
        _ => None,
    }
}

const fn rank(layer: Layer) -> u8 {
    match layer {
        Layer::Foundation => 0,
        Layer::Protocol => 1,
        Layer::Harness => 2,
        Layer::Runner | Layer::Guest | Layer::Daemon => 3,
        Layer::E2e | Layer::Standalone => 4,
    }
}

/// Every edge to an engine crate from a crate other than the runner binary and
/// the e2e crate, and every edge from one engine crate to another, in any
/// table: everything else meets an engine through the seam.
pub(crate) fn engine_edges(workspace: &Workspace) -> Vec<String> {
    let mut violations = Vec::new();
    for member in workspace.members.values() {
        let engine = member.name.starts_with(ENGINE_PREFIX);
        let named = member
            .deps
            .iter()
            .filter(|dep| dep.name.starts_with(ENGINE_PREFIX) && dep.name != member.name);
        for dep in named {
            let why = if engine {
                "no engine crate depends on another"
            } else if ENGINE_NAMERS.contains(&member.name.as_str()) {
                continue;
            } else {
                "only agentsfleet_runner and af_e2e name an engine crate"
            };
            violations.push(format!(
                "{} ({}) {:?} → {}: {why}",
                member.name, member.dir, dep.kind, dep.name
            ));
        }
    }
    violations
}

/// Every dev edge `a → b` where `b` reaches `a` back through normal and build
/// edges, named as the cycle `a → b → … → a`.
pub(crate) fn dev_cycles(workspace: &Workspace) -> Vec<String> {
    let mut cycles = Vec::new();
    for member in workspace.members.values() {
        for dep in member.deps.iter().filter(|dep| dep.kind == Kind::Dev) {
            if dep.name == member.name || !workspace.members.contains_key(&dep.name) {
                continue;
            }
            if let Some(path) = shipped_path(workspace, &dep.name, &member.name) {
                cycles.push(format!("{} → {}", member.name, path.join(" → ")));
            }
        }
    }
    cycles
}

/// The crates from `from` to `to` over normal and build edges, both ends
/// included, or none when `to` is out of reach.
fn shipped_path(workspace: &Workspace, from: &str, to: &str) -> Option<Vec<String>> {
    let mut parent: BTreeMap<String, String> = BTreeMap::new();
    let mut queue = VecDeque::from([from.to_owned()]);
    let mut seen = BTreeSet::from([from.to_owned()]);
    while let Some(at) = queue.pop_front() {
        if at == to {
            let mut path = vec![at.clone()];
            let mut step = at;
            while let Some(previous) = parent.get(&step) {
                path.push(previous.clone());
                step = previous.clone();
            }
            path.reverse();
            return Some(path);
        }
        for next in shipped(workspace, &at) {
            if seen.insert(next.name.clone()) {
                parent.insert(next.name.clone(), at.clone());
                queue.push_back(next.name.clone());
            }
        }
    }
    None
}

/// `name`'s normal and build edges to other workspace members.
pub(crate) fn shipped<'w>(workspace: &'w Workspace, name: &str) -> impl Iterator<Item = &'w Dep> {
    workspace
        .members
        .get(name)
        .into_iter()
        .flat_map(|member| member.deps.iter())
        .filter(move |dep| dep.kind != Kind::Dev && workspace.members.contains_key(&dep.name))
}

/// Every member whose folder is not its name, or whose prefix is not its
/// layer's, and every crate outside `crates/` but the standalone harness.
pub(crate) fn folders(workspace: &Workspace) -> Vec<String> {
    let mut violations = Vec::new();
    for member in workspace.members.values() {
        if let Some(why) = misplaced(&member.name, &member.dir) {
            violations.push(format!("{} ({}): {why}", member.name, member.dir));
        }
    }
    violations
}

fn misplaced(name: &str, dir: &str) -> Option<&'static str> {
    let Some(layer) = Layer::of(dir) else {
        return Some("sits in no layer folder under crates/");
    };
    if layer == Layer::Standalone {
        // `Layer::of` already holds `dir` to a standalone folder; the crate is
        // the one that folder names.
        return (name != dir).then_some("only guffbolt and guffbolt-ai sit beside crates/");
    }
    let folder = dir.rsplit('/').next().unwrap_or_default();
    if dir.split('/').count() != 3 {
        return Some("a crate is one folder below its layer");
    }
    if folder == "main" {
        return (!matches!(layer, Layer::Runner | Layer::Guest | Layer::Daemon))
            .then_some("main/ holds the runner's, the guest's or the daemon's binary");
    }
    if folder != name {
        return Some("the folder is not the crate's name");
    }
    let prefix = match layer {
        Layer::Daemon => "afd_",
        Layer::Runner => "afr_",
        Layer::Guest => "afg_",
        _ => "af_",
    };
    let other = ["afd_", "afr_", "afg_"]
        .iter()
        .any(|own| *own != prefix && name.starts_with(own));
    (!name.starts_with(prefix) || other).then_some("the prefix is not the layer's")
}
