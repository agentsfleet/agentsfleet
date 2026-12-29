#![expect(
    clippy::expect_used,
    reason = "unit tests assert decoded delivery metadata rows loudly"
)]

use std::collections::BTreeMap;

use af_fleet_runtime::config::Access;
use afd_app::mcp::AuthKind;
use afd_vault::Kind;
use serde_json::json;

use super::{
    DeliveryMetadataRow, PREPARE_DELIVERY_METADATA, ROW_KIND_MCP_SERVER, ROW_KIND_REPOSITORY,
    ROW_KIND_RESTRICTION, ROW_KIND_TENANT_CONNECTION, ROW_KIND_WORKSPACE_SECRET, SCRUBBER_METADATA,
    ScrubberMetadataRow, decode_rows, decode_scrubber_rows,
};
use crate::run::deliver::select::collect_workspace_secret_names;

fn blank_row(row_kind: &str) -> DeliveryMetadataRow {
    DeliveryMetadataRow {
        row_kind: row_kind.to_owned(),
        resource_namespace: None,
        resource_name: None,
        provider: None,
        repository: None,
        base_branch: None,
        slug: None,
        display_name: None,
        endpoint_url: None,
        auth_kind: None,
        secret_name: None,
        auth_header: None,
        app: None,
        key_name: None,
        meta_kind: None,
        meta_host: None,
    }
}

#[test]
fn prepare_delivery_metadata_sql_projects_no_ciphertext_or_envelope_columns() {
    let lower = PREPARE_DELIVERY_METADATA.to_ascii_lowercase();
    for forbidden in [
        "ciphertext",
        "dek_nonce",
        "dek_tag",
        "secret_nonce",
        "secret_tag",
        "to_jsonb",
    ] {
        assert!(
            !lower.contains(forbidden),
            "delivery metadata SQL must never touch `{forbidden}`"
        );
    }
}

#[test]
fn decode_rows_handles_empty_input() {
    let decoded = decode_rows(Vec::new());
    assert!(!decoded.restrictions.is_vault_restricted("github"));
    assert_eq!(decoded.enabled_mcp, []);
    assert_eq!(decoded.vault_entries, []);
    assert_eq!(decoded.org_connections, [] as [String; 0]);
    assert!(
        decoded
            .checkout_repos
            .binding(&BTreeMap::from([("github", None)]), Access::Write)
            .is_none()
    );
}

#[test]
fn decode_rows_populates_all_five_branches() {
    let rows = vec![
        DeliveryMetadataRow {
            resource_namespace: Some("vault".to_owned()),
            resource_name: Some("blocked-secret".to_owned()),
            ..blank_row(ROW_KIND_RESTRICTION)
        },
        DeliveryMetadataRow {
            resource_namespace: Some("mcp".to_owned()),
            resource_name: Some("blocked-mcp".to_owned()),
            ..blank_row(ROW_KIND_RESTRICTION)
        },
        DeliveryMetadataRow {
            provider: Some("github".to_owned()),
            repository: Some("acme/first".to_owned()),
            base_branch: Some("main".to_owned()),
            ..blank_row(ROW_KIND_REPOSITORY)
        },
        DeliveryMetadataRow {
            provider: Some("github".to_owned()),
            repository: Some("acme/second".to_owned()),
            base_branch: None,
            ..blank_row(ROW_KIND_REPOSITORY)
        },
        DeliveryMetadataRow {
            slug: Some("docs".to_owned()),
            display_name: Some("Docs MCP".to_owned()),
            endpoint_url: Some("https://docs.example.test/mcp".to_owned()),
            auth_kind: Some("bearer_secret".to_owned()),
            secret_name: Some("mcp:01900000-0000-7000-8000-000000000001".to_owned()),
            ..blank_row(ROW_KIND_MCP_SERVER)
        },
        DeliveryMetadataRow {
            key_name: Some("stripe".to_owned()),
            meta_kind: Some(Kind::CustomSecret.as_str().to_owned()),
            meta_host: Some("api.stripe.com".to_owned()),
            ..blank_row(ROW_KIND_WORKSPACE_SECRET)
        },
        DeliveryMetadataRow {
            key_name: Some("blocked-secret".to_owned()),
            meta_kind: Some(Kind::CustomSecret.as_str().to_owned()),
            meta_host: Some("api.blocked.test".to_owned()),
            ..blank_row(ROW_KIND_WORKSPACE_SECRET)
        },
        DeliveryMetadataRow {
            key_name: Some("github".to_owned()),
            ..blank_row(ROW_KIND_TENANT_CONNECTION)
        },
        DeliveryMetadataRow {
            key_name: Some("linear".to_owned()),
            ..blank_row(ROW_KIND_TENANT_CONNECTION)
        },
    ];

    let decoded = decode_rows(rows);

    assert!(decoded.restrictions.is_vault_restricted("blocked-secret"));
    assert!(decoded.restrictions.is_mcp_restricted("blocked-mcp"));

    let binding = decoded
        .checkout_repos
        .binding(&BTreeMap::from([("github", None)]), Access::Write)
        .expect("repositories bind");
    let repo_names: Vec<&str> = binding.repositories().iter().map(AsRef::as_ref).collect();
    assert_eq!(repo_names, ["acme/first", "acme/second"]);
    assert_eq!(binding.base_for("acme/first"), Some("main"));
    assert_eq!(binding.base_for("acme/second"), None);

    assert_eq!(decoded.enabled_mcp.len(), 1);
    let docs = decoded.enabled_mcp.first().expect("one enabled MCP server");
    assert_eq!(docs.slug, "docs");
    assert_eq!(docs.auth_kind, AuthKind::BearerSecret);
    assert_eq!(
        collect_workspace_secret_names(&decoded.restrictions, &decoded.vault_entries),
        ["stripe"]
    );
    assert_eq!(decoded.org_connections, ["github", "linear"]);
}

#[test]
fn decode_rows_fails_closed_on_corrupt_incomplete_or_unknown_rows() {
    let rows = vec![
        blank_row(ROW_KIND_RESTRICTION),
        blank_row(ROW_KIND_REPOSITORY),
        DeliveryMetadataRow {
            slug: Some("corrupt-hosted".to_owned()),
            display_name: Some("Corrupt Hosted".to_owned()),
            endpoint_url: Some("https://corrupt.example.test/mcp".to_owned()),
            auth_kind: Some("bearer_secret".to_owned()),
            secret_name: Some("corrupt-mcp".to_owned()),
            app: Some(json!({"resource": "http://insecure.example/mcp"})),
            ..blank_row(ROW_KIND_MCP_SERVER)
        },
        blank_row(ROW_KIND_MCP_SERVER),
        DeliveryMetadataRow {
            key_name: Some("openai".to_owned()),
            meta_kind: Some(Kind::ProviderKey.as_str().to_owned()),
            meta_host: Some("ignored.host.test".to_owned()),
            ..blank_row(ROW_KIND_WORKSPACE_SECRET)
        },
        DeliveryMetadataRow {
            key_name: Some("unrecognized".to_owned()),
            meta_kind: Some("future_kind".to_owned()),
            meta_host: Some("api.future.test".to_owned()),
            ..blank_row(ROW_KIND_WORKSPACE_SECRET)
        },
        blank_row(ROW_KIND_WORKSPACE_SECRET),
        blank_row(ROW_KIND_TENANT_CONNECTION),
        blank_row("unknown_row_kind"),
    ];

    let decoded = decode_rows(rows);

    assert_eq!(decoded.enabled_mcp, []);
    assert_eq!(decoded.org_connections, [] as [String; 0]);
    let projected: Vec<(&str, Option<Kind>, Option<&str>)> = decoded
        .vault_entries
        .iter()
        .map(|entry| (entry.name.as_str(), entry.kind, entry.host.as_deref()))
        .collect();
    assert_eq!(
        projected,
        [
            ("openai", Some(Kind::ProviderKey), None),
            ("unrecognized", None, None),
        ],
        "non-custom_secret and unrecognized meta_kind must fail closed without exposing host"
    );
    assert!(
        format!("{:?}", decoded.vault_entries).contains("openai"),
        "WorkspaceSecret formats for diagnostics"
    );
    assert_eq!(
        collect_workspace_secret_names(&decoded.restrictions, &decoded.vault_entries),
        [] as [&str; 0]
    );
}

fn blank_scrubber_row(row_kind: &str) -> ScrubberMetadataRow {
    ScrubberMetadataRow {
        row_kind: row_kind.to_owned(),
        key_name: None,
        slug: None,
        display_name: None,
        endpoint_url: None,
        auth_kind: None,
        secret_name: None,
        auth_header: None,
        app: None,
    }
}

#[test]
fn scrubber_metadata_sql_projects_no_ciphertext_or_hardcoded_kinds() {
    let lower = SCRUBBER_METADATA.to_ascii_lowercase();
    for forbidden in [
        "ciphertext",
        "dek_nonce",
        "dek_tag",
        "secret_nonce",
        "secret_tag",
        "to_jsonb",
        "'custom_secret'",
        "'mcp_token'",
        "'connection'",
    ] {
        assert!(
            !lower.contains(forbidden),
            "scrubber metadata SQL must never contain `{forbidden}`"
        );
    }
}

#[test]
fn decode_scrubber_rows_handles_empty_populated_and_corrupt_rows() {
    let empty = decode_scrubber_rows(Vec::new());
    assert_eq!(empty.workspace_names, [] as [String; 0]);
    assert_eq!(empty.enabled_mcp, []);

    let decoded = decode_scrubber_rows(vec![
        ScrubberMetadataRow {
            key_name: Some("stripe".to_owned()),
            ..blank_scrubber_row(ROW_KIND_WORKSPACE_SECRET)
        },
        ScrubberMetadataRow {
            key_name: Some("hostless-secret".to_owned()),
            ..blank_scrubber_row(ROW_KIND_WORKSPACE_SECRET)
        },
        blank_scrubber_row(ROW_KIND_WORKSPACE_SECRET),
        ScrubberMetadataRow {
            slug: Some("docs".to_owned()),
            display_name: Some("Docs MCP".to_owned()),
            endpoint_url: Some("https://docs.example.test/mcp".to_owned()),
            auth_kind: Some("bearer_secret".to_owned()),
            secret_name: Some("mcp:01900000-0000-7000-8000-000000000001".to_owned()),
            ..blank_scrubber_row(ROW_KIND_MCP_SERVER)
        },
        ScrubberMetadataRow {
            slug: Some("corrupt-hosted".to_owned()),
            display_name: Some("Corrupt Hosted".to_owned()),
            endpoint_url: Some("https://corrupt.example.test/mcp".to_owned()),
            auth_kind: Some("bearer_secret".to_owned()),
            secret_name: Some("corrupt-mcp".to_owned()),
            app: Some(json!({"resource": "http://insecure.example/mcp"})),
            ..blank_scrubber_row(ROW_KIND_MCP_SERVER)
        },
        blank_scrubber_row(ROW_KIND_MCP_SERVER),
        blank_scrubber_row("unknown_row_kind"),
    ]);

    assert_eq!(decoded.workspace_names, ["stripe", "hostless-secret"]);
    assert_eq!(decoded.enabled_mcp.len(), 1);
    let docs = decoded.enabled_mcp.first().expect("one enabled MCP server");
    assert_eq!(docs.slug, "docs");
    assert_eq!(docs.auth_kind, AuthKind::BearerSecret);
}
