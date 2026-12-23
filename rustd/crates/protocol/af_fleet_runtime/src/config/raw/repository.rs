//! Repository access mode shared by checkout configuration and run policies.

use serde::{Deserialize, Serialize};

/// How far a run's repository credentials reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Access {
    /// Read repository contents and history.
    Read,
    /// Everything `read` allows, plus draft pull requests and native task publication.
    Write,
}
