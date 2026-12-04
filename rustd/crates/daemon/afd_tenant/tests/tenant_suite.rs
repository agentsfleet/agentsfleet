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
#[path = "support/apikey_lane.rs"]
#[allow(
    clippy::expect_used,
    clippy::panic,
    reason = "test support: an unmet precondition should fail the test loudly"
)]
mod apikey_lane;
#[path = "support/session_harness.rs"]
#[allow(
    clippy::expect_used,
    clippy::panic,
    reason = "test support: an unmet precondition should fail the test loudly"
)]
mod session_harness;
// Carries its own `#![expect]`, carved with the code from the suite that
// declared it, so it needs no allowance here.
#[path = "support/device_flow_lane.rs"]
mod device_flow_lane;
#[path = "support/onboarding_lane.rs"]
#[allow(
    clippy::expect_used,
    clippy::panic,
    reason = "test support: an unmet precondition should fail the test loudly"
)]
mod onboarding_lane;
#[path = "support/team_lane.rs"]
mod team_lane;

#[path = "integration_api_key_paging.rs"]
mod integration_api_key_paging;
#[path = "integration_cli_credential_race.rs"]
mod integration_cli_credential_race;
#[path = "integration_device_flow.rs"]
mod integration_device_flow;
#[path = "integration_device_flow_lifecycle.rs"]
mod integration_device_flow_lifecycle;
#[path = "integration_device_flow_races.rs"]
mod integration_device_flow_races;
#[path = "integration_device_sessions_contention.rs"]
mod integration_device_sessions_contention;
#[path = "integration_identity.rs"]
mod integration_identity;
#[path = "integration_invite_resolved_once.rs"]
mod integration_invite_resolved_once;
#[path = "integration_model_catalogue.rs"]
mod integration_model_catalogue;
#[path = "integration_onboarding.rs"]
mod integration_onboarding;
#[path = "integration_signup.rs"]
mod integration_signup;
#[path = "integration_team.rs"]
mod integration_team;
#[path = "integration_team_email.rs"]
mod integration_team_email;
#[path = "integration_team_invites.rs"]
mod integration_team_invites;
#[path = "integration_team_members.rs"]
mod integration_team_members;
#[path = "integration_team_privacy.rs"]
mod integration_team_privacy;
#[path = "integration_team_races.rs"]
mod integration_team_races;
#[path = "integration_workspace_access_plan.rs"]
mod integration_workspace_access_plan;
#[path = "integration_workspace_credentials.rs"]
mod integration_workspace_credentials;
#[path = "integration_workspace_directory.rs"]
mod integration_workspace_directory;
#[path = "integration_workspace_membership.rs"]
mod integration_workspace_membership;
#[path = "integration_workspace_ownership.rs"]
mod integration_workspace_ownership;
