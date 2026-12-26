//! The workspace directory's refusal matrix — everything in FRONT of the verbs.
//!
//! # Why this suite is about the refusals and not the rows
//!
//! The page is one statement and the create is an insert a unique index
//! arbitrates, so the harness answers the refusal a datastore that would not
//! answer gives, and what these tests pin is the guard, the scope rung, the
//! decoded query string, the cursor boundary, and the name rules: everything a
//! request meets before the pool is asked. The name-conflict 409 with its
//! `current_state` needs a real index to lose against — that proof rides the
//! integration lane.
//!
//! # Generate-on-absent is pinned where a client feels it
//!
//! A create naming NOTHING — no body, `{}`, a blank, whitespace however
//! spelled — REACHES the verb here, and the daemon names the workspace rather
//! than answering a 400. That is the generate-on-absent rule the spec's
//! Discovery log records, and these tests are what notice if it quietly
//! regresses to the refusal.
#![cfg(feature = "test-util")]

use crate::harness;
use crate::harness::{assert_reached_the_verb, detail_of};

use afd_auth::scope::{Scope, ScopeSet};
use http::{Method, StatusCode};

use self::harness::Fleet;

/// The tenant-scoped list's path.
const WORKSPACES: &str = "/v1/tenants/me/workspaces";

/// The create's path.
const CREATE: &str = "/v1/workspaces";

/// A tenant api-key, shaped as the authenticator classifies one.
const TENANT_KEY: &str = "ak_decafbaddecafbaddecafbaddecafbaddecafbaddecafbaddecafbaddecafbad";

/// The subject the fixture credential resolves to.
const SUBJECT: &str = "user_2workspaces";

/// What the route table demands of the list.
const FLEET_READ: ScopeSet = ScopeSet::from_scopes(&[Scope::FleetRead]);

/// What it demands of the create.
const WORKSPACE_ADMIN: ScopeSet = ScopeSet::from_scopes(&[Scope::WorkspaceAdmin]);

/// One request at a fresh router holding one scoped person.
async fn send(
    scopes: ScopeSet,
    method: Method,
    path: &str,
    credential: Option<&str>,
    body: &str,
) -> axum::response::Response {
    let router = Fleet::new()
        .with_person(TENANT_KEY, SUBJECT, scopes)
        .router();
    harness::send(&router, method, path, credential, body).await
}

#[tokio::test]
async fn a_scoped_person_reaches_the_list_verb() {
    let response = send(FLEET_READ, Method::GET, WORKSPACES, Some(TENANT_KEY), "").await;
    assert_reached_the_verb(response, "plain list").await;
}

#[tokio::test]
async fn every_wrong_limit_earns_the_one_sentence() {
    // One sentence for non-numeric and out-of-range alike — the workspace
    // list's vocabulary, where the charges walk spells two.
    for wrong in ["lots", "-1", "0", "101"] {
        let path = format!("{WORKSPACES}?limit={wrong}");
        let response = send(FLEET_READ, Method::GET, &path, Some(TENANT_KEY), "").await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
        assert_eq!(
            detail_of(response).await,
            afd_http::paging::limit_sentence(
                "Limit must be",
                afd_http::paging::Pages::default().list
            ),
            "{path}"
        );
    }
}

#[tokio::test]
async fn a_cursor_from_any_other_list_is_refused() {
    // Not a token, a text-sort token, a timestamp token whose second half is
    // no workspace identifier, and an instant in epoch digits — none is this
    // list's cursor.
    for foreign in [
        "!!not-a-token",
        "s:YWJj:01924f4e-0000-7000-8000-00000000beef",
        "2024-04-12T12:20:00Z:not-a-uuid",
        "1712924400000:01924f4e-0000-7000-8000-00000000beef",
    ] {
        let path = format!("{WORKSPACES}?starting_after={foreign}");
        let response = send(FLEET_READ, Method::GET, &path, Some(TENANT_KEY), "").await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
        assert_eq!(
            detail_of(response).await,
            afd_api_tenant::tenant::DETAIL_INVALID_CURSOR,
            "{path}"
        );
    }
}

#[tokio::test]
async fn a_workspace_cursor_is_accepted() {
    let path = format!(
        "{WORKSPACES}?starting_after=2024-04-12T12:20:00Z:{}",
        harness::OWNED_WORKSPACE
    );
    let response = send(FLEET_READ, Method::GET, &path, Some(TENANT_KEY), "").await;
    assert_reached_the_verb(response, "workspace cursor").await;
}

#[tokio::test]
async fn a_name_filter_outside_its_bounds_is_refused() {
    // `%00` decodes to NUL, which no stored name can carry.
    for wrong in ["", "a%00b"] {
        let path = format!("{WORKSPACES}?name={wrong}");
        let response = send(FLEET_READ, Method::GET, &path, Some(TENANT_KEY), "").await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
        assert_eq!(
            detail_of(response).await,
            afd_api_tenant::tenant::DETAIL_INVALID_NAME,
            "{path}"
        );
    }
}

/// A long name is a name: it finds its workspace or none, and is never refused.
#[tokio::test]
async fn a_long_name_filters_and_creates() {
    let long = "a".repeat(2_668);
    let path = format!("{WORKSPACES}?name={long}");
    let response = send(FLEET_READ, Method::GET, &path, Some(TENANT_KEY), "").await;
    assert_reached_the_verb(response, "a filter by a long name").await;

    let body = format!(r#"{{"name":"{long}"}}"#);
    let response = send(
        WORKSPACE_ADMIN,
        Method::POST,
        CREATE,
        Some(TENANT_KEY),
        &body,
    )
    .await;
    assert_reached_the_verb(response, "a create with a long name").await;
}

#[tokio::test]
async fn a_percent_encoded_name_filter_is_decoded() {
    // `deploy%20bots` and `deploy+bots` both mean "deploy bots" — the decode
    // the sibling handlers skip is load-bearing HERE, because a workspace
    // name carries spaces. Reaching the verb is the proof the filter parsed.
    for spelled in ["deploy%20bots", "deploy+bots"] {
        let path = format!("{WORKSPACES}?name={spelled}");
        let response = send(FLEET_READ, Method::GET, &path, Some(TENANT_KEY), "").await;
        assert_reached_the_verb(response, spelled).await;
    }
}

#[tokio::test]
async fn a_broken_percent_escape_refuses_the_query_string() {
    for broken in ["name=a%2", "name=a%zz"] {
        let path = format!("{WORKSPACES}?{broken}");
        let response = send(FLEET_READ, Method::GET, &path, Some(TENANT_KEY), "").await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
        assert_eq!(
            detail_of(response).await,
            afd_api_tenant::tenant::DETAIL_MALFORMED_QUERY,
            "{path}"
        );
    }
}

#[tokio::test]
async fn choosing_no_name_reaches_the_verb_instead_of_a_400() {
    // Generate-on-absent itself: no body, an empty object, a null, and
    // blankness in two spellings all mean "name it for me" — the daemon
    // generates instead of refusing.
    for body in [
        "",
        "{}",
        r#"{"name":null}"#,
        r#"{"name":"   "}"#,
        "{\"name\":\"\u{00a0}\"}",
    ] {
        let response = send(
            WORKSPACE_ADMIN,
            Method::POST,
            CREATE,
            Some(TENANT_KEY),
            body,
        )
        .await;
        assert_reached_the_verb(response, body).await;
    }
}

#[tokio::test]
async fn a_chosen_name_reaches_the_verb() {
    let response = send(
        WORKSPACE_ADMIN,
        Method::POST,
        CREATE,
        Some(TENANT_KEY),
        r#"{"name":"deploy bots"}"#,
    )
    .await;
    assert_reached_the_verb(response, "chosen name").await;
}

#[tokio::test]
async fn an_unknown_body_field_is_refused_rather_than_ignored() {
    // Every wire type is closed. An open one lets a client misspell a key and
    // watch the request succeed while the value goes nowhere. A closed type
    // makes that a 400 the caller can act on, and `read_body` logs the field
    // name so the operator can see which key it was.
    let response = send(
        WORKSPACE_ADMIN,
        Method::POST,
        CREATE,
        Some(TENANT_KEY),
        r#"{"name":"deploy bots","color":"teal"}"#,
    )
    .await;
    assert_eq!(
        response.status(),
        StatusCode::BAD_REQUEST,
        "a field this daemon does not carry is refused, not dropped"
    );
}

#[tokio::test]
async fn a_name_that_lies_about_itself_is_refused() {
    let response = send(
        WORKSPACE_ADMIN,
        Method::POST,
        CREATE,
        Some(TENANT_KEY),
        "{\"name\":\"evil\u{202e}name\"}",
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        detail_of(response).await,
        afd_tenant::error::detail::DETAIL_WORKSPACE_NAME_INVALID,
        "a bidirectional override is refused for what it is"
    );
}

#[tokio::test]
async fn a_name_past_the_cap_is_refused() {
    let body = format!(r#"{{"name":"{}"}}"#, "a".repeat(2_669));
    let response = send(
        WORKSPACE_ADMIN,
        Method::POST,
        CREATE,
        Some(TENANT_KEY),
        &body,
    )
    .await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        detail_of(response).await,
        afd_tenant::error::detail::DETAIL_WORKSPACE_NAME_TOO_LONG,
    );
}

#[tokio::test]
async fn a_body_that_is_not_json_is_refused() {
    for broken in ["[", "[]", "\"name\""] {
        let response = send(
            WORKSPACE_ADMIN,
            Method::POST,
            CREATE,
            Some(TENANT_KEY),
            broken,
        )
        .await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{broken:?}");
        assert_eq!(
            detail_of(response).await,
            afd_api_tenant::tenant::DETAIL_CREATE_BODY,
            "{broken:?}"
        );
    }
}

/// A session's account is read from its user row before a workspace is made
/// under it, and a read that cannot answer is the outage class, never a
/// workspace made under a guessed account.
#[tokio::test]
async fn a_session_whose_account_cannot_be_read_is_the_outage_class() {
    let router = Fleet::new()
        .with_live_ownership()
        .with_dashboard_holding(SUBJECT, WORKSPACE_ADMIN)
        .router();

    let response = harness::send(&router, Method::POST, CREATE, Some("session"), "{}").await;

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}
