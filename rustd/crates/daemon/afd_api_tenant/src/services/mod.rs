//! What a tenant handler acts through: [`TenantPlane`], and the seams only
//! this plane reaches.
//!
//! The seams another plane also reaches live in [`afd_http::services`]; the
//! private import below lets a handler name them beside these as
//! `crate::services::…`.

mod access;
mod billing;
mod catalogue;
mod github;
mod mail;
mod memory;
mod model_entry;
mod onboarding;
mod plane;
mod provider;
mod team;
mod tenant;
mod vault;

pub use self::access::{FleetAccess, FleetAccessStore, FleetRepositories};
pub use self::billing::TenantBilling;
pub use self::catalogue::ModelCatalogue;
pub use self::github::{
    GithubBranchesPage, GithubDirectory, GithubDiscoveryError, GithubRepositoriesPage,
    GithubRepository,
};
pub use self::mail::InviteMail;
pub use self::memory::FleetMemories;
pub use self::model_entry::TenantModelEntries;
pub use self::onboarding::WorkspaceOnboarding;
pub use self::plane::{CliOAuthConfig, McpConfig, TenantPlane};
pub use self::provider::TenantProviders;
pub use self::team::TenantTeam;
pub use self::tenant::{TenantKeys, TenantWorkspaces};
pub use self::vault::WorkspaceSecrets;

pub(crate) use afd_http::services::{
    FleetSchedules, FleetSteering, WebhookDelivery, WorkspaceApprovals, WorkspaceConnectors,
    WorkspaceFleets, WorkspaceOwnership, WorkspaceTurns,
};
