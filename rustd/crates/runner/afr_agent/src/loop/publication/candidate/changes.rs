//! What Git answers, read without a sandbox: a list of changed files, and the
//! contents of the ones that stay. Every row is read whole or the answer is
//! refused, so a cut answer never becomes a smaller change.

use std::collections::BTreeSet;

use af_wire::durable_task::DurableTaskFileChange;
use garde::Validate as _;

use crate::harness::publication::refusal::Refusal;

/// What ends each field of a `-z` answer.
const NUL: u8 = 0;
/// The file that sets submodules up, whatever its case and folder.
const SUBMODULE_SETTINGS: &str = ".gitmodules";

/// What a path is on one side of a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Absent,
    File,
    Executable,
    Link,
    Submodule,
}

impl Kind {
    fn of(mode: &str) -> Option<Self> {
        Some(match mode {
            "000000" => Self::Absent,
            "100644" => Self::File,
            "100755" => Self::Executable,
            "120000" => Self::Link,
            "160000" => Self::Submodule,
            _unknown => return None,
        })
    }
}

/// One changed path: what it was, what it is, and the object it now holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Change {
    pub(super) before: Kind,
    pub(super) after: Kind,
    /// Its new contents' identifier; all zeros when it is gone.
    pub(super) object: String,
    pub(super) path: String,
}

/// The rows of a `--raw -z` comparison: `:before after old new status`, then
/// the path.
pub(super) fn changes(answer: &[u8]) -> Result<Vec<Change>, Refusal> {
    fields(answer)?
        .chunks(2)
        .map(|row| {
            let [about, path] = row else {
                return Err(Refusal::Incomplete);
            };
            change(about, path)
        })
        .collect()
}

fn change(about: &[u8], path: &[u8]) -> Result<Change, Refusal> {
    let about = std::str::from_utf8(about)
        .ok()
        .and_then(|about| about.strip_prefix(':'))
        .ok_or(Refusal::Incomplete)?;
    let mut words = about.split(' ');
    let (before, after) = (
        words.next().and_then(Kind::of),
        words.next().and_then(Kind::of),
    );
    let object = words.nth(1);
    match (before, after, object) {
        (Some(before), Some(after), Some(object)) => Ok(Change {
            before,
            after,
            object: object.to_owned(),
            path: text(path)?,
        }),
        _cut => Err(Refusal::Incomplete),
    }
}

/// Refuses what the fleet staged when any of it is a submodule, now or in the
/// base's `submodules`.
pub(super) fn without_submodules(
    staged: &[Change],
    submodules: &BTreeSet<String>,
) -> Result<(), Refusal> {
    let moved = staged.iter().find(|change| {
        change.before == Kind::Submodule
            || change.after == Kind::Submodule
            || submodules.contains(&change.path)
    });
    moved.map_or(Ok(()), |change| {
        Err(Refusal::Submodule(change.path.clone()))
    })
}

/// The submodules among the rows of an `ls-tree -z`: `mode type object`, a
/// tab, then the path.
pub(super) fn submodules(answer: &[u8]) -> Result<BTreeSet<String>, Refusal> {
    let mut found = BTreeSet::new();
    for row in fields(answer)? {
        let tab = row
            .iter()
            .position(|byte| *byte == b'\t')
            .ok_or(Refusal::Incomplete)?;
        let (about, path) = row.split_at(tab);
        if about.starts_with(b"160000 ") {
            found.insert(text(path.get(1..).unwrap_or_default())?);
        }
    }
    Ok(found)
}

/// The paths of a `--name-only -z` answer.
pub(super) fn paths(answer: &[u8]) -> Result<BTreeSet<String>, Refusal> {
    fields(answer)?.into_iter().map(text).collect()
}

/// The NUL-ended fields of `answer`; one whose last field has no end was cut.
fn fields(answer: &[u8]) -> Result<Vec<&[u8]>, Refusal> {
    let Some(whole) = answer.strip_suffix(&[NUL]) else {
        return if answer.is_empty() {
            Ok(Vec::new())
        } else {
            Err(Refusal::Incomplete)
        };
    };
    Ok(whole.split(|byte| *byte == NUL).collect())
}

fn text(path: &[u8]) -> Result<String, Refusal> {
    String::from_utf8(path.to_vec())
        .map_err(|_not_text| Refusal::Name(String::from_utf8_lossy(path).into_owned()))
}

/// Refuses the first change a publication cannot carry: anything but an
/// ordinary file added, changed or deleted.
pub(super) fn publishable(changes: &[Change]) -> Result<(), Refusal> {
    for change in changes {
        ordinary(change)?;
        let named = DurableTaskFileChange {
            path: change.path.clone(),
            contents: None,
        };
        if named.validate().is_err() {
            return Err(Refusal::Name(change.path.clone()));
        }
    }
    let touched: BTreeSet<&str> = changes.iter().map(|change| change.path.as_str()).collect();
    for path in &touched {
        let mut inside = *path;
        while let Some((folder, _name)) = inside.rsplit_once('/') {
            if touched.contains(folder) {
                return Err(Refusal::FileAndFolder(folder.to_owned()));
            }
            inside = folder;
        }
    }
    Ok(())
}

fn ordinary(change: &Change) -> Result<(), Refusal> {
    let is = |kind| change.before == kind || change.after == kind;
    let path = || change.path.clone();
    if is(Kind::Submodule) {
        return Err(Refusal::Submodule(path()));
    }
    let sets_up_submodules = change
        .path
        .split('/')
        .any(|part| part.eq_ignore_ascii_case(SUBMODULE_SETTINGS));
    if sets_up_submodules {
        return Err(Refusal::SubmoduleSettings(path()));
    }
    if is(Kind::Link) {
        return Err(Refusal::Link(path()));
    }
    if is(Kind::Executable) {
        return Err(Refusal::Executable(path()));
    }
    Ok(())
}

/// The sizes a `cat-file --batch-check` answered for `objects`, in their order:
/// `object blob size` on a line for each.
pub(super) fn sizes(answer: &[u8], objects: &[&str]) -> Result<Vec<usize>, Refusal> {
    let answer = std::str::from_utf8(answer).map_err(|_not_text| Refusal::Incomplete)?;
    let sizes: Option<Vec<usize>> = answer
        .lines()
        .zip(objects)
        .map(|(line, object)| blob(line, object))
        .collect();
    sizes
        .filter(|sizes| sizes.len() == objects.len() && answer.lines().count() == objects.len())
        .ok_or(Refusal::Incomplete)
}

/// The size `about` gives for the blob `object`.
fn blob(about: &str, object: &str) -> Option<usize> {
    about
        .strip_prefix(object)?
        .strip_prefix(" blob ")?
        .parse()
        .ok()
}

/// The contents a `cat-file --batch` answered for `objects`, in their order:
/// `object blob size`, a line end, the bytes and a line end, for each.
pub(super) fn contents<'a>(answer: &'a [u8], objects: &[&str]) -> Result<Vec<&'a [u8]>, Refusal> {
    let mut rest = answer;
    let mut found = Vec::with_capacity(objects.len());
    for object in objects {
        let end = rest
            .iter()
            .position(|byte| *byte == b'\n')
            .ok_or(Refusal::Incomplete)?;
        let (about, body) = rest.split_at(end);
        let bytes = std::str::from_utf8(about)
            .ok()
            .and_then(|about| blob(about, object))
            .ok_or(Refusal::Incomplete)?;
        let body = body.get(1..).unwrap_or_default();
        let (content, after) = body.split_at_checked(bytes).ok_or(Refusal::Incomplete)?;
        rest = after.strip_prefix(b"\n").ok_or(Refusal::Incomplete)?;
        found.push(content);
    }
    if rest.is_empty() {
        Ok(found)
    } else {
        Err(Refusal::Incomplete)
    }
}

#[cfg(test)]
#[path = "changes_tests.rs"]
mod tests;
