//! Parsing and response shapes owned by the small runner handlers.

use afd_auth::runner::Liveness;
use http::{Method, StatusCode};

use super::{FLEET_ID, RUN_ID, RUNNER_TOKEN, code_of};
use crate::harness::{Fleet, detail_of, json_body, runner_id, send};

#[tokio::test]
async fn runner_run_satellite_routes_parse_and_render() {
    let router = Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .router();

    let mint_path = "/v1/runners/me/credentials/mint";
    let malformed = send(&router, Method::POST, mint_path, Some(RUNNER_TOKEN), "{}").await;
    assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);
    assert_eq!(code_of(malformed).await, "UZ-REQ-001");

    // Refused before the plane is asked: the stub would answer 503 below.
    for run in ["x", &"a".repeat(4_096)] {
        let body = format!(r#"{{"run_id":"{run}","fencing_token":1,"app":"github","scope":null}}"#);
        let refused = send(&router, Method::POST, mint_path, Some(RUNNER_TOKEN), &body).await;
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "{}", run.len());
        assert_eq!(code_of(refused).await, "UZ-REQ-001");
    }

    let unconfigured = send(
        &router,
        Method::POST,
        mint_path,
        Some(RUNNER_TOKEN),
        &format!(r#"{{"run_id":"{RUN_ID}","fencing_token":1,"app":"github","scope":null}}"#),
    )
    .await;
    assert_eq!(unconfigured.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(code_of(unconfigured).await, "UZ-CRED-002");
}

/// A 409 names the state that refuses it: a memory verb fenced out says
/// `superseded`, and a mint the GitHub App refuses says `reconnect_required`.
/// The plane decides the refusal; the route decides how it renders.
#[tokio::test]
async fn runner_conflicts_name_the_state_that_refuses_them() {
    let fenced = Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .with_run_refusal(afd_fleet::Error::stale_fence)
        .router();
    let memory_path = format!("/v1/runners/me/runs/{RUN_ID}/memory");
    let recall_path = format!("{memory_path}/recall");
    let recall = r#"{"fencing_token":1,"query":"x","limit":5}"#;
    let capture = r#"{"fencing_token":7,"memory":[]}"#;
    let mint = format!(r#"{{"run_id":"{RUN_ID}","fencing_token":1,"app":"github","scope":null}}"#);
    let mint_path = "/v1/runners/me/credentials/mint".to_owned();
    for (method, path, body) in [
        (Method::GET, &memory_path, ""),
        (Method::POST, &recall_path, recall),
        (Method::POST, &memory_path, capture),
        (Method::POST, &mint_path, mint.as_str()),
    ] {
        let refused = send(&fenced, method.clone(), path, Some(RUNNER_TOKEN), body).await;
        assert_eq!(refused.status(), StatusCode::CONFLICT, "{method} {path}");
        let document = json_body(refused).await;
        assert_eq!(
            (document.get("error_code"), document.get("current_state")),
            (
                Some(&serde_json::json!("UZ-RUN-005")),
                Some(&serde_json::json!("superseded"))
            ),
            "{method} {path}"
        );
    }

    let revoked = Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .with_run_refusal(afd_fleet::Error::github_reconnect_required)
        .router();
    let minted = send(
        &revoked,
        Method::POST,
        "/v1/runners/me/credentials/mint",
        Some(RUNNER_TOKEN),
        &format!(r#"{{"run_id":"{RUN_ID}","fencing_token":1,"app":"github","scope":null}}"#),
    )
    .await;
    assert_eq!(minted.status(), StatusCode::CONFLICT);
    let document = json_body(minted).await;
    assert_eq!(
        (document.get("error_code"), document.get("current_state")),
        (
            Some(&serde_json::json!("UZ-GH-001")),
            Some(&serde_json::json!("reconnect_required"))
        )
    );
}

#[tokio::test]
async fn runner_tool_call_records_validate_and_render() {
    use af_wire::protocol::MESSAGE_BYTES_MAX;
    let router = Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .router();
    let path = format!("/v1/runners/me/runs/{RUN_ID}/items");

    let malformed = send(&router, Method::POST, &path, Some(RUNNER_TOKEN), "{}").await;
    assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);
    assert_eq!(code_of(malformed).await, "UZ-REQ-001");

    // Past the runner frame, the one bound a post has, the route refuses
    // the body before the handler reads it.
    let oversized = format!(
        r#"{{"fencing_token":7,"calls":[],"pad":"{}"}}"#,
        "a".repeat(MESSAGE_BYTES_MAX)
    );
    let refused = send(&router, Method::POST, &path, Some(RUNNER_TOKEN), &oversized).await;
    assert_eq!(refused.status(), StatusCode::PAYLOAD_TOO_LARGE);

    // Well past the 2 MiB a route takes by default, a post is read.
    let large = format!(
        r#"{{"fencing_token":7,"calls":[1],"pad":"{}"}}"#,
        "a".repeat(4 * 1024 * 1024)
    );
    let read = send(&router, Method::POST, &path, Some(RUNNER_TOKEN), &large).await;
    assert_eq!(
        read.status(),
        StatusCode::BAD_REQUEST,
        "read, then refused for its shape"
    );

    let kept = send(
        &router,
        Method::POST,
        &path,
        Some(RUNNER_TOKEN),
        r#"{"fencing_token":7,"calls":[1,2]}"#,
    )
    .await;
    assert_eq!(kept.status(), StatusCode::OK);
    assert_eq!(
        json_body(kept).await,
        serde_json::json!({"stored_count": 2, "skipped_count": 0})
    );
}

/// A plane holding no run refuses every schedule and message verb as a run
/// this runner does not hold, before any body field is acted on.
#[tokio::test]
async fn runner_schedule_and_message_verbs_refuse_a_run_not_held() {
    let router = Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .router();
    let schedules = format!("/v1/runners/me/runs/{RUN_ID}/schedules");
    let messages = format!("/v1/runners/me/runs/{RUN_ID}/messages");
    let listed = format!("{schedules}?fencing_token=1");
    let created = r#"{"fencing_token":1,"item_id":"0199a0b0-0000-7000-8000-0000000000aa","call_number":1,"cron":"0 9 * * 1","message":"weekly check"}"#;
    let posted = r#"{"fencing_token":1,"item_id":"0199a0b0-0000-7000-8000-0000000000aa","call_number":1,"text":"halfway there"}"#;

    for (method, path, body) in [
        (Method::GET, &listed, ""),
        (Method::POST, &schedules, created),
        (Method::POST, &messages, posted),
    ] {
        let refused = send(&router, method.clone(), path, Some(RUNNER_TOKEN), body).await;
        assert_eq!(refused.status(), StatusCode::NOT_FOUND, "{method} {path}");
        assert_eq!(code_of(refused).await, "UZ-RUN-006", "{method} {path}");
    }
}

/// A mint the plane grants is rendered as the token and its expiry, nothing
/// else: no registry code, no run id echoed back.
#[tokio::test]
async fn a_granted_mint_renders_only_the_token_and_its_expiry() {
    const TOKEN: &str = "fixture-minted-token";
    const EXPIRES_AT: jiff::Timestamp = jiff::Timestamp::constant(1_760_000_600, 0);
    let router = Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .with_run_minting(TOKEN, EXPIRES_AT)
        .router();
    let minted = send(
        &router,
        Method::POST,
        "/v1/runners/me/credentials/mint",
        Some(RUNNER_TOKEN),
        &format!(r#"{{"run_id":"{RUN_ID}","fencing_token":1,"app":"github","scope":null}}"#),
    )
    .await;
    assert_eq!(minted.status(), StatusCode::OK);
    assert_eq!(
        json_body(minted).await,
        serde_json::json!({"token": TOKEN, "expires_at": "2025-10-09T09:03:20Z"})
    );
}

/// A path run id that is not an identifier is refused before the plane is
/// asked, which here would have answered success.
#[tokio::test]
async fn run_routes_refuse_a_path_id_that_is_not_an_identifier() {
    let router = Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .router();
    for (suffix, body) in [("items", r#"{"fencing_token":7,"calls":[]}"#)] {
        let path = format!("/v1/runners/me/runs/x/{suffix}");
        let refused = send(&router, Method::POST, &path, Some(RUNNER_TOKEN), body).await;
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "{suffix}");
        assert_eq!(code_of(refused).await, "UZ-REQ-001", "{suffix}");
    }
}

/// Runner fleets and turns reads refuse bad bounds, cursors, and a missing fence before the store.
#[tokio::test]
async fn fleets_reads_refuse_bad_bounds_cursors_and_missing_fence() {
    let router = Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .router();
    let fleets = format!("/v1/runners/me/runs/{RUN_ID}/fleets");
    let turns = format!("{fleets}/{FLEET_ID}/turns");

    for (base, query, sentence) in [
        (
            turns.as_str(),
            "?fencing_token=1&limit=0",
            "limit must be between 1 and 100",
        ),
        (
            turns.as_str(),
            "?fencing_token=1&limit=101",
            "limit must be between 1 and 100",
        ),
        (
            turns.as_str(),
            "?fencing_token=1&starting_after=garbage",
            "The cursor is not valid",
        ),
        (
            fleets.as_str(),
            "?fencing_token=1&starting_after=garbage",
            "The cursor is not valid",
        ),
        (
            fleets.as_str(),
            "?fencing_token=1&starting_after=%zz",
            "The cursor is not valid",
        ),
        (
            turns.as_str(),
            "?fencing_token=1&starting_after=%zz",
            "The cursor is not valid",
        ),
        (
            fleets.as_str(),
            "?fencing_token=1&limit=0",
            "limit must be between 1 and 100",
        ),
    ] {
        let path = format!("{base}{query}");
        let refused = send(&router, Method::GET, &path, Some(RUNNER_TOKEN), "").await;
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "{path}");
        assert_eq!(detail_of(refused).await, sentence, "{path}");
    }

    let unfenced = send(&router, Method::GET, &fleets, Some(RUNNER_TOKEN), "").await;
    assert_eq!(unfenced.status(), StatusCode::BAD_REQUEST);
    assert_eq!(code_of(unfenced).await, "UZ-REQ-001");
}

/// Access requests with unknown fields, invalid names, hosts, evidence, or run ids refuse early.
#[tokio::test]
async fn runner_access_refuses_malformed_bodies_hosts_and_run_ids() {
    let router = Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .router();
    let path = format!("/v1/runners/me/runs/{RUN_ID}/access");
    let foreign = format!(r#"{{"fencing_token":1,"name":"sentry","fleet_id":"{FLEET_ID}"}}"#);
    for (target, body) in [
        (path.as_str(), foreign.as_str()),
        (path.as_str(), r#"{"fencing_token":1,"name":""}"#),
        (
            "/v1/runners/me/runs/not-a-run/access",
            r#"{"fencing_token":1,"name":"sentry"}"#,
        ),
        (path.as_str(), r#"{"fencing_token":1,"host":"10.0.0.5"}"#),
        (path.as_str(), r#"{"fencing_token":1,"host":"localhost"}"#),
        (
            path.as_str(),
            r#"{"fencing_token":1,"host":"169.254.169.254"}"#,
        ),
        (
            path.as_str(),
            r#"{"fencing_token":1,"host":"https://docs.example/private"}"#,
        ),
        (
            path.as_str(),
            r#"{"fencing_token":1,"host":"docs.example","evidence":{"tool":"web_fetch","from_host":"app.example","to_host":"elsewhere.example"}}"#,
        ),
    ] {
        let refused = send(&router, Method::POST, target, Some(RUNNER_TOKEN), body).await;
        assert_eq!(
            refused.status(),
            StatusCode::BAD_REQUEST,
            "{target}: {body}"
        );
        assert_eq!(code_of(refused).await, "UZ-REQ-001", "{target}: {body}");
    }
}

/// Fleet steers refuse bad target ids, empty or NUL text, bad intents, unknown keys and missing fences.
#[tokio::test]
async fn fleet_steer_refuses_bad_bodies_with_the_route_sentences() {
    let router = Fleet::new()
        .with_runner(RUNNER_TOKEN, &runner_id(), Liveness::Live)
        .router();
    let path = format!("/v1/runners/me/runs/{RUN_ID}/steers");
    let request = |id: &str, text: &str| {
        serde_json::json!({"fencing_token":1, "fleet_id":id, "intent":"request", "text":text})
            .to_string()
    };
    let bad_id = "fleet_id must be a valid UUIDv7";
    let bad_text = "text must be 1 to 1048576 characters with no NUL";
    let malformed = "Malformed steer body";
    let cases = [
        (request("docs-bot", "hi"), bad_id),
        (
            request("zzzzzzzz-zzzz-7zzz-8zzz-zzzzzzzzzzzz", "hi"),
            bad_id,
        ),
        (request(FLEET_ID, ""), bad_text),
        (request(FLEET_ID, "a\0b"), bad_text),
        (
            format!(
                r#"{{"fencing_token":1,"fleet_id":"{FLEET_ID}","intent":"request","text":"hi","extra":1}}"#
            ),
            malformed,
        ),
        (
            format!(r#"{{"fleet_id":"{FLEET_ID}","intent":"request","text":"hi"}}"#),
            malformed,
        ),
        (
            format!(r#"{{"fencing_token":1,"fleet_id":"{FLEET_ID}","text":"hi"}}"#),
            malformed,
        ),
        (
            format!(
                r#"{{"fencing_token":1,"fleet_id":"{FLEET_ID}","intent":"other","text":"hi"}}"#
            ),
            malformed,
        ),
    ];
    for (body, sentence) in cases {
        let refused = send(&router, Method::POST, &path, Some(RUNNER_TOKEN), &body).await;
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(detail_of(refused).await, sentence, "{body}");
    }
}
