//! The runner and thread distribution for the generic park plan.

/// Runners, a fleet per thread, and the threads, dealt round the runners, every
/// `$5`th parked: `$1` tenant, `$2` instant, `$3` runners, `$4` threads each, and
/// each fleet using the network policy in `$6`. The remaining parameters give runner and fleet status,
/// lane type and idle status.
pub(super) const SEED_SPREAD: &str = "
WITH workspace AS (
    INSERT INTO identity.workspaces (id, tenant_id, name, created_at)
    VALUES (uuidv7(), $1, 'park-plan', $2)
    RETURNING id
), runners AS (
    INSERT INTO runner.runners
      (id, host_id, token_hash, sandbox_tier, status, labels, network_policy,
       registry_allowlist, worker_count, last_seen_at, run_version, durable_tasks_enabled,
       created_at, updated_at, platform_owned)
    SELECT uuidv7(), 'park-plan-' || r, 'park-plan-' || r, 'firecracker', $7,
           '[]'::jsonb, 'deny_all_egress', '[]'::jsonb, 1, $2, 0, true, $2, $2, true
      FROM generate_series(1, $3) r
    RETURNING id
), ranked AS (
    SELECT id, row_number() OVER (ORDER BY id) - 1 AS rank FROM runners
), fleets AS (
    INSERT INTO fleet.fleets
      (id, workspace_id, tenant_id, name, status, tenant_model_id, http_egress, package_domains,
       required_tags, memory_reads_workspace, memory_publishes_workspace, resource_version,
       created_at, updated_at)
    SELECT uuidv7(), workspace.id, $1, 'park-plan-' || f, $8, NULL, $6, false, '{}',
           false, false, 1, $2, $2
      FROM workspace, generate_series(1, $3 * $4) f
    RETURNING id, workspace_id, tenant_id
), threads AS (
    SELECT id, workspace_id, tenant_id, row_number() OVER (ORDER BY id) - 1 AS n FROM fleets
), inserted_threads AS (
    INSERT INTO loops.threads
      (id, workspace_id, fleet_id, tenant_id, thread_type, status, last_runner_id,
       fencing_token, run_expires_at, created_at, updated_at)
    SELECT threads.id, threads.workspace_id, threads.id, threads.tenant_id, $9, $10,
           ranked.id, 1, $2, $2, $2
      FROM threads JOIN ranked ON ranked.rank = threads.n % $3
    RETURNING id, last_runner_id
)
INSERT INTO runner.parks
  (thread_id, runner_id, expires_at, created_at, updated_at)
SELECT t.id, t.last_runner_id, $2 + interval '1 millisecond', $2, $2
  FROM inserted_threads t
  JOIN threads th ON th.id = t.id
 WHERE (th.n / $3) % $5 = 0";
