//! Whole-manifest link containment shared by checkpoint publishers and restorers.

use std::collections::{BTreeMap, VecDeque};

/// Follow links in filesystem order after individual paths and targets were validated.
///
/// # Errors
/// Refuses absolute, empty, NUL-bearing or duplicate links, root escapes,
/// cycles, and bounded-expansion failures across link chains.
pub fn checkpoint_links<'a>(links: impl Iterator<Item = (&'a str, &'a str)>) -> garde::Result {
    let mut map = BTreeMap::new();
    for (path, target) in links {
        if !is_canonical_link_path(path) {
            return Err(garde::Error::new(
                "checkpoint link path must be a canonical relative NUL-free path",
            ));
        }
        if target.is_empty() || target.starts_with('/') || target.contains('\0') {
            return Err(garde::Error::new(
                "checkpoint link target must be a relative NUL-free path",
            ));
        }
        if map.insert(path, target).is_some() {
            return Err(garde::Error::new("duplicate checkpoint link path"));
        }
    }
    for &path in map.keys() {
        for (slash, _) in path.match_indices('/') {
            if let Some(prefix) = path.get(..slash)
                && map.contains_key(prefix)
            {
                return Err(garde::Error::new(
                    "checkpoint link path traverses another link",
                ));
            }
        }
    }
    for (&path, &target) in &map {
        resolve(path, target, &map)?;
    }
    Ok(())
}

fn is_canonical_link_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\0')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

fn resolve<'a>(
    path: &'a str,
    target: &'a str,
    links: &BTreeMap<&'a str, &'a str>,
) -> garde::Result {
    let mut resolved = String::new();
    let mut cuts = Vec::new();
    if let Some((parent, _)) = path.rsplit_once('/') {
        for part in parent.split('/') {
            cuts.push(resolved.len());
            if !resolved.is_empty() {
                resolved.push('/');
            }
            resolved.push_str(part);
        }
    }
    let mut pending: VecDeque<_> = target.split('/').collect();
    let mut followed = 0;
    let mut components = 0;
    while let Some(part) = pending.pop_front() {
        components += 1;
        if components > 8192 {
            return Err(garde::Error::new(
                "checkpoint link resolution exceeds its bound",
            ));
        }
        match part {
            "" | "." => {}
            ".." => {
                let Some(previous) = cuts.pop() else {
                    return Err(garde::Error::new(
                        "checkpoint link chain escapes its workspace",
                    ));
                };
                resolved.truncate(previous);
            }
            part => {
                cuts.push(resolved.len());
                if !resolved.is_empty() {
                    resolved.push('/');
                }
                resolved.push_str(part);
                if let Some(&next_target) = links.get(resolved.as_str()) {
                    followed += 1;
                    if followed > 40 {
                        return Err(garde::Error::new(
                            "checkpoint link chain is cyclic or too deep",
                        ));
                    }
                    if let Some(previous) = cuts.pop() {
                        resolved.truncate(previous);
                    }
                    for segment in next_target.rsplit('/') {
                        pending.push_front(segment);
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::checkpoint_links;

    #[test]
    fn admits_contained_relative_and_chained_links() {
        let links = [
            ("a/b", "../c/file.txt"),
            ("c/link", "./nested/target"),
            ("c/nested/target", "../../ok.txt"),
        ];
        assert_eq!(checkpoint_links(links.into_iter()), Ok(()));
    }

    #[test]
    fn refuses_absolute_empty_nul_non_canonical_and_duplicate_links() {
        for bad in [
            vec![("a", "/etc/passwd")],
            vec![("/etc/a", "b")],
            vec![("", "b")],
            vec![("a", "")],
            vec![("a\0b", "c")],
            vec![("a", "b\0c")],
            vec![("a", "b"), ("a", "c")],
            vec![("../escape", "b")],
            vec![("a/../b", "c")],
            vec![("./a", "b")],
            vec![("a//b", "c")],
            vec![("a/", "b")],
        ] {
            assert!(checkpoint_links(bad.iter().copied()).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn refuses_root_escape_direct_and_through_chains_and_ancestors() {
        assert!(checkpoint_links([("a", "../outside")].into_iter()).is_err());
        assert!(checkpoint_links([("sub/a", "../../outside")].into_iter()).is_err());
        assert!(checkpoint_links([("sub/a", "../b"), ("b", "../outside")].into_iter()).is_err());
        assert!(
            checkpoint_links([("a/b/dir", "../.."), ("a/b/dir/link", "../outside")].into_iter())
                .is_err()
        );
    }

    #[test]
    fn refuses_cycles_and_excessive_expansion() {
        assert!(checkpoint_links([("a", "b"), ("b", "a")].into_iter()).is_err());
        let deep = format!("{}x", "./".repeat(8200));
        assert!(checkpoint_links([("a", deep.as_str())].into_iter()).is_err());
    }
}
