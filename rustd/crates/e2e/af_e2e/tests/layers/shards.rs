//! The test shards in `make/`, read as the folder globs they are declared
//! with, against the workspace's member folders.

use std::collections::{BTreeMap, BTreeSet};

use crate::workspace::{Layer, Workspace, read, rustd};

/// A lane's shards: each name and the folder globs it selects.
pub(crate) type Shards = BTreeMap<String, Vec<String>>;

/// The `<prefix><NAME>_DIRS := …` lines of `text`, by lowercased name.
pub(crate) fn declared(text: &str, prefix: &str) -> Shards {
    let mut shards = Shards::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix(prefix) else {
            continue;
        };
        let Some((name, globs)) = rest.split_once("_DIRS := ") else {
            continue;
        };
        let globs = globs.split_whitespace().map(str::to_owned).collect();
        shards.insert(name.to_lowercase().replace('_', "-"), globs);
    }
    shards
}

/// The `<prefix><NAME>_EXCEPT := …` lines of `text`, by lowercased name: the
/// folder globs a shard hands to another shard though its own globs reach
/// them. A `$(<prefix><OTHER>_DIRS)` word stands for that shard's globs.
pub(crate) fn handed_over(text: &str, prefix: &str) -> Shards {
    let declared = declared(text, prefix);
    let mut shards = Shards::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix(prefix) else {
            continue;
        };
        let Some((name, words)) = rest.split_once("_EXCEPT := ") else {
            continue;
        };
        let globs = words
            .split_whitespace()
            .flat_map(|word| {
                let other = word
                    .strip_prefix("$(")
                    .and_then(|word| word.strip_prefix(prefix))
                    .and_then(|word| word.strip_suffix("_DIRS)"))
                    .map(|other| other.to_lowercase().replace('_', "-"));
                other
                    .and_then(|other| declared.get(&other))
                    .map_or_else(|| vec![word.to_owned()], Clone::clone)
            })
            .collect();
        shards.insert(name.to_lowercase().replace('_', "-"), globs);
    }
    shards
}

/// The words after `<name> := ` in `text`.
pub(crate) fn words(text: &str, name: &str) -> Vec<String> {
    let assignment = format!("{name} := ");
    text.lines()
        .find_map(|line| line.strip_prefix(&assignment))
        .map_or_else(Vec::new, |value| {
            value.split_whitespace().map(str::to_owned).collect()
        })
}

/// The shard names a lane runs for `groups`: each group's own name, or the
/// parts its `<prefix><NAME>_PARTS := …` line splits it into by test name.
pub(crate) fn runs(text: &str, prefix: &str, groups: &Shards) -> BTreeSet<String> {
    groups
        .keys()
        .flat_map(|name| {
            let line = format!("{prefix}{}_PARTS", name.to_uppercase().replace('-', "_"));
            let parts = words(text, &line);
            if parts.is_empty() {
                vec![name.clone()]
            } else {
                parts
            }
        })
        .collect()
}

/// The text of `make/<file>`.
pub(crate) fn make_file(file: &str) -> String {
    let repository = rustd()
        .parent()
        .map_or_else(std::path::PathBuf::new, std::path::Path::to_path_buf);
    read(&repository.join("make").join(file))
}

/// Whether the folder glob `glob` selects the member folder `dir`: each
/// segment matches whole, `*` matches any, and `x*` matches a prefix.
fn selects(glob: &str, dir: &str) -> bool {
    let globs: Vec<&str> = glob.split('/').collect();
    let dirs: Vec<&str> = dir.split('/').collect();
    globs.len() == dirs.len()
        && globs.iter().zip(&dirs).all(|(glob, dir)| {
            glob.strip_suffix('*')
                .map_or_else(|| glob == dir, |prefix| dir.starts_with(prefix))
        })
}

/// Every member that no shard, or more than one, selects, and every glob
/// that names one crate's folder rather than a layer group: `crates/<layer>/`
/// followed by `*`, a prefix and `*`, or `main`, or the standalone harness.
/// A shard does not select a member its `handed_over` globs reach.
pub(crate) fn coverage(
    workspace: &Workspace,
    shards: &Shards,
    handed_over: &Shards,
) -> Vec<String> {
    let mut violations = Vec::new();
    for member in workspace.members.values() {
        let owners: Vec<&str> = shards
            .iter()
            .filter(|(name, globs)| {
                globs.iter().any(|glob| selects(glob, &member.dir))
                    && !handed_over
                        .get(*name)
                        .is_some_and(|given| given.iter().any(|glob| selects(glob, &member.dir)))
            })
            .map(|(name, _)| name.as_str())
            .collect();
        if owners.len() != 1 {
            violations.push(format!(
                "{} ({}) is in shards {owners:?}",
                member.name, member.dir
            ));
        }
    }
    for (name, globs) in shards {
        for glob in globs {
            if !is_group(glob) {
                violations.push(format!("shard {name} names {glob}, not a layer group"));
            }
        }
    }
    violations
}

fn is_group(glob: &str) -> bool {
    if Layer::of(glob) == Some(Layer::Standalone) {
        return true;
    }
    let parts: Vec<&str> = glob.split('/').collect();
    let [_, _, folder] = parts.as_slice() else {
        return false;
    };
    Layer::of(glob).is_some() && (folder.ends_with('*') || *folder == "main")
}
