#!/usr/bin/env bash
# Repeatable SQL micro-benchmark for M265_002 hot queries and schema invariants.
# Seeds an isolated temporary database on the test Postgres cluster with
# BENCH_SQL_FLEETS x BENCH_SQL_MESSAGES (default 10 fleets x 100 messages = 1,000
# turns) plus tool calls, runs, durable tasks, checkpoints, approval gates,
# billing usage lines, and memory entries, then measures P50/P95/P99 latency,
# EXPLAIN (ANALYZE, BUFFERS) plans, shared buffer hits/reads, HOT updates, and
# trigger tuple updates. Supports both pre-M265_002 (main) and post-M265_002 schemas.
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

# Derive admin URL (postgres DB) and an isolated temporary benchmark DB name.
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

# Apply this worktree's exact schema migrations via agentsfleetd migrate.
MIGRATE_BIN="${BENCH_MIGRATE_BIN:-}"
if [[ -z "$MIGRATE_BIN" ]]; then
  if [[ -x "rustd/target/debug/agentsfleetd" ]]; then
    MIGRATE_BIN="rustd/target/debug/agentsfleetd"
  elif [[ -x "rustd/target/release/agentsfleetd" ]]; then
    MIGRATE_BIN="rustd/target/release/agentsfleetd"
  fi
fi

if [[ -n "$MIGRATE_BIN" ]]; then
  DATABASE_URL_MIGRATOR="$BENCH_URL" "$MIGRATE_BIN" migrate >/dev/null
else
  DATABASE_URL_MIGRATOR="$BENCH_URL" cargo run --manifest-path rustd/Cargo.toml --locked -q -p agentsfleetd -- migrate >/dev/null
fi

has_col() {
  local schema="$1" table="$2" col="$3"
  local found
  found="$(psql "$BENCH_URL" -t -A -c \
    "SELECT count(*) FROM information_schema.columns WHERE table_schema='${schema}' AND table_name='${table}' AND column_name='${col}';")"
  [[ "$found" == "1" ]]
}

SCHEMA_MODE="after"
if has_col "fleet" "fleets" "model_ref"; then
  SCHEMA_MODE="before"
fi
echo "bench-sql: database=${BENCH_DB} schema_mode=${SCHEMA_MODE} fleets=${FLEETS} messages_per_fleet=${MESSAGES} iters=${ITERS}"

# Deterministic UUIDv7 fixture identities.
TENANT_ID="019b0000-0000-7000-8000-000000000001"
WORKSPACE_ID="019b0000-0000-7000-8000-000000000002"
USER_ID="019b0000-0000-7000-8000-000000000003"
PLATFORM_MODEL_ID="019b0000-0000-7000-8000-000000000004"
SECRET_ID="019b0000-0000-7000-8000-000000000005"
TENANT_MODEL_ID="019b0000-0000-7000-8000-000000000006"
RUNNER_ID="019b0000-0000-7000-8000-000000000007"
FLEET_1="019b0000-0000-7000-8000-000000000101"
TASK_1="019b0000-0000-7000-8000-000000000201"
ACTION_GROUP_1="019b0000-0000-7000-8000-000000000301"
GRANT_1="019b0000-0000-7000-8000-000000000401"
RUN_1="019b0000-0000-7000-8000-000000000501"
UNUSED_SECRET_ID="019b0000-0000-7000-8000-000000000601"

# Seed identical dataset shape adapted to the detected schema (before vs after).
cat >"${TMP_DIR}/seed.sql" <<SQL
BEGIN;
INSERT INTO identity.tenants (id, name, created_at)
VALUES ('${TENANT_ID}', 'bench-tenant', now());

INSERT INTO identity.workspaces (id, tenant_id, name, created_at)
VALUES ('${WORKSPACE_ID}', '${TENANT_ID}', 'bench-workspace', now());

INSERT INTO billing.wallets (tenant_id, balance_nanos, created_at, updated_at)
VALUES ('${TENANT_ID}', 1000000000000, now(), now());
SQL

if [[ "$SCHEMA_MODE" == "after" ]]; then
  cat >>"${TMP_DIR}/seed.sql" <<SQL
INSERT INTO identity.users (id, home_tenant_id, oidc_subject, email, display_name, created_at)
VALUES ('${USER_ID}', '${TENANT_ID}', 'bench-sub', 'bench@example.test', 'Bench User', now());

INSERT INTO identity.memberships (id, tenant_id, user_id, role, created_at)
VALUES (uuidv7(), '${TENANT_ID}', '${USER_ID}', 'owner', now());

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

INSERT INTO fleet.fleets
  (id, workspace_id, tenant_id, name, status, tenant_model_id, http_egress, package_domains,
   required_tags, memory_reads_workspace, memory_publishes_workspace, resource_version, created_at, updated_at)
SELECT
  CASE WHEN g = 1 THEN '${FLEET_1}'::uuid ELSE uuidv7() END,
  '${WORKSPACE_ID}', '${TENANT_ID}', 'bench-fleet-' || g, 'active', '${TENANT_MODEL_ID}',
  'deny_all_egress', false, ARRAY['bench']::text[], true, false, 1, now(), now()
FROM generate_series(1, ${FLEETS}) g;
SQL
else
  cat >>"${TMP_DIR}/seed.sql" <<SQL
INSERT INTO identity.users (id, tenant_id, oidc_subject, email, display_name, created_at)
VALUES ('${USER_ID}', '${TENANT_ID}', 'bench-sub', 'bench@example.test', 'Bench User', now());

INSERT INTO identity.memberships (id, tenant_id, user_id, role, created_at)
VALUES (uuidv7(), '${TENANT_ID}', '${USER_ID}', 'owner', now());

INSERT INTO model.platform_models
  (id, model_name, provider, display_name, context_cap_tokens, context_source_url,
   context_verified_at, advanced, created_at, updated_at)
VALUES ('${PLATFORM_MODEL_ID}', 'claude-sonnet', 'anthropic', 'Claude Sonnet', 200000,
        'https://bench.test/model', now(), false, now(), now());

INSERT INTO vault.secrets
  (id, workspace_id, key_name, dek_ciphertext, dek_nonce, dek_tag, secret_nonce,
   secret_ciphertext, secret_tag, kek_version, meta_provider, meta_has_key, created_at, updated_at)
VALUES
  ('${SECRET_ID}', '${WORKSPACE_ID}', 'bench-provider-key', '\\x01', '\\x01', '\\x01',
   '\\x01', '\\x01', '\\x01', 1, 'anthropic', true, now(), now()),
  ('${UNUSED_SECRET_ID}', '${WORKSPACE_ID}', 'bench-unused-key', '\\x01', '\\x01', '\\x01',
   '\\x01', '\\x01', '\\x01', 1, 'anthropic', true, now(), now());

INSERT INTO model.tenant_models
  (id, tenant_id, workspace_id, secret_ref, model_name, selected, created_at, updated_at)
VALUES ('${TENANT_MODEL_ID}', '${TENANT_ID}', '${WORKSPACE_ID}', 'bench-provider-key',
        'claude-sonnet', true, now(), now());

INSERT INTO runner.runners
  (id, host_id, token_hash, sandbox_tier, status, labels, network_policy, registry_allowlist,
   worker_count, last_seen_at, run_version, platform_owned, created_at, updated_at)
VALUES ('${RUNNER_ID}', 'bench-host-1', 'bench-hash-1', 'firecracker', 'active', '["bench"]'::jsonb,
        'allow_all', '[]'::jsonb, 16, now(), 0, true, now(), now());

INSERT INTO fleet.fleets
  (id, workspace_id, tenant_id, name, status, model_ref, http_egress, package_domains,
   required_tags, memory_reads_workspace, memory_publishes_workspace, resource_version, created_at, updated_at)
SELECT
  CASE WHEN g = 1 THEN '${FLEET_1}'::uuid ELSE uuidv7() END,
  '${WORKSPACE_ID}', '${TENANT_ID}', 'bench-fleet-' || g, 'active', '${TENANT_MODEL_ID}',
  'deny_all_egress', false, ARRAY['bench']::text[], true, false, 1, now(), now()
FROM generate_series(1, ${FLEETS}) g;
SQL
fi

# Threads, turns (10 fleets x 100 messages = 1,000 turns), tool items, compaction, runs, grants, gates, memory.
cat >>"${TMP_DIR}/seed.sql" <<SQL
INSERT INTO thread.threads (id, fleet_id, fencing_token, run_expires_at, created_at, updated_at)
SELECT id, id, 1, now() + interval '5 minutes', now(), now()
FROM fleet.fleets;

-- Seed ${FLEETS} x ${MESSAGES} turns (first 99 settled, last 1 queued per fleet).
INSERT INTO thread.turns
  (id, thread_id, workspace_id, producer, producer_key, payload_digest, actor, kind, status,
   request_json, answer_text, opened_at, settled_at, created_at, updated_at)
SELECT
  uuidv7(), f.id, f.workspace_id, 'steer', f.id::text || ':msg-' || m, repeat('a', 64),
  'user:bench', 'chat',
  CASE WHEN m < ${MESSAGES} THEN 'processed' ELSE 'queued' END,
  jsonb_build_object('message', 'benchmark message ' || m),
  CASE WHEN m < ${MESSAGES} THEN 'benchmark reply ' || m ELSE NULL END,
  CASE WHEN m < ${MESSAGES} THEN now() - ((${MESSAGES} - m) || ' seconds')::interval ELSE NULL END,
  CASE WHEN m < ${MESSAGES} THEN now() - ((${MESSAGES} - m) || ' seconds')::interval ELSE NULL END,
  now() - ((${MESSAGES} - m) || ' seconds')::interval,
  now() - ((${MESSAGES} - m) || ' seconds')::interval
FROM fleet.fleets f
CROSS JOIN generate_series(1, ${MESSAGES}) m;

-- Seed 1 active run per fleet (fleet 1 gets RUN_1) + 50 settled runs for realistic table size.
INSERT INTO thread.runs
  (id, runner_id, fleet_id, workspace_id, tenant_id, turn_id, turn_created_at,
   posture, provider, model, last_metered_at, fencing_token, run_expires_at, status,
   created_at, updated_at)
SELECT
  CASE WHEN f.id = '${FLEET_1}'::uuid THEN '${RUN_1}'::uuid ELSE uuidv7() END,
  '${RUNNER_ID}', f.id, f.workspace_id, '${TENANT_ID}',
  (SELECT t.id FROM thread.turns t WHERE t.thread_id = f.id ORDER BY t.sequence DESC LIMIT 1),
  now(), 'platform', 'anthropic', 'claude-sonnet', now(), 1, now() + interval '5 minutes',
  'active', now(), now()
FROM fleet.fleets f;

-- Seed 3 tool-call items per settled turn on fleet 1 (~300 items).
INSERT INTO thread.items
  (id, workspace_id, fleet_id, run_id, turn_id, fencing_token, sequence, kind, tool, status,
   arguments, truncated_arguments, output, output_line_count, truncated, created_at, updated_at)
SELECT
  uuidv7(), t.workspace_id, t.thread_id, '${RUN_1}', t.id, 1,
  ((row_number() OVER (ORDER BY t.sequence, c)) - 1),
  'tool_call', 'shell', 'succeeded',
  '{"cmd":"echo ok"}'::jsonb, false, 'ok', 1, false, t.created_at, t.created_at
FROM thread.turns t
CROSS JOIN generate_series(1, 3) c
WHERE t.thread_id = '${FLEET_1}'::uuid AND t.settled_at IS NOT NULL;

-- Compaction watermark covering the first 95 turns of fleet 1.
SQL
if [[ "$SCHEMA_MODE" == "after" ]]; then
  cat >>"${TMP_DIR}/seed.sql" <<SQL
INSERT INTO thread.compactions
  (thread_id, resource_version, document, created_at, updated_at)
SELECT '${FLEET_1}', 1,
       jsonb_build_object(
         'summary', 'Compacted summary of turns 1..95',
         'covered_through', (SELECT sequence FROM thread.turns WHERE thread_id = '${FLEET_1}' ORDER BY sequence OFFSET 94 LIMIT 1)
       ),
       now(), now();
SQL
else
  cat >>"${TMP_DIR}/seed.sql" <<SQL
INSERT INTO thread.compactions
  (id, thread_id, resource_version, document, created_at, updated_at)
SELECT uuidv7(), '${FLEET_1}', 1,
       jsonb_build_object(
         'summary', 'Compacted summary of turns 1..95',
         'covered_through', (SELECT sequence FROM thread.turns WHERE thread_id = '${FLEET_1}' ORDER BY sequence OFFSET 94 LIMIT 1)
       ),
       now(), now();
SQL
fi
cat >>"${TMP_DIR}/seed.sql" <<SQL

-- Seed 50 memory entries across workspace & fleets.
INSERT INTO memory.entries
  (id, fleet_id, workspace_id, key, content, category, workspace_visible, created_at, updated_at)
SELECT
  uuidv7(), '${FLEET_1}', '${WORKSPACE_ID}', 'bench-key-' || g, 'value-' || g,
  'core', (g <= 25), now(), now()
FROM generate_series(1, 50) g;

-- Seed integration grant and 1,000 approval gates.
INSERT INTO connector.integration_grants
  (id, fleet_id, service, grant_type, status, requested_reason, created_at, updated_at)
VALUES ('${GRANT_1}', '${FLEET_1}', 'github', 'integration', 'pending', 'bench', now(), now());
SQL

if [[ "$SCHEMA_MODE" == "after" ]]; then
  cat >>"${TMP_DIR}/seed.sql" <<SQL
INSERT INTO fleet.approval_gates
  (id, fleet_id, workspace_id, turn_id, grant_id, call_run_id, call_number, action_id,
   tool_name, action_name, gate_type, proposed_action, evidence, blast_radius, expires_at,
   status, detail, connection_consent, created_at, updated_at)
SELECT
  uuidv7(), '${FLEET_1}', '${WORKSPACE_ID}',
  (SELECT id FROM thread.turns WHERE thread_id = '${FLEET_1}' ORDER BY sequence LIMIT 1),
  CASE WHEN g = 1 THEN '${GRANT_1}'::uuid ELSE NULL END,
  '${RUN_1}', g, uuidv7(),
  CASE WHEN g = 1 THEN 'github' ELSE 'slack' END,
  CASE WHEN g = 1 THEN 'github' ELSE 'slack' END,
  'integration_grant', 'access service',
  jsonb_build_object('service', CASE WHEN g = 1 THEN 'github' ELSE 'slack-' || g END, 'kind', 'integration', 'run_id', '${RUN_1}', 'call_number', g),
  'workspace', now() + interval '1 hour', 'pending', '', false, now(), now()
FROM generate_series(1, 1000) g;

-- Durable task + 500 decision calls for profile-switch check (KS5 Part B).
INSERT INTO fleet.durable_task_items
  (id, fleet_id, workspace_id, turn_id, binding_key, ordinal, binding_digest, action,
   durable_task_id, created_at, updated_at)
VALUES (
  '019b0000-0000-7000-8000-000000000701', '${FLEET_1}', '${WORKSPACE_ID}',
  (SELECT id FROM thread.turns WHERE thread_id = '${FLEET_1}' ORDER BY sequence LIMIT 1),
  '019b0000-0000-7000-8000-000000000701', 0, repeat('a', 64), 'new_work', '${TASK_1}', now(), now()
);
INSERT INTO fleet.durable_tasks
  (id, fleet_id, workspace_id, tenant_id, originating_durable_task_item_id, title,
   objective, questions, goal_digest, target, status, resource_version, generation,
   stop_generation, input_sequence, covered_input_sequence, effect_cursor,
   confirmed_effect_watermark, max_model_nanos, used_model_nanos, max_running_nanos,
   used_running_nanos, max_runs, used_runs, max_publications, used_publications,
   max_decision_calls, used_decision_calls, expires_at, created_at, updated_at)
VALUES (
  '${TASK_1}', '${FLEET_1}', '${WORKSPACE_ID}', '${TENANT_ID}',
  '019b0000-0000-7000-8000-000000000701', 'bench-task', 'obj', '[]'::jsonb, repeat('b', 64),
  '{"kind":"api_only"}'::jsonb, 'running', 1, 1, 0, 0, 0, 0, 0,
  100000000000, 0, 600000000000, 0, 10, 1, 10, 0, 1000, 500,
  now() + interval '1 hour', now(), now()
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
  (SELECT id FROM thread.turns WHERE thread_id = '${FLEET_1}' ORDER BY sequence LIMIT 1),
  '${FLEET_1}', '${WORKSPACE_ID}', '${TENANT_ID}', '${TASK_1}', 1, 1, uuidv7(), repeat('e', 64),
  uuidv7(),
  CASE WHEN g = 1 THEN '${ACTION_GROUP_1}'::uuid ELSE uuidv7() END,
  repeat('d', 60) || lpad(g::text, 4, '0'), 0, now() + interval '1 hour',
  'goal', 'completed', 'anthropic', 'bench-fleet-1', '{}'::jsonb, '${PLATFORM_MODEL_ID}',
  uuidv7(), '{}'::jsonb, '{}'::jsonb, g, 0, now(), now()
FROM generate_series(1, 500) g;
SQL
else
  cat >>"${TMP_DIR}/seed.sql" <<SQL
INSERT INTO fleet.approval_gates
  (id, fleet_id, workspace_id, turn_id, action_id,
   tool_name, action_name, gate_type, proposed_action, evidence, blast_radius, expires_at,
   status, detail, created_at, updated_at)
SELECT
  uuidv7(), '${FLEET_1}', '${WORKSPACE_ID}',
  (SELECT id FROM thread.turns WHERE thread_id = '${FLEET_1}' ORDER BY sequence LIMIT 1),
  uuidv7(),
  CASE WHEN g = 1 THEN 'github' ELSE 'slack' END,
  CASE WHEN g = 1 THEN 'github' ELSE 'slack' END,
  'integration_grant', 'access service',
  jsonb_build_object('service', CASE WHEN g = 1 THEN 'github' ELSE 'slack-' || g END, 'kind', 'integration', 'run_id', '${RUN_1}', 'call_number', g),
  'workspace', now() + interval '1 hour', 'pending', '', now(), now()
FROM generate_series(1, 1000) g;

INSERT INTO fleet.durable_task_items
  (id, fleet_id, workspace_id, turn_id, ordinal, plan_digest, action,
   source_start, source_end, durable_task_id, created_at, updated_at)
VALUES (
  '019b0000-0000-7000-8000-000000000701', '${FLEET_1}', '${WORKSPACE_ID}',
  (SELECT id FROM thread.turns WHERE thread_id = '${FLEET_1}' ORDER BY sequence LIMIT 1),
  0, repeat('a', 64), 'new_work', 0, 10, '${TASK_1}', now(), now()
);
INSERT INTO fleet.durable_tasks
  (id, fleet_id, workspace_id, tenant_id, originating_durable_task_item_id, title,
   objective, questions, goal_digest, target, status, resource_version, generation,
   stop_generation, input_sequence, covered_input_sequence, effect_cursor,
   confirmed_effect_watermark, max_model_nanos, used_model_nanos, max_running_nanos,
   used_running_nanos, max_runs, used_runs, max_publications, used_publications,
   max_decision_calls, used_decision_calls, expires_at, created_at, updated_at)
VALUES (
  '${TASK_1}', '${FLEET_1}', '${WORKSPACE_ID}', '${TENANT_ID}',
  '019b0000-0000-7000-8000-000000000701', 'bench-task', 'obj', '[]'::jsonb, repeat('b', 64),
  '{"kind":"api_only"}'::jsonb, 'running', 1, 1, 0, 0, 0, 0, 0,
  100000000000, 0, 600000000000, 0, 10, 1, 10, 0, 1000, 500,
  now() + interval '1 hour', now(), now()
);
INSERT INTO runner.decision_calls
  (id, original_runner_id, original_run_id, source_turn_id, fleet_id, workspace_id, tenant_id,
   durable_task_id, durable_task_generation, fencing_token, operation_id, request_digest,
   assessment_id, assessment_key, attempt_number, logical_expires_at,
   purpose, status, provider, fleet_name, profile_snapshot, platform_model_id,
   decision_revision_id, price_snapshot, context_snapshot, usage_sequence, reserved_nanos,
   created_at, updated_at)
SELECT
  uuidv7(), '${RUNNER_ID}', '${RUN_1}',
  (SELECT id FROM thread.turns WHERE thread_id = '${FLEET_1}' ORDER BY sequence LIMIT 1),
  '${FLEET_1}', '${WORKSPACE_ID}', '${TENANT_ID}', '${TASK_1}', 1, 1, uuidv7(), repeat('e', 64),
  uuidv7(),
  'goal:' || CASE WHEN g = 1 THEN '${ACTION_GROUP_1}' ELSE uuidv7()::text END || ':' || repeat('d', 60) || lpad(g::text, 4, '0'),
  0, now() + interval '1 hour',
  'goal', 'completed', 'anthropic', 'bench-fleet-1', '{}'::jsonb, '${PLATFORM_MODEL_ID}',
  uuidv7(), '{}'::jsonb, '{}'::jsonb, g, 0, now(), now()
FROM generate_series(1, 500) g;
SQL
fi

if [[ "$SCHEMA_MODE" == "after" ]]; then
  cat >>"${TMP_DIR}/seed.sql" <<SQL
-- Seed baseline usage line so billing trigger updates an existing daily/counter row.
INSERT INTO billing.usage_lines
  (id, run_id, seq, kind, tenant_id, workspace_id, fleet_id, fleet_name, turn_id,
   provider, model, posture, requested_at, input_token_count, cached_input_token_count,
   cache_write_token_count, cache_write_5m_token_count, cache_write_1h_token_count,
   output_token_count, runtime_ms, unpriced_token_count, charged_nanos, created_at)
VALUES (
  uuidv7(), '${RUN_1}', 0, 'model', '${TENANT_ID}', '${WORKSPACE_ID}', '${FLEET_1}',
  'bench-fleet-1',
  (SELECT id FROM thread.turns WHERE thread_id = '${FLEET_1}' ORDER BY sequence LIMIT 1),
  'anthropic', 'claude-sonnet', 'platform', now(), 100, 0, 0, 0, 0, 50, 0, 0, 1000, now()
);
SQL
else
  cat >>"${TMP_DIR}/seed.sql" <<SQL
INSERT INTO billing.usage_lines
  (id, work_type, work_id, run_id, seq, kind, tenant_id, workspace_id, fleet_id, fleet_name, turn_id,
   provider, model, posture, requested_at, input_token_count, cached_input_token_count,
   cache_write_token_count, cache_write_5m_token_count, cache_write_1h_token_count,
   output_token_count, runtime_ms, unpriced_token_count, charged_nanos, created_at)
VALUES (
  uuidv7(), 'fleet_run', '${RUN_1}', '${RUN_1}', 0, 'model', '${TENANT_ID}', '${WORKSPACE_ID}', '${FLEET_1}',
  'bench-fleet-1',
  (SELECT id FROM thread.turns WHERE thread_id = '${FLEET_1}' ORDER BY sequence LIMIT 1),
  'anthropic', 'claude-sonnet', 'platform', now(), 100, 0, 0, 0, 0, 50, 0, 0, 1000, now()
);
SQL
fi
cat >>"${TMP_DIR}/seed.sql" <<SQL
COMMIT;
ANALYZE;
SQL

psql "$BENCH_URL" -v ON_ERROR_STOP=1 -q -f "${TMP_DIR}/seed.sql"

# Helper: run one EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) over $ITERS iterations
# inside a rolled-back transaction (for DML safety) and compute P50/P95/P99 ms,
# shared buffer hits/reads, and plan summary.
RESULTS_FILE="${TMP_DIR}/results.jsonl"
: >"$RESULTS_FILE"

bench_query() {
  local name="$1" rts="$2" sql="$3"
  local samples="${TMP_DIR}/samples_${name}.txt"
  local plan_json="${TMP_DIR}/plan_${name}.json"
  : >"$samples"

  # 3 warmup runs + capture representative EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON).
  local i
  for i in 1 2 3; do
    psql "$BENCH_URL" -v ON_ERROR_STOP=1 -t -A -q -c \
      "BEGIN; EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) ${sql}; ROLLBACK;" >"$plan_json"
  done

  # Build one SQL batch for $ITERS timed iterations on a single persistent connection.
  local batch="${TMP_DIR}/batch_${name}.sql"
  : >"$batch"
  for ((i = 1; i <= ITERS; i++)); do
    printf 'BEGIN;\nEXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) %s;\nROLLBACK;\n' "$sql" >>"$batch"
  done

  psql "$BENCH_URL" -v ON_ERROR_STOP=1 -t -A -q -f "$batch" \
    | jq -r '.[0] | ((."Planning Time" // 0) + (."Execution Time" // 0))' \
    | sort -n >"$samples"

  local count
  count="$(wc -l <"$samples" | awk '{print $1}')"
  local p50 p95 p99 hits reads node rows
  p50="$(awk -v n="$count" 'NR==int((n+1)*0.50){printf "%.3f", $1; exit}' "$samples")"
  p95="$(awk -v n="$count" 'NR==int((n*0.95)+0.999){printf "%.3f", $1; exit}' "$samples")"
  p99="$(awk -v n="$count" 'NR==int((n*0.99)+0.999){printf "%.3f", $1; exit}' "$samples")"
  hits="$(jq -r '.[0].Plan."Shared Hit Blocks" // 0' "$plan_json")"
  reads="$(jq -r '.[0].Plan."Shared Read Blocks" // 0' "$plan_json")"
  rows="$(jq -r '.[0].Plan."Actual Rows" // 0' "$plan_json")"
  node="$(jq -r '.[0].Plan | [recurse(.Plans[]?) | (."Node Type" + (if ."Index Name" then "(" + ."Index Name" + ")" else "" end))] | join(" -> ")' "$plan_json")"

  jq -n \
    --arg name "$name" \
    --arg schema_mode "$SCHEMA_MODE" \
    --argjson rts "$rts" \
    --argjson p50_ms "$p50" \
    --argjson p95_ms "$p95" \
    --argjson p99_ms "$p99" \
    --argjson shared_hit "$hits" \
    --argjson shared_read "$reads" \
    --argjson actual_rows "$rows" \
    --arg plan "$node" \
    '{name:$name, schema_mode:$schema_mode, round_trips:$rts, p50_ms:$p50_ms, p95_ms:$p95_ms, p99_ms:$p99_ms, shared_hit:$shared_hit, shared_read:$shared_read, actual_rows:$actual_rows, plan:$plan}' \
    >>"$RESULTS_FILE"
}

COVERED_SEQ="$(psql "$BENCH_URL" -t -A -c \
  "SELECT (document->>'covered_through')::bigint FROM thread.compactions WHERE thread_id = '${FLEET_1}';")"

# Q1: Chat history read (compaction-filtered vs full-thread scan).
if [[ "$SCHEMA_MODE" == "after" ]]; then
  bench_query "q1_chat_history_load" 1 \
    "SELECT id, sequence, actor, kind, answer_text FROM thread.turns WHERE thread_id = '${FLEET_1}' AND settled_at IS NOT NULL AND sequence > ${COVERED_SEQ} ORDER BY sequence ASC LIMIT 100"
  bench_query "q1b_tool_calls_batch" 1 \
    "SELECT turn_id, sequence, tool, status FROM thread.items WHERE fleet_id = '${FLEET_1}' AND turn_id = ANY(ARRAY(SELECT id FROM thread.turns WHERE thread_id = '${FLEET_1}' AND settled_at IS NOT NULL AND sequence > ${COVERED_SEQ} ORDER BY sequence ASC LIMIT 100)) ORDER BY turn_id, sequence"
else
  bench_query "q1_chat_history_load" 1 \
    "SELECT id, sequence, actor, kind, answer_text FROM thread.turns WHERE thread_id = '${FLEET_1}' AND settled_at IS NOT NULL ORDER BY sequence ASC LIMIT 100"
  bench_query "q1b_tool_calls_single_turn" 99 \
    "SELECT turn_id, sequence, tool, status FROM thread.items WHERE fleet_id = '${FLEET_1}' AND turn_id = (SELECT id FROM thread.turns WHERE thread_id = '${FLEET_1}' AND settled_at IS NOT NULL ORDER BY sequence ASC LIMIT 1) ORDER BY sequence"
fi

# Q2: Ledger candidate selection (materialized host + typed tenant_model_id vs subquery + text model_ref).
if [[ "$SCHEMA_MODE" == "after" ]]; then
  bench_query "q2_ledger_candidates" 1 \
    "WITH host AS MATERIALIZED (SELECT id, platform_owned, tenant_id, COALESCE(ARRAY(SELECT jsonb_array_elements_text(labels)), '{}'::text[]) AS tags FROM runner.runners WHERE id = '${RUNNER_ID}' AND cordon_reason IS NULL) SELECT f.id, f.workspace_id, f.tenant_model_id FROM fleet.fleets f CROSS JOIN host WHERE f.status = 'active' AND (host.platform_owned OR host.tenant_id = f.tenant_id) AND (SELECT true FROM thread.turns u WHERE u.thread_id = f.id AND u.settled_at IS NULL LIMIT 1) AND f.required_tags <@ host.tags"
else
  bench_query "q2_ledger_candidates" 1 \
    "SELECT f.id, f.workspace_id, f.model_ref FROM fleet.fleets f JOIN runner.runners r ON r.id = '${RUNNER_ID}' AND r.cordon_reason IS NULL WHERE f.status = 'active' AND (r.platform_owned OR r.tenant_id = f.tenant_id) AND EXISTS (SELECT 1 FROM thread.turns u WHERE u.thread_id = f.id AND u.settled_at IS NULL) AND f.required_tags <@ (SELECT COALESCE(ARRAY(SELECT jsonb_array_elements_text(r2.labels)), '{}'::text[]) FROM runner.runners r2 WHERE r2.id = '${RUNNER_ID}')"
fi

# Q3: Open approval gate lookup by grant (indexed UUID vs JSONB text).
if [[ "$SCHEMA_MODE" == "after" ]]; then
  bench_query "q3_open_approval_gate" 1 \
    "SELECT id, action_id, call_run_id, call_number FROM fleet.approval_gates WHERE grant_id = '${GRANT_1}' AND resolved_at IS NULL"
else
  bench_query "q3_open_approval_gate" 1 \
    "SELECT id, action_id, evidence->>'run_id', evidence->>'call_number' FROM fleet.approval_gates WHERE fleet_id = '${FLEET_1}' AND resolved_at IS NULL AND evidence->>'service' = 'github' AND evidence->>'kind' = 'integration'"
fi

# Q4: Billing 20-line batch insert + counter tuple updates.
if [[ "$SCHEMA_MODE" == "after" ]]; then
  BILLING_BATCH_SQL="INSERT INTO billing.usage_lines (id, run_id, seq, kind, tenant_id, workspace_id, fleet_id, fleet_name, turn_id, provider, model, posture, requested_at, input_token_count, cached_input_token_count, cache_write_token_count, cache_write_5m_token_count, cache_write_1h_token_count, output_token_count, runtime_ms, unpriced_token_count, charged_nanos, created_at) SELECT uuidv7(), '${RUN_1}', g, 'model', '${TENANT_ID}', '${WORKSPACE_ID}', '${FLEET_1}', 'bench-fleet-1', (SELECT id FROM thread.turns WHERE thread_id = '${FLEET_1}' ORDER BY sequence LIMIT 1), 'anthropic', 'claude-sonnet', 'platform', now(), 10, 0, 0, 0, 0, 5, 0, 0, 10, now() FROM generate_series(100, 119) g"
else
  BILLING_BATCH_SQL="INSERT INTO billing.usage_lines (id, work_type, work_id, run_id, seq, kind, tenant_id, workspace_id, fleet_id, fleet_name, turn_id, provider, model, posture, requested_at, input_token_count, cached_input_token_count, cache_write_token_count, cache_write_5m_token_count, cache_write_1h_token_count, output_token_count, runtime_ms, unpriced_token_count, charged_nanos, created_at) SELECT uuidv7(), 'fleet_run', '${RUN_1}', '${RUN_1}', g, 'model', '${TENANT_ID}', '${WORKSPACE_ID}', '${FLEET_1}', 'bench-fleet-1', (SELECT id FROM thread.turns WHERE thread_id = '${FLEET_1}' ORDER BY sequence LIMIT 1), 'anthropic', 'claude-sonnet', 'platform', now(), 10, 0, 0, 0, 0, 5, 0, 0, 10, now() FROM generate_series(100, 119) g"
fi
bench_query "q4_billing_20_lines_insert" 1 "$BILLING_BATCH_SQL"

COUNTER_TUPLES_UPDATED="$(psql "$BENCH_URL" -v ON_ERROR_STOP=1 -q -t -A -c "
BEGIN;
${BILLING_BATCH_SQL};
SELECT pg_stat_get_xact_tuples_updated('fleet.activity_counters'::regclass);
ROLLBACK;" | awk '/^[0-9]+$/ {v=$1} END {print v+0}')"

# Q5: Run lease renewal (50 renewals -> measure real n_tup_hot_upd on thread.runs).
bench_query "q5_run_lease_renewal" 1 \
  "UPDATE thread.runs SET run_expires_at = now() + interval '5 minutes', updated_at = now() WHERE id = '${RUN_1}' AND runner_id = '${RUNNER_ID}' AND status = 'active'"
HOT_BEFORE="$(psql "$BENCH_URL" -q -t -A -c \
  "SELECT pg_stat_force_next_flush(); SELECT COALESCE(n_tup_hot_upd, 0) FROM pg_stat_user_tables WHERE schemaname='thread' AND relname='runs';" | awk '/^[0-9]+$/ {v=$1} END {print v+0}')"
for ((r = 1; r <= 50; r++)); do
  psql "$BENCH_URL" -v ON_ERROR_STOP=1 -q -c \
    "UPDATE thread.runs SET run_expires_at = now() + interval '5 minutes', updated_at = now() WHERE id = '${RUN_1}' AND runner_id = '${RUNNER_ID}' AND status = 'active';"
done
HOT_AFTER="$(psql "$BENCH_URL" -q -t -A -c \
  "SELECT pg_stat_force_next_flush(); SELECT COALESCE(n_tup_hot_upd, 0) FROM pg_stat_user_tables WHERE schemaname='thread' AND relname='runs';" | awk '/^[0-9]+$/ {v=$1} END {print v+0}')"
RUN_HOT_DELTA=$((HOT_AFTER - HOT_BEFORE))

# Q6: Workspace cascade delete (memory.entries + fleets + gates + checkpoints via indexed FKs).
bench_query "q6_workspace_cascade_delete" 1 \
  "DELETE FROM identity.workspaces WHERE id = '${WORKSPACE_ID}'"

# Q7: Decision profile-switch lookup (indexed UUID equality vs LIKE prefix).
if [[ "$SCHEMA_MODE" == "after" ]]; then
  bench_query "q7_decision_profile_switch" 1 \
    "SELECT id FROM runner.decision_calls WHERE durable_task_id = '${TASK_1}' AND durable_task_generation = 1 AND action_group_id = '${ACTION_GROUP_1}' LIMIT 1"
else
  bench_query "q7_decision_profile_switch" 1 \
    "SELECT id FROM runner.decision_calls WHERE durable_task_id = '${TASK_1}' AND durable_task_generation = 1 AND assessment_key LIKE 'goal:${ACTION_GROUP_1}:%' LIMIT 1"
fi

# Q8: Vault secret delete (1 RT FK vs manual lock protocol).
bench_query "q8_vault_secret_delete" 1 \
  "DELETE FROM vault.secrets WHERE id = '${UNUSED_SECRET_ID}' AND workspace_id = '${WORKSPACE_ID}'"

# Q9: Identity member workspace authorization (single membership lookup vs users+memberships OR).
if [[ "$SCHEMA_MODE" == "after" ]]; then
  bench_query "q9_identity_member_access" 1 \
    "SELECT m.tenant_id FROM identity.memberships m JOIN identity.workspaces w ON w.tenant_id = m.tenant_id WHERE m.user_id = '${USER_ID}' AND w.id = '${WORKSPACE_ID}' LIMIT 1"
else
  bench_query "q9_identity_member_access" 1 \
    "SELECT w.tenant_id FROM identity.workspaces w WHERE w.id = '${WORKSPACE_ID}' AND (EXISTS (SELECT 1 FROM identity.memberships m WHERE m.tenant_id = w.tenant_id AND m.user_id = '${USER_ID}') OR EXISTS (SELECT 1 FROM identity.users u WHERE u.id = '${USER_ID}' AND u.tenant_id = w.tenant_id)) LIMIT 1"
fi

# Emit JSON artifact and human-readable Markdown table.
jq -s \
  --arg schema_mode "$SCHEMA_MODE" \
  --argjson fleets "$FLEETS" \
  --argjson messages_per_fleet "$MESSAGES" \
  --argjson iters "$ITERS" \
  --argjson billing_counter_tuples_updated "$COUNTER_TUPLES_UPDATED" \
  --argjson run_renewal_hot_updates_of_50 "$RUN_HOT_DELTA" \
  '{
    schema_mode: $schema_mode,
    fleets: $fleets,
    messages_per_fleet: $messages_per_fleet,
    iters: $iters,
    billing_counter_tuples_updated_for_20_lines: $billing_counter_tuples_updated,
    run_renewal_hot_updates_of_50: $run_renewal_hot_updates_of_50,
    queries: .
  }' "$RESULTS_FILE" >"$OUT_JSON"

echo ""
echo "| Query | RTs | P50 (ms) | P95 (ms) | P99 (ms) | Shared Hit | Shared Read | Rows | Plan |"
echo "|---|---:|---:|---:|---:|---:|---:|---:|---|"
jq -r '.queries[] | "| `\(.name)` | \(.round_trips) | \(.p50_ms) | \(.p95_ms) | \(.p99_ms) | \(.shared_hit) | \(.shared_read) | \(.actual_rows) | `\(.plan)` |"' "$OUT_JSON"
echo ""
echo "billing_counter_tuples_updated_for_20_lines=${COUNTER_TUPLES_UPDATED}"
echo "run_renewal_hot_updates_of_50=${RUN_HOT_DELTA}"
echo "artifact=${OUT_JSON}"
