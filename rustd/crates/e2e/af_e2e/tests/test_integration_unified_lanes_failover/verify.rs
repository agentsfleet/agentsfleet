//! Incremental SSE reader, tenant HTTP `/turns` + `/charges` parity checks,
//! and settled wallet + daily usage reconciliation.

use std::time::Duration;

use af_core::id::Uuid7;
use serde_json::Value;

use crate::e2e::Scenario;

const STREAM_TIMEOUT: Duration = Duration::from_secs(10);

/// Incremental reader over a live tenant HTTP SSE response body.
pub(super) struct SseReader {
    response: reqwest::Response,
    buffer: String,
    observed: Vec<String>,
}

impl SseReader {
    pub(super) async fn open(client: &reqwest::Client, scene: &Scenario, token: &str) -> Self {
        let url = format!(
            "{}/v1/workspaces/{}/fleets/{}/turns/stream",
            scene.base, scene.workspace, scene.fleet
        );
        let response = client
            .get(url)
            .bearer_auth(token)
            .header(reqwest::header::ACCEPT, "text/event-stream")
            .send()
            .await
            .expect("open tenant SSE stream");
        assert_eq!(response.status().as_u16(), 200, "SSE stream opens 200 OK");
        Self {
            response,
            buffer: String::new(),
            observed: Vec::new(),
        }
    }

    /// Reads incremental SSE chunks until a frame containing `needle` arrives.
    pub(super) async fn wait_for_text(&mut self, needle: &str) {
        if self.observed.iter().any(|frame| frame.contains(needle)) {
            return;
        }
        tokio::time::timeout(STREAM_TIMEOUT, async {
            while let Some(chunk) = self.response.chunk().await.expect("read SSE chunk") {
                self.buffer.push_str(&String::from_utf8_lossy(&chunk));
                while let Some(pos) = self.buffer.find("\n\n") {
                    let frame: String = self.buffer.drain(..pos).collect();
                    self.buffer.drain(..2);
                    let matched = frame.contains(needle);
                    self.observed.push(frame);
                    if matched {
                        return;
                    }
                }
            }
            panic!(
                "SSE stream ended before observing `{needle}`; saw: {:?}",
                self.observed
            );
        })
        .await
        .unwrap_or_else(|_elapsed| {
            panic!(
                "timed out waiting for SSE frame containing `{needle}`; saw: {:?}",
                self.observed
            )
        });
    }
}

pub(super) async fn assert_turns_and_charges_http_parity(
    client: &reqwest::Client,
    scene: &Scenario,
    token: &str,
    task_turn_id: &Uuid7,
    initial_balance: i64,
) {
    assert_turns_http(client, scene, token, task_turn_id).await;
    assert_charges_and_ledger_reconciliation(client, scene, token, initial_balance).await;
}

async fn assert_turns_http(
    client: &reqwest::Client,
    scene: &Scenario,
    token: &str,
    task_turn_id: &Uuid7,
) {
    let url = format!(
        "{}/v1/workspaces/{}/fleets/{}/turns",
        scene.base, scene.workspace, scene.fleet
    );
    let resp = client
        .get(url)
        .bearer_auth(token)
        .send()
        .await
        .expect("GET tenant /turns");
    assert_eq!(resp.status().as_u16(), 200);
    let body: Value = resp.json().await.expect("parse /turns json");
    let items = body
        .get("items")
        .and_then(Value::as_array)
        .expect("/turns items array");
    let chat_item = items
        .iter()
        .find(|item| item.get("turn_id").and_then(Value::as_str) == Some(scene.turn_id.as_str()))
        .expect("chat turn visible on tenant /turns");
    assert_eq!(
        chat_item.get("status").and_then(Value::as_str),
        Some("processed")
    );
    let task_item = items
        .iter()
        .find(|item| item.get("turn_id").and_then(Value::as_str) == Some(task_turn_id.as_str()))
        .expect("durable task turn visible on tenant /turns");
    assert_eq!(
        task_item.get("status").and_then(Value::as_str),
        Some("processed")
    );

    let mut conn = scene.booted.database.acquire().await.expect("db");
    let (inbox_left, archived): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM loops.active_turns WHERE id IN ($1, $2)), \
                (SELECT count(*) FROM loops.done_turns WHERE id IN ($1, $2))",
    )
    .bind(&scene.turn_id)
    .bind(task_turn_id)
    .fetch_one(&mut *conn)
    .await
    .expect("check inbox vs messages");
    assert_eq!(
        inbox_left, 0,
        "settled turns must be pruned from loops.active_turns"
    );
    assert_eq!(
        archived, 2,
        "settled turns must archive into loops.done_turns"
    );
}

async fn assert_charges_and_ledger_reconciliation(
    client: &reqwest::Client,
    scene: &Scenario,
    token: &str,
    initial_balance: i64,
) {
    let url = format!("{}/v1/tenants/me/billing/charges", scene.base);
    let resp = client
        .get(url)
        .bearer_auth(token)
        .send()
        .await
        .expect("GET tenant /charges");
    assert_eq!(resp.status().as_u16(), 200);
    let body: Value = resp.json().await.expect("parse /charges json");
    let items = body
        .get("items")
        .and_then(Value::as_array)
        .expect("/charges items array");
    assert!(
        !items.is_empty(),
        "tenant /charges must include metered spend"
    );
    let http_charge_sum: i64 = items
        .iter()
        .map(|item| {
            item.get("credit_deducted_nanos")
                .and_then(Value::as_str)
                .expect("decimal nanos string")
                .parse::<i64>()
                .expect("parse nanos")
        })
        .sum();

    let mut conn = scene.booted.database.acquire().await.expect("db");
    let (events_sum, daily_sum, wallet_balance): (i64, i64, i64) = sqlx::query_as(
        "SELECT COALESCE((SELECT sum(charged_nanos)::bigint FROM billing.usage_events \
                           WHERE tenant_id = $1), 0), \
                COALESCE((SELECT sum(charged_nanos)::bigint FROM billing.usage_daily \
                           WHERE tenant_id = $1), 0), \
                (SELECT balance_nanos FROM billing.wallets WHERE tenant_id = $1)",
    )
    .bind(&scene.tenant)
    .fetch_one(&mut *conn)
    .await
    .expect("read billing ledger reconciliation");
    assert!(events_sum > 0, "metered usage events must be non-zero");
    assert_eq!(
        http_charge_sum, events_sum,
        "tenant HTTP /charges must equal sum of billing.usage_events"
    );
    assert_eq!(
        daily_sum, events_sum,
        "settled billing.usage_daily must equal exact metered spend"
    );
    assert_eq!(
        initial_balance - wallet_balance,
        events_sum,
        "settled billing.wallets draw must equal exact metered spend"
    );
}
