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

#[derive(Deserialize)]
pub(super) struct Object {
    pub sha: String,
}

#[derive(Deserialize)]
pub(super) struct Commit {
    pub sha: String,
    pub tree: Object,
}
