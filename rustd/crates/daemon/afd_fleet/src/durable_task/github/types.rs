//! The persisted native target contains no credential.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::durable_task) struct BoundPr {
    pub repository: String,
    pub repository_id: u64,
    pub installation_id: u64,
    pub number: u32,
    pub branch: String,
    pub base: String,
    pub head: String,
    pub tree: String,
    pub url: String,
}

/// Single-pass decoded durable-task target (`M265_002` NEW-10): avoids building a
/// `serde_json::Value` tree before dispatching between `api_only` and a bound PR.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "RawStoredTarget")]
pub(in crate::durable_task) enum StoredTarget {
    ApiOnly,
    ExistingPr(BoundPr),
}

#[derive(Deserialize)]
struct RawStoredTarget {
    kind: Option<String>,
    repository: Option<String>,
    repository_id: Option<u64>,
    installation_id: Option<u64>,
    number: Option<u32>,
    branch: Option<String>,
    base: Option<String>,
    head: Option<String>,
    tree: Option<String>,
    url: Option<String>,
}

impl TryFrom<RawStoredTarget> for StoredTarget {
    type Error = &'static str;

    fn try_from(raw: RawStoredTarget) -> Result<Self, Self::Error> {
        match raw.kind.as_deref() {
            Some("api_only") => Ok(Self::ApiOnly),
            None | Some("existing_pr") => Ok(Self::ExistingPr(BoundPr {
                repository: raw.repository.ok_or("missing target field: repository")?,
                repository_id: raw
                    .repository_id
                    .ok_or("missing target field: repository_id")?,
                installation_id: raw
                    .installation_id
                    .ok_or("missing target field: installation_id")?,
                number: raw.number.ok_or("missing target field: number")?,
                branch: raw.branch.ok_or("missing target field: branch")?,
                base: raw.base.ok_or("missing target field: base")?,
                head: raw.head.ok_or("missing target field: head")?,
                tree: raw.tree.ok_or("missing target field: tree")?,
                url: raw.url.ok_or("missing target field: url")?,
            })),
            Some(_) => Err("unknown durable task target kind"),
        }
    }
}

#[derive(Deserialize)]
pub(super) struct Object {
    pub sha: String,
}

#[derive(Deserialize)]
pub(super) struct Commit {
    pub sha: String,
    pub tree: Object,
}
