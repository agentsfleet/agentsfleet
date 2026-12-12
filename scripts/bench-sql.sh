#!/usr/bin/env bash
# Repeatable SQL micro-benchmark for hot queries and schema invariants.
# Seeds an isolated temporary database on the test Postgres cluster with
# BENCH_SQL_FLEETS x BENCH_SQL_MESSAGES (default 10 fleets x 100 messages = 1,000
# turns) plus tool items, runs, durable tasks, approval gates, billing usage
# events, and memory entries, then measures P50/P95/P99 latency, EXPLAIN plans,
# shared buffer hits/reads, HOT updates, and trigger tuple updates.
set -euo pipefail

for bin in psql jq awk sort; do
  command -v "$bin" >/dev/null 2>&1 || {
    echo "bench-sql: required binary '$bin' not found in PATH" >&2
    exit 1
  }
done

BASE_URL="${BENCH_DATABASE_URL:-postgres://agentsfleet:agentsfleet@127.0.0.1:29776/agentsfleetdb?sslmode=disable}"
FLEETS="${BENCH_SQL_FLEETS:-10}"
MESSAGES="${BENCH_SQL_MESSAGES:-100}"
ITERS="${BENCH_SQL_ITERS:-100}"
ARTIFACT_DIR="${BENCH_SQL_OUT_DIR:-.tmp}"
mkdir -p "$ARTIFACT_DIR"

ADMIN_URL="$(printf '%s' "$BASE_URL" | sed -E 's#/[^/?]+(\?|$)#/postgres\1#')"
BENCH_DB="agentsfleet_bench_sql_$$"
BENCH_URL="$(printf '%s' "$BASE_URL" | sed -E "s#/[^/?]+(\?|\$)#/${BENCH_DB}\1#")"
STAMP="$(date +%s)"
OUT_JSON="${BENCH_SQL_JSON:-${ARTIFACT_DIR}/bench-sql-${STAMP}.json}"
TMP_DIR="$(mktemp -d)"

cleanup() {
  rm -rf "$TMP_DIR"
  psql "$ADMIN_URL" -v ON_ERROR_STOP=1 -q -c \
    "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE datname = '${BENCH_DB}' AND pid <> pg_backend_pid();" \
    >/dev/null 2>&1 || true
  psql "$ADMIN_URL" -v ON_ERROR_STOP=1 -q -c "DROP DATABASE IF EXISTS ${BENCH_DB};" >/dev/null 2>&1 || true
}
trap cleanup EXIT

psql "$ADMIN_URL" -v ON_ERROR_STOP=1 -q -c "CREATE DATABASE ${BENCH_DB};"

MIGRATE_BIN="${BENCH_MIGRATE_BIN:-}"
if [[ -z "$MIGRATE_BIN" ]]; then
  if [[ -x "rustd/target/debug/agentsfleetd" ]]; then MIGRATE_BIN="rustd/target/debug/agentsfleetd"
  elif [[ -x "rustd/target/release/agentsfleetd" ]]; then MIGRATE_BIN="rustd/target/release/agentsfleetd"; fi
fi
if [[ -n "$MIGRATE_BIN" ]]; then DATABASE_URL_MIGRATOR="$BENCH_URL" "$MIGRATE_BIN" migrate >/dev/null
else DATABASE_URL_MIGRATOR="$BENCH_URL" cargo run --manifest-path rustd/Cargo.toml --locked -q -p agentsfleetd -- migrate >/dev/null; fi

echo "bench-sql: database=${BENCH_DB} fleets=${FLEETS} messages_per_fleet=${MESSAGES} iters=${ITERS}"

TENANT_ID="019b0000-0000-7000-8000-000000000001"
WORKSPACE_ID="019b0000-0000-7000-8000-000000000002"
USER_ID="019b0000-0000-7000-8000-000000000003"
PLATFORM_MODEL_ID="019b0000-0000-7000-8000-000000000004"
SECRET_ID="019b0000-0000-7000-8000-000000000005"
TENANT_MODEL_ID="019b0000-0000-7000-8000-000000000006"
RUNNER_ID="019b0000-0000-7000-8000-000000000007"
CONN_ID="019b0000-0000-7000-8000-000000000008"
FLEET_1="019b0000-0000-7000-8000-000000000101"
TASK_1="019b0000-0000-7000-8000-000000000201"
ACTION_GROUP_1="019b0000-0000-7000-8000-000000000301"
GRANT_1="019b0000-0000-7000-8000-000000000401"
RUN_1="019b0000-0000-7000-8000-000000000501"
UNUSED_SECRET_ID="019b0000-0000-7000-8000-000000000601"

cat >"${TMP_DIR}/seed.sql" <<SQL
BEGIN;
INSERT INTO identity.tenants (id, name, created_at) VALUES ('${TENANT_ID}', 'bench-tenant', now());
INSERT INTO identity.workspaces (id, tenant_id, name, created_at) VALUES ('${WORKSPACE_ID}', '${TENANT_ID}', 'bench-workspace', now());
INSERT INTO billing.wallets (tenant_id, balance_nanos, created_at, updated_at) VALUES ('${TENANT_ID}', 1000000000000, now(), now());
INSERT INTO identity.users (id, home_tenant_id, oidc_subject, email, display_name, created_at) VALUES ('${USER_ID}', '${TENANT_ID}', 'bench-sub', 'bench@example.test', 'Bench User', now());
INSERT INTO identity.memberships (id, tenant_id, user_id, role, created_at) VALUES (uuidv7(), '${TENANT_ID}', '${USER_ID}', 'owner', now());
INSERT INTO model.platform_models
  (id, model_name, provider, display_name, context_cap_tokens, context_source_url,
   context_verified_at, advanced, decision_enabled, created_at, updated_at)
VALUES ('${PLATFORM_MODEL_ID}', 'claude-sonnet', 'anthropic', 'Claude Sonnet', 200000,
        'https://bench.test/model', now(), false, false, now(), now());

INSERT INTO vault.secrets
  (id, workspace_id, key_name, dek_ciphertext, dek_nonce, dek_tag, secret_nonce,
   secret_ciphertext, secret_tag, kek_version, meta_provider, meta_has_key, created_at, updated_at)
VALUES
  ('${SECRET_ID}', '${WORKSPACE_ID}', 'bench-provider-key', '\\x01', '\\x01', '\\x01',
   '\\x01', '\\x01', '\\x01', 1, 'anthropic', true, now(), now()),
  ('${UNUSED_SECRET_ID}', '${WORKSPACE_ID}', 'bench-unused-key', '\\x01', '\\x01', '\\x01',
   '\\x01', '\\x01', '\\x01', 1, 'anthropic', true, now(), now());

INSERT INTO model.tenant_models
  (id, tenant_id, workspace_id, secret_id, model_name, selected, created_at, updated_at)
VALUES ('${TENANT_MODEL_ID}', '${TENANT_ID}', '${WORKSPACE_ID}', '${SECRET_ID}',
        'claude-sonnet', true, now(), now());

INSERT INTO runner.runners
  (id, host_id, token_hash, sandbox_tier, status, labels, network_policy, registry_allowlist,
   worker_count, last_seen_at, run_version, durable_tasks_enabled, platform_owned, created_at, updated_at)
VALUES ('${RUNNER_ID}', 'bench-host-1', 'bench-hash-1', 'firecracker', 'active', '["bench"]'::jsonb,
        'allow_all', '[]'::jsonb, 16, now(), 0, true, true, now(), now());

INSERT INTO runner.connections
  (id, runner_id, heartbeat_expires_at, worker_credits, created_at, updated_at)
VALUES ('${CONN_ID}', '${RUNNER_ID}', now() + interval '5 minutes', 16, now(), now());

INSERT INTO fleet.fleets
  (id, workspace_id, tenant_id, name, status, tenant_model_id, http_egress, package_domains,
   required_tags, memory_reads_workspace, memory_publishes_workspace, resource_version, created_at, updated_at)
SELECT
  CASE WHEN g = 1 THEN '${FLEET_1}'::uuid ELSE uuidv7() END,
  '${WORKSPACE_ID}', '${TENANT_ID}', 'bench-fleet-' || g, 'active', '${TENANT_MODEL_ID}',
  'deny_all_egress', false, ARRAY['bench']::text[], true, false, 1, now(), now()
FROM generate_series(1, ${FLEETS}) g;

INSERT INTO loops.threads
  (id, workspace_id, fleet_id, tenant_id, thread_type, status, fencing_token,
   active_connection_id, run_expires_at, ready_at, created_at, updated_at)
SELECT id, workspace_id, id, tenant_id, 'chat', 'idle', 1,
       '${CONN_ID}', now() + interval '5 minutes', now(), now(), now()
FROM fleet.fleets;

-- Seed settled turns into loops.messages and 1 queued turn per fleet into loops.inbox.
INSERT INTO loops.messages
  (id, thread_id, fleet_id, workspace_id, producer, producer_key, payload_digest, actor, kind, status,
   request_json, answer_text, opened_at, settled_at, created_at)
SELECT
  uuidv7(), f.id, f.id, f.workspace_id, 'steer', f.id::text || ':msg-' || m, repeat('a', 64),
  'user:bench', 'chat', 'processed',
  jsonb_build_object('message', 'benchmark message ' || m), 'benchmark reply ' || m,
  now() - ((${MESSAGES} - m) || ' seconds')::interval,
  now() - ((${MESSAGES} - m) || ' seconds')::interval,
  now() - ((${MESSAGES} - m) || ' seconds')::interval
FROM fleet.fleets f
CROSS JOIN generate_series(1, $((MESSAGES - 1))) m;

INSERT INTO loops.inbox
  (id, thread_id, fleet_id, workspace_id, producer, producer_key, payload_digest, actor, kind, status,
   request_json, created_at, updated_at)
SELECT
  uuidv7(), f.id, f.id, f.workspace_id, 'steer', f.id::text || ':msg-${MESSAGES}', repeat('a', 64),
  'user:bench', 'chat', 'queued',
  jsonb_build_object('message', 'benchmark message ${MESSAGES}'), now(), now()
FROM fleet.fleets f;

INSERT INTO loops.runs
  (id, thread_id, runner_id, active_connection_id, fleet_id, workspace_id, tenant_id, turn_id,
   turn_created_at, posture, provider, model, last_metered_at, fencing_token, run_expires_at,
   status, created_at, updated_at)
SELECT
  CASE WHEN f.id = '${FLEET_1}'::uuid THEN '${RUN_1}'::uuid ELSE uuidv7() END,
  f.id, '${RUNNER_ID}', '${CONN_ID}', f.id, f.workspace_id, '${TENANT_ID}',
  (SELECT i.id FROM loops.inbox i WHERE i.thread_id = f.id ORDER BY i.sequence DESC LIMIT 1),
  now(), 'platform', 'anthropic', 'claude-sonnet', now(), 1, now() + interval '5 minutes',
  'active', now(), now()
FROM fleet.fleets f;

INSERT INTO loops.items
  (id, workspace_id, fleet_id, thread_id, run_id, turn_id, fencing_token, sequence, kind, tool, status,
   arguments, truncated_arguments, output, output_line_count, truncated, created_at, updated_at)
SELECT
  uuidv7(), m.workspace_id, m.fleet_id, m.thread_id, '${RUN_1}', m.id, 1,
  ((row_number() OVER (ORDER BY m.sequence, c)) - 1),
  'tool_call', 'shell', 'succeeded',
  '{"cmd":"echo ok"}'::jsonb, false, 'ok', 1, false, m.created_at, m.created_at
FROM loops.messages m
CROSS JOIN generate_series(1, 3) c
WHERE m.thread_id = '${FLEET_1}'::uuid;

INSERT INTO loops.compactions (thread_id, resource_version, document, created_at, updated_at)
SELECT '${FLEET_1}', 1,
       jsonb_build_object(
         'summary', 'Compacted summary of turns 1..95',
         'covered_through', (SELECT sequence FROM loops.messages WHERE thread_id = '${FLEET_1}' ORDER BY sequence OFFSET 94 LIMIT 1)
       ),
       now(), now();

INSERT INTO memory.entries
  (id, fleet_id, workspace_id, key, content, category, workspace_visible, created_at, updated_at)
SELECT uuidv7(), '${FLEET_1}', '${WORKSPACE_ID}', 'bench-key-' || g, 'value-' || g,
       'core', (g <= 25), now(), now()
FROM generate_series(1, 50) g;

INSERT INTO connector.integration_grants
  (id, fleet_id, service, grant_type, status, requested_reason, created_at, updated_at)
VALUES ('${GRANT_1}', '${FLEET_1}', 'github', 'integration', 'pending', 'bench', now(), now());

INSERT INTO fleet.approval_gates
  (id, fleet_id, workspace_id, turn_id, integration_grant_id, call_run_id, call_number, action_id,
   tool_name, action_name, gate_type, proposed_action, evidence, blast_radius, expires_at,
   status, detail, connection_consent, created_at, updated_at)
SELECT
  uuidv7(), '${FLEET_1}', '${WORKSPACE_ID}',
  (SELECT id FROM loops.messages WHERE thread_id = '${FLEET_1}' ORDER BY sequence LIMIT 1),
  CASE WHEN g = 1 THEN '${GRANT_1}'::uuid ELSE NULL END,
  '${RUN_1}', g, uuidv7(),
  CASE WHEN g = 1 THEN 'github' ELSE 'slack' END,
  CASE WHEN g = 1 THEN 'github' ELSE 'slack' END,
  'integration_grant', 'access service',
  jsonb_build_object('service', CASE WHEN g = 1 THEN 'github' ELSE 'slack-' || g END, 'kind', 'integration', 'run_id', '${RUN_1}', 'call_number', g),
  'workspace', now() + interval '1 hour', 'pending', '', false, now(), now()
FROM generate_series(1, 1000) g;

INSERT INTO loops.threads
  (id, workspace_id, fleet_id, tenant_id, thread_type, status, fencing_token,
   run_expires_at, created_at, updated_at)
VALUES ('${TASK_1}', '${WORKSPACE_ID}', '${FLEET_1}', '${TENANT_ID}', 'task', 'running', 1,
        now() + interval '5 minutes', now(), now());

INSERT INTO fleet.durable_task_items
  (id, fleet_id, workspace_id, turn_id, binding_key, ordinal, binding_digest, action,
   durable_task_id, created_at, updated_at)
VALUES (
  '019b0000-0000-7000-8000-000000000701', '${FLEET_1}', '${WORKSPACE_ID}',
  (SELECT id FROM loops.messages WHERE thread_id = '${FLEET_1}' ORDER BY sequence LIMIT 1),
  '019b0000-0000-7000-8000-000000000701', 0, repeat('a', 64), 'new_work', '${TASK_1}', now(), now()
);

INSERT INTO fleet.durable_tasks
  (id, fleet_id, workspace_id, tenant_id, originating_durable_task_item_id, title,
   objective, questions, goal_digest, target, status, resource_version, generation,
   stop_generation, input_sequence, covered_input_sequence, effect_cursor,
   confirmed_effect_watermark, used_model_nanos, used_running_nanos, used_runs,
   used_publications, used_decision_calls, created_at, updated_at)
VALUES (
  '${TASK_1}', '${FLEET_1}', '${WORKSPACE_ID}', '${TENANT_ID}',
  '019b0000-0000-7000-8000-000000000701', 'bench-task', 'obj', '[]'::jsonb, repeat('b', 64),
  '{"kind":"api_only"}'::jsonb, 'running', 1, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 500, now(), now()
);

INSERT INTO runner.decision_calls
  (id, original_runner_id, original_run_id, source_turn_id, fleet_id, workspace_id, tenant_id,
   durable_task_id, durable_task_generation, fencing_token, operation_id, request_digest,
   assessment_id, action_group_id, context_digest, attempt_number, logical_expires_at,
   purpose, status, provider, fleet_name, profile_snapshot, platform_model_id,
   decision_revision_id, price_snapshot, context_snapshot, usage_sequence, reserved_nanos,
   created_at, updated_at)
SELECT
  uuidv7(), '${RUNNER_ID}', '${RUN_1}',
  (SELECT id FROM loops.messages WHERE thread_id = '${FLEET_1}' ORDER BY sequence LIMIT 1),
  '${FLEET_1}', '${WORKSPACE_ID}', '${TENANT_ID}', '${TASK_1}', 1, 1, uuidv7(), repeat('e', 64),
  uuidv7(), CASE WHEN g = 1 THEN '${ACTION_GROUP_1}'::uuid ELSE uuidv7() END,
  repeat('d', 60) || lpad(g::text, 4, '0'), 0, now() + interval '1 hour',
  'goal', 'completed', 'anthropic', 'bench-fleet-1', '{}'::jsonb, '${PLATFORM_MODEL_ID}',
  uuidv7(), '{}'::jsonb, '{}'::jsonb, g, 0, now(), now()
FROM generate_series(1, 500) g;

INSERT INTO billing.usage_events
  (id, run_id, seq, kind, tenant_id, workspace_id, fleet_id, fleet_name, turn_id,
   provider, model, posture, requested_at, input_token_count, cached_input_token_count,
   cache_write_token_count, cache_write_5m_token_count, cache_write_1h_token_count,
   output_token_count, runtime_ms, unpriced_token_count, charged_nanos, run_opened, created_at)
VALUES (
  uuidv7(), '${RUN_1}', 0, 'model', '${TENANT_ID}', '${WORKSPACE_ID}', '${FLEET_1}', 'bench-fleet-1',
  (SELECT id FROM loops.messages WHERE thread_id = '${FLEET_1}' ORDER BY sequence LIMIT 1),
  'anthropic', 'claude-sonnet', 'platform', now(), 100, 0, 0, 0, 0, 50, 0, 0, 1000, true, now()
);
COMMIT;
ANALYZE;
SQL

psql "$BENCH_URL" -v ON_ERROR_STOP=1 -q -f "${TMP_DIR}/seed.sql"

RESULTS_FILE="${TMP_DIR}/results.jsonl"
: >"$RESULTS_FILE"

bench_query() {
  local name="$1" rts="$2" sql="$3"
  local samples="${TMP_DIR}/samples_${name}.txt"
  local plan_json="${TMP_DIR}/plan_${name}.json"
  local batch="${TMP_DIR}/batch_${name}.sql"
  local i count p50 p95 p99 hits reads node rows
  : >"$samples"
  : >"$batch"
  for i in 1 2 3; do
    psql "$BENCH_URL" -v ON_ERROR_STOP=1 -t -A -q -c \
      "BEGIN; EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) ${sql}; ROLLBACK;" >"$plan_json"
  done
  for ((i = 1; i <= ITERS; i++)); do
    printf 'BEGIN;\nEXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) %s;\nROLLBACK;\n' "$sql" >>"$batch"
  done
  psql "$BENCH_URL" -v ON_ERROR_STOP=1 -t -A -q -f "$batch" \
    | jq -r '.[0] | ((."Planning Time" // 0) + (."Execution Time" // 0))' \
    | sort -n >"$samples"
  count="$(wc -l <"$samples" | awk '{print $1}')"
  p50="$(awk -v n="$count" 'NR==int((n+1)*0.50){printf "%.3f", $1; exit}' "$samples")"
  p95="$(awk -v n="$count" 'NR==int((n*0.95)+0.999){printf "%.3f", $1; exit}' "$samples")"
  p99="$(awk -v n="$count" 'NR==int((n*0.99)+0.999){printf "%.3f", $1; exit}' "$samples")"
  hits="$(jq -r '.[0].Plan."Shared Hit Blocks" // 0' "$plan_json")"
  reads="$(jq -r '.[0].Plan."Shared Read Blocks" // 0' "$plan_json")"
  rows="$(jq -r '.[0].Plan."Actual Rows" // 0' "$plan_json")"
  node="$(jq -r '.[0].Plan | [recurse(.Plans[]?) | (."Node Type" + (if ."Index Name" then "(" + ."Index Name" + ")" else "" end))] | join(" -> ")' "$plan_json")"
  jq -n --arg name "$name" --argjson rts "$rts" --argjson p50_ms "$p50" \
    --argjson p95_ms "$p95" --argjson p99_ms "$p99" --argjson shared_hit "$hits" \
    --argjson shared_read "$reads" --argjson actual_rows "$rows" --arg plan "$node" \
    '{name:$name, round_trips:$rts, p50_ms:$p50_ms, p95_ms:$p95_ms, p99_ms:$p99_ms, shared_hit:$shared_hit, shared_read:$shared_read, actual_rows:$actual_rows, plan:$plan}' \
    >>"$RESULTS_FILE"
}

COVERED_SEQ="$(psql "$BENCH_URL" -t -A -c \
  "SELECT (document->>'covered_through')::bigint FROM loops.compactions WHERE thread_id = '${FLEET_1}';")"

bench_query "q1_chat_history_load" 1 \
  "SELECT id, sequence, actor, kind, answer_text FROM loops.messages WHERE thread_id = '${FLEET_1}' AND sequence > ${COVERED_SEQ} ORDER BY sequence ASC LIMIT 100"
bench_query "q1b_tool_calls_batch" 1 \
  "SELECT turn_id, sequence, tool, status FROM loops.items WHERE fleet_id = '${FLEET_1}' AND turn_id = ANY(ARRAY(SELECT id FROM loops.messages WHERE thread_id = '${FLEET_1}' AND sequence > ${COVERED_SEQ} ORDER BY sequence ASC LIMIT 100)) ORDER BY turn_id, sequence"
bench_query "q2_ready_thread_claim" 1 \
  "WITH host AS MATERIALIZED (SELECT id, platform_owned, tenant_id, COALESCE(ARRAY(SELECT jsonb_array_elements_text(labels)), '{}'::text[]) AS tags FROM runner.runners WHERE id = '${RUNNER_ID}' AND cordon_reason IS NULL) SELECT t.id, f.workspace_id, f.tenant_model_id FROM loops.threads t JOIN fleet.fleets f ON f.id = t.fleet_id CROSS JOIN host WHERE t.ready_at IS NOT NULL AND f.status = 'active' AND (host.platform_owned OR host.tenant_id = f.tenant_id) AND f.required_tags <@ host.tags ORDER BY t.ready_at ASC, t.id ASC LIMIT 1"
bench_query "q3_open_approval_gate" 1 \
  "SELECT id, action_id, call_run_id, call_number FROM fleet.approval_gates WHERE integration_grant_id = '${GRANT_1}' AND resolved_at IS NULL"

BILLING_BATCH_SQL="INSERT INTO billing.usage_events (id, run_id, seq, kind, tenant_id, workspace_id, fleet_id, fleet_name, turn_id, provider, model, posture, requested_at, input_token_count, cached_input_token_count, cache_write_token_count, cache_write_5m_token_count, cache_write_1h_token_count, output_token_count, runtime_ms, unpriced_token_count, charged_nanos, run_opened, created_at) SELECT uuidv7(), '${RUN_1}', g, 'model', '${TENANT_ID}', '${WORKSPACE_ID}', '${FLEET_1}', 'bench-fleet-1', (SELECT id FROM loops.messages WHERE thread_id = '${FLEET_1}' ORDER BY sequence LIMIT 1), 'anthropic', 'claude-sonnet', 'platform', now(), 10, 0, 0, 0, 0, 5, 0, 0, 10, false, now() FROM generate_series(100, 119) g"
bench_query "q4_billing_20_events_insert" 1 "$BILLING_BATCH_SQL"
COUNTER_TUPLES_UPDATED="$(psql "$BENCH_URL" -v ON_ERROR_STOP=1 -q -t -A -c \
  "BEGIN; ${BILLING_BATCH_SQL}; SELECT pg_stat_get_xact_tuples_updated('fleet.activity_counters'::regclass); ROLLBACK;" \
  | awk '/^[0-9]+$/ {v=$1} END {print v+0}')"

bench_query "q5_connection_heartbeat_renewal" 1 \
  "UPDATE runner.connections SET heartbeat_expires_at = now() + interval '5 minutes', updated_at = now() WHERE id = '${CONN_ID}' AND runner_id = '${RUNNER_ID}' AND closed_at IS NULL"
HOT_BEFORE="$(psql "$BENCH_URL" -q -t -A -c \
  "SELECT pg_stat_force_next_flush(); SELECT COALESCE(n_tup_hot_upd, 0) FROM pg_stat_user_tables WHERE schemaname='runner' AND relname='connections';" \
  | awk '/^[0-9]+$/ {v=$1} END {print v+0}')"
for ((r = 1; r <= 50; r++)); do
  psql "$BENCH_URL" -v ON_ERROR_STOP=1 -q -c \
    "UPDATE runner.connections SET heartbeat_expires_at = now() + interval '5 minutes', updated_at = now() WHERE id = '${CONN_ID}' AND runner_id = '${RUNNER_ID}' AND closed_at IS NULL;"
done
HOT_AFTER="$(psql "$BENCH_URL" -q -t -A -c \
  "SELECT pg_stat_force_next_flush(); SELECT COALESCE(n_tup_hot_upd, 0) FROM pg_stat_user_tables WHERE schemaname='runner' AND relname='connections';" \
  | awk '/^[0-9]+$/ {v=$1} END {print v+0}')"
CONN_HOT_DELTA=$((HOT_AFTER - HOT_BEFORE))

bench_query "q6_workspace_cascade_delete" 1 \
  "DELETE FROM identity.workspaces WHERE id = '${WORKSPACE_ID}'"
bench_query "q7_decision_profile_switch" 1 \
  "SELECT id FROM runner.decision_calls WHERE durable_task_id = '${TASK_1}' AND durable_task_generation = 1 AND action_group_id = '${ACTION_GROUP_1}' LIMIT 1"
bench_query "q8_vault_secret_delete" 1 \
  "DELETE FROM vault.secrets WHERE id = '${UNUSED_SECRET_ID}' AND workspace_id = '${WORKSPACE_ID}'"
bench_query "q9_identity_member_access" 1 \
  "SELECT m.tenant_id FROM identity.memberships m JOIN identity.workspaces w ON w.tenant_id = m.tenant_id WHERE m.user_id = '${USER_ID}' AND w.id = '${WORKSPACE_ID}' LIMIT 1"

jq -s --argjson fleets "$FLEETS" --argjson messages "$MESSAGES" --argjson iters "$ITERS" \
  --argjson counter_tuples "$COUNTER_TUPLES_UPDATED" --argjson hot_updates "$CONN_HOT_DELTA" \
  '{fleets:$fleets, messages_per_fleet:$messages, iters:$iters, billing_counter_tuples_updated_for_20_events:$counter_tuples, connection_heartbeat_hot_updates_of_50:$hot_updates, queries:.}' \
  "$RESULTS_FILE" >"$OUT_JSON"

printf '\n| Query | RTs | P50 (ms) | P95 (ms) | P99 (ms) | Shared Hit | Shared Read | Rows | Plan |\n'
printf '|---|---:|---:|---:|---:|---:|---:|---:|---|\n'
jq -r '.queries[] | "| `\(.name)` | \(.round_trips) | \(.p50_ms) | \(.p95_ms) | \(.p99_ms) | \(.shared_hit) | \(.shared_read) | \(.actual_rows) | `\(.plan)` |"' "$OUT_JSON"
printf '\nbilling_counter_tuples_updated_for_20_events=%s\nconnection_heartbeat_hot_updates_of_50=%s\nartifact=%s\n' \
  "$COUNTER_TUPLES_UPDATED" "$CONN_HOT_DELTA" "$OUT_JSON"
