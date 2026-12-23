//! Pure mapping from `request_restore.sql` output to [`Requested`] and card evidence.

use af_core::id::Uuid7;
use afd_api_wire::access::{namespace, resource_type};
use afd_api_wire::approval::GATE_TYPE_ACCESS_RESTORE;

use super::ask::RequestRow;
use super::{Requested, ResourceKind, Wanted};

type Outcome = Result<(), Box<dyn std::error::Error>>;

fn id(text: &str) -> Result<Uuid7, Box<dyn std::error::Error>> {
    Ok(Uuid7::parse(text)?)
}

const RESTRICTION: &str = "01890a5d-ac96-774b-bcce-b302099a8057";
const CARD: &str = "01890a5d-ac96-774b-bcce-b302099a8058";
const OPEN: &str = "01890a5d-ac96-774b-bcce-b302099a8059";
const ACTION: &str = "01890a5d-ac96-774b-bcce-b302099a805a";

fn row(
    restriction: Option<&str>,
    raised: Option<&str>,
    open: Option<&str>,
) -> Result<RequestRow, Box<dyn std::error::Error>> {
    Ok(RequestRow {
        restriction_id: restriction.map(id).transpose()?,
        raised: raised.map(id).transpose()?,
        action: raised.map(|_| id(ACTION)).transpose()?,
        open: open.map(id).transpose()?,
    })
}

#[test]
fn unrestricted_resource_is_covered() -> Outcome {
    let outcome = row(None, None, None)?.outcome();
    assert_eq!(outcome, Requested::Covered);
    assert_eq!(outcome.restriction(), None);
    assert_eq!(outcome.gate(), None);
    Ok(())
}

#[test]
fn restricted_resource_with_new_card_is_raised() -> Outcome {
    let outcome = row(Some(RESTRICTION), Some(CARD), None)?.outcome();
    assert_eq!(
        outcome,
        Requested::Raised {
            restriction: id(RESTRICTION)?,
            gate: id(CARD)?,
            action: id(ACTION)?,
        }
    );
    assert_eq!(outcome.restriction(), Some(&id(RESTRICTION)?));
    assert_eq!(outcome.gate(), Some(&id(CARD)?));
    Ok(())
}

#[test]
fn restricted_resource_with_open_card_is_pending() -> Outcome {
    let outcome = row(Some(RESTRICTION), None, Some(OPEN))?.outcome();
    assert_eq!(
        outcome,
        Requested::Pending {
            restriction: id(RESTRICTION)?,
            gate: Some(id(OPEN)?),
        }
    );
    assert_eq!(outcome.gate(), Some(&id(OPEN)?));
    Ok(())
}

#[test]
fn restricted_resource_losing_race_waits_pending() -> Outcome {
    let outcome = row(Some(RESTRICTION), None, None)?.outcome();
    assert_eq!(
        outcome,
        Requested::Pending {
            restriction: id(RESTRICTION)?,
            gate: None,
        }
    );
    assert_eq!(outcome.gate(), None);
    Ok(())
}

#[test]
fn evidence_carries_service_namespace_kind_and_hosts() -> Outcome {
    let turn = id(RESTRICTION)?;
    let evidence: serde_json::Value = serde_json::from_str(
        &Wanted {
            name: "github",
            kind: ResourceKind::App,
            turn: &turn,
            call: None,
            hosts: &["api.github.com", "uploads.github.com"],
        }
        .evidence(),
    )?;
    assert_eq!(
        evidence,
        serde_json::json!({
            "service": "github",
            "namespace": "vault",
            "kind": "app",
            "hosts": ["api.github.com", "uploads.github.com"],
        })
    );
    Ok(())
}

#[test]
fn mcp_resource_uses_mcp_namespace_and_omits_empty_hosts() -> Outcome {
    let turn = id(RESTRICTION)?;
    let evidence: serde_json::Value = serde_json::from_str(
        &Wanted {
            name: "notion-mcp",
            kind: ResourceKind::Mcp,
            turn: &turn,
            call: None,
            hosts: &[],
        }
        .evidence(),
    )?;
    assert_eq!(
        evidence,
        serde_json::json!({
            "service": "notion-mcp",
            "namespace": "mcp",
            "kind": "mcp",
        })
    );
    Ok(())
}

#[test]
fn resource_kind_maps_namespaces_and_card_copy() {
    assert_eq!(ResourceKind::Secret.namespace(), namespace::VAULT);
    assert_eq!(ResourceKind::App.namespace(), namespace::VAULT);
    assert_eq!(ResourceKind::Mcp.namespace(), namespace::MCP);
    assert_eq!(ResourceKind::Secret.as_str(), resource_type::SECRET);
    assert_eq!(ResourceKind::App.as_str(), resource_type::APP);
    assert_eq!(ResourceKind::Mcp.as_str(), resource_type::MCP);
    assert_eq!(
        ResourceKind::Secret.card("sentry").0,
        "restore access to the workspace secret sentry"
    );
    assert_eq!(
        ResourceKind::App.card("github").0,
        "restore access to github"
    );
    assert_eq!(
        ResourceKind::Mcp.card("linear-mcp").0,
        "restore access to MCP server linear-mcp"
    );
}

#[test]
fn card_type_constant_matches_wire() {
    assert_eq!(GATE_TYPE_ACCESS_RESTORE, "access_restore");
}
