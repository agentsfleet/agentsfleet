//! What a person let an AI app do, and the most any app may be let do.

use crate::scope::{Scope, ScopeSet};

/// Every scope a token issued for the MCP server can carry. Without this limit,
/// one naming `workspace:any` would let an operator's app into every account.
pub const MCP_GRANT_SCOPES: [Scope; 2] = [Scope::FleetRead, Scope::FleetWrite];

/// Reads the grant out of a token's space-delimited `scope` claim.
///
/// Any other name grants nothing. It is never looked up, because
/// [`ScopeSet::insert`] would expand a `fleet:admin` into the two scopes above.
#[must_use]
pub fn mcp_grant(claim: Option<&str>) -> ScopeSet {
    claim
        .unwrap_or_default()
        .split(' ')
        .filter_map(|name| {
            MCP_GRANT_SCOPES
                .into_iter()
                .find(|scope| scope.wire() == name)
        })
        .fold(ScopeSet::EMPTY, ScopeSet::insert)
}

/// What an app may do for a person: what they hold now and also granted.
#[must_use]
pub fn narrowed(live: ScopeSet, granted: ScopeSet) -> ScopeSet {
    live.iter()
        .filter(|scope| granted.contains(*scope))
        .fold(ScopeSet::EMPTY, ScopeSet::insert)
}

#[cfg(test)]
mod tests {
    use super::{mcp_grant, narrowed};
    use crate::scope::{Scope, ScopeSet, parse_claim};

    fn held(claim: &str) -> ScopeSet {
        parse_claim(claim)
    }

    #[test]
    fn a_grant_never_exceeds_the_person() {
        let reader = held("fleet:read");
        assert_eq!(
            narrowed(reader, mcp_grant(Some("fleet:write"))),
            reader,
            "a grant of write gives a reader read, and no more"
        );

        let operator = held("fleet:admin workspace:any runner:write");
        for refused in ["fleet:admin", "workspace:any", "runner:write", "made:up"] {
            assert_eq!(
                narrowed(operator, mcp_grant(Some(refused))),
                ScopeSet::EMPTY,
                "{refused} grants nothing to a person who holds it"
            );
        }

        let both = narrowed(operator, mcp_grant(Some("openid fleet:read fleet:write")));
        assert_eq!(both, held("fleet:write"));
        assert!(!both.contains(Scope::FleetAdmin));
        assert!(!both.contains(Scope::WorkspaceAny));
    }

    #[test]
    fn a_token_without_a_readable_scope_grants_nothing() {
        for claim in [None, Some(""), Some("fleet:read\tfleet:write")] {
            assert_eq!(mcp_grant(claim), ScopeSet::EMPTY, "{claim:?}");
        }
    }
}
