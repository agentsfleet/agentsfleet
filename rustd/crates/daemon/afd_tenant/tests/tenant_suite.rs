//! Every `afd_tenant` test file, in one test binary.
//!
//! # Why a SHARED database is not a reason to skip this crate
//!
//! `afd_fleet` broke when aggregation made its suites concurrent, so the audit
//! since has asked what a crate's suites share. The first reading of that audit
//! treated `TestDatabase::shared` as disqualifying and left this crate alone.
//! That was too blunt. `support/apikey_lane.rs` says what the design actually
//! is: the database is shared BECAUSE "two suites running in parallel address
//! the same tables", and "each mints its own tenant, and every read here is
//! scoped by it". Parallel suites are the case it was written for.
//!
//! What broke `afd_fleet` was not sharing. It was sharing plus an assertion over
//! GLOBAL state — a row count held still across a paginated walk. There is no
//! such assertion here: no `total()`, no `COUNT(`, no bare-length check over a
//! shared table. Sharing with scoped reads survives concurrency; sharing with a
//! global assertion does not.
//!
//! # Three helpers that were all called `support`
//!
//! Each suite declared its own helper under the name `support`, and they were
//! three DIFFERENT files — `apikey_lane`, `session_harness`, `onboarding_lane`.
//! One binary means one namespace, so each is declared here under the name of
//! the file it actually is. That is the only edit the suites needed.

// The helpers carry no lint attributes of their own: each inherited them from
// whichever suite declared it, back when that suite WAS a crate root. Declared
// at this root, the allowance travels with the declaration -- scoped to the
// helper rather than blanketed over the suites, which would hand them
// permissions their own headers deliberately withhold.
#[path = "support/access_lane.rs"]
#[allow(
    clippy::expect_used,
    reason = "test support: an unmet precondition should fail the test loudly"
)]
mod access_lane;
#[path = "support/onboarding_lane.rs"]
#[allow(
    clippy::expect_used,
    clippy::panic,
    reason = "test support: an unmet precondition should fail the test loudly"
)]
mod onboarding_lane;
#[path = "support/team_lane.rs"]
mod team_lane;

#[path = "test_integration_identity.rs"]
mod test_integration_identity;
#[path = "test_integration_invite_resolved_once.rs"]
mod test_integration_invite_resolved_once;
#[path = "test_integration_model_catalogue.rs"]
mod test_integration_model_catalogue;
#[path = "test_integration_onboarding.rs"]
mod test_integration_onboarding;
#[path = "test_integration_postgres_api_keys.rs"]
mod test_integration_postgres_api_keys;
#[path = "test_integration_signup.rs"]
mod test_integration_signup;
#[path = "test_integration_team.rs"]
mod test_integration_team;
#[path = "test_integration_team_email.rs"]
mod test_integration_team_email;
#[path = "test_integration_team_invites.rs"]
mod test_integration_team_invites;
#[path = "test_integration_team_members.rs"]
mod test_integration_team_members;
#[path = "test_integration_team_privacy.rs"]
mod test_integration_team_privacy;
#[path = "test_integration_team_races.rs"]
mod test_integration_team_races;
#[path = "test_integration_workspace_access_plan.rs"]
mod test_integration_workspace_access_plan;
#[path = "test_integration_workspace_credentials.rs"]
mod test_integration_workspace_credentials;
#[path = "test_integration_workspace_directory.rs"]
mod test_integration_workspace_directory;
#[path = "test_integration_workspace_membership.rs"]
mod test_integration_workspace_membership;
#[path = "test_integration_workspace_ownership.rs"]
mod test_integration_workspace_ownership;
