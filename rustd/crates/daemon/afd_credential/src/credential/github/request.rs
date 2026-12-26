//! What a GitHub App mint asks GitHub for: full installation reach for normal
//! runs, or a read-only projection of the installation's permissions for
//! read-only runs.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{GithubAccess, Permission, WORKFLOWS};

/// GitHub App permissions that only exist at `write` and return `422` if asked
/// for at `read` (reading workflow files uses `contents: read`).
const WRITE_ONLY_PERMISSIONS: [&str; 1] = [WORKFLOWS];

/// The permissions an installation holds, read before requesting a token.
#[derive(Debug, Deserialize)]
pub struct Installed {
    #[serde(default)]
    permissions: BTreeMap<String, Permission>,
}

impl Installed {
    /// The installation's authorized permission map.
    #[must_use]
    pub const fn permissions(&self) -> &BTreeMap<String, Permission> {
        &self.permissions
    }
}

/// Request body posted to `POST /app/installations/{installation_id}/access_tokens`.
///
/// - For [`GithubAccess::Full`], `permissions` is omitted (`{}`), granting the
///   full authorized scope of the workspace's installation across every
///   installed repository.
/// - For [`GithubAccess::ReadOnly`], every readable permission held by the
///   installation is requested explicitly at `read`.
#[derive(Debug, Serialize)]
pub struct TokenRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    permissions: Option<BTreeMap<String, Permission>>,
}

impl TokenRequest {
    /// Builds the GitHub token request body for `access` under `installed`.
    #[must_use]
    pub fn for_access(access: GithubAccess, installed: &Installed) -> Self {
        match access {
            GithubAccess::Full => Self { permissions: None },
            GithubAccess::ReadOnly => {
                let permissions = installed
                    .permissions
                    .iter()
                    .filter(|(name, level)| {
                        **level != Permission::Unknown
                            && !WRITE_ONLY_PERMISSIONS.contains(&name.as_str())
                    })
                    .map(|(name, _)| (name.clone(), Permission::Read))
                    .collect();
                Self {
                    permissions: Some(permissions),
                }
            }
        }
    }

    /// The explicitly requested permissions map, when narrowed to read-only.
    #[must_use]
    pub const fn permissions(&self) -> Option<&BTreeMap<String, Permission>> {
        self.permissions.as_ref()
    }
}
