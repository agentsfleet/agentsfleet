//! Authorized GitHub App repository and branch discovery seam.

use af_core::id::Uuid7;

/// One GitHub repository visible to the organization's connected GitHub App installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubRepository {
    /// Qualified repository path (`owner/name`).
    pub full_name: String,
    /// Default branch reported by GitHub (for example `main`).
    pub default_branch: String,
    /// Whether the repository is private.
    pub private: bool,
}

/// One page of authorized GitHub repositories for an organization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubRepositoriesPage {
    /// Whether GitHub is connected for the organization.
    pub connected: bool,
    /// Repositories visible to the installation.
    pub items: Vec<GithubRepository>,
    /// Next pagination cursor when more pages exist.
    pub next_cursor: Option<String>,
}

/// One page of branches for an authorized GitHub repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubBranchesPage {
    /// Repository default branch reported by GitHub, when available.
    pub default_branch: Option<String>,
    /// Branch names.
    pub items: Vec<String>,
    /// Next pagination cursor when more pages exist.
    pub next_cursor: Option<String>,
}

/// Failure modes for GitHub App repository and branch discovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GithubDiscoveryError {
    /// The organization has no connected GitHub App installation.
    NotConnected,
    /// One or more requested repositories are not authorized by the installation.
    UnauthorizedRepository(String),
    /// The stored GitHub installation must be reconnected.
    ReconnectRequired,
    /// GitHub or the credential store could not answer.
    Unavailable(String),
}

/// Organization-scoped GitHub App repository and branch discovery.
pub trait GithubDirectory: Send + Sync + std::fmt::Debug + 'static {
    /// Lists authorized GitHub repositories for `tenant`, with optional search query and cursor.
    fn list_repositories(
        &self,
        tenant: &Uuid7,
        cursor: Option<&str>,
        query: Option<&str>,
    ) -> impl Future<Output = Result<GithubRepositoriesPage, GithubDiscoveryError>> + Send;

    /// Lists branches for `owner/name` under `tenant`'s GitHub App installation.
    fn list_branches(
        &self,
        tenant: &Uuid7,
        owner: &str,
        name: &str,
        cursor: Option<&str>,
    ) -> impl Future<Output = Result<GithubBranchesPage, GithubDiscoveryError>> + Send;

    /// Verifies that every `owner/name` in `repositories` is authorized under `tenant`'s
    /// connected GitHub App installation.
    fn verify_repositories(
        &self,
        tenant: &Uuid7,
        repositories: &[String],
    ) -> impl Future<Output = Result<(), GithubDiscoveryError>> + Send;
}
