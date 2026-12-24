//! Tenant-plane handler families.

pub(crate) mod access;
pub(crate) mod approval;
pub(crate) mod auth;
pub(crate) mod connector;
pub mod fleet;
pub(crate) mod input;
pub(crate) mod mcp;
pub(crate) mod models;
pub(crate) mod onboarding;
pub(crate) mod paging;
pub(crate) mod repository;
pub(crate) mod schedule;
pub mod secret;
pub(crate) mod stream;
pub mod tenant;
pub(crate) mod turn;

pub(crate) use afd_http::handler::{
    BrokenEscape, Refusal, decoded_parameter, parameter, unknown_provider,
};

pub(crate) fn fleet_not_found() -> Refusal {
    Refusal::coded(
        af_core::error_code::AGENTSFLEET_NOT_FOUND,
        "Fleet not found",
    )
}

#[cfg(test)]
mod refusal_tests {
    #[test]
    fn fleet_not_found_returns_not_found_status() {
        assert_eq!(
            super::fleet_not_found().status(),
            http::StatusCode::NOT_FOUND
        );
    }
}
