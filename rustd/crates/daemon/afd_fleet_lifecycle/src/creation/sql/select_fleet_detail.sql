-- Single-round-trip read-only fleet detail fold over one consistent MVCC snapshot:
--   1. `fleet.fleets` + `fleet.activity_counters` + open `fleet.approvals` count
--   2. `fleet.triggers` (oldest first: `created_at ASC, id ASC`)
--   3. `fleet.access_restrictions` + open `fleet.approvals` gate (newest first: `created_at DESC, id DESC`)
--   4. `fleet.repositories` (oldest first: `created_at ASC, id ASC`)
--
-- Explicit typed nullable columns decoded into a named `FromRow` struct (`SQL-ROW`);
-- zero `jsonb_agg` / `to_jsonb`, zero hardcoded domain strings (`$3..$6` bind discriminators).
-- When `($1, $2)` matches no row in `fleet.fleets`, `target_fleet` is empty and all four
-- branches emit 0 rows -> 404.
--
-- $1 fleet_id · $2 workspace_id ·
-- $3..$6 row_kind discriminators (fleet, trigger, restriction, repository)
WITH target_fleet AS MATERIALIZED (
    SELECT f.id,
           f.workspace_id,
           f.name,
           f.status,
           f.tenant_model_id,
           f.reasoning_effort,
           f.http_egress,
           f.package_domains,
           f.resource_version,
           f.created_at,
           f.updated_at,
           f.memory_reads_workspace,
           f.memory_publishes_workspace
    FROM fleet.fleets AS f
    WHERE f.id = $1 AND f.workspace_id = $2
),
detail AS (
    SELECT
        $3::text AS row_kind,
        NULL::timestamptz(3) AS sort_at_asc,
        NULL::uuid AS sort_id_asc,
        NULL::timestamptz(3) AS sort_at_desc,
        NULL::uuid AS sort_id_desc,
        f.id AS fleet_id,
        f.name AS fleet_name,
        f.status AS fleet_status,
        f.tenant_model_id,
        f.reasoning_effort,
        f.http_egress,
        f.package_domains,
        f.resource_version,
        f.created_at AS fleet_created_at,
        f.updated_at AS fleet_updated_at,
        f.memory_reads_workspace,
        f.memory_publishes_workspace,
        COALESCE(c.event_count, 0) AS events_processed,
        COALESCE(c.budget_used_nanos, 0) AS budget_used_nanos,
        (SELECT count(*) FROM fleet.approvals AS g
          WHERE g.fleet_id = f.id AND g.resolved_at IS NULL) AS pending_approvals,
        NULL::uuid AS item_id,
        NULL::timestamptz(3) AS item_created_at,
        NULL::text AS trigger_type,
        NULL::text AS trigger_source,
        NULL::text[] AS trigger_events,
        NULL::text[] AS trigger_repositories,
        NULL::text AS verifier_scheme,
        NULL::text AS verifier_header,
        NULL::text AS secret_name,
        NULL::text AS channel,
        NULL::text AS resource_namespace,
        NULL::text AS resource_name,
        NULL::uuid AS pending_gate_id,
        NULL::text AS repo_provider,
        NULL::text AS repo_repository,
        NULL::text AS repo_base_branch
    FROM target_fleet AS f
    LEFT JOIN fleet.activity_counters AS c ON c.fleet_id = f.id

    UNION ALL

    SELECT
        $4::text AS row_kind,
        t.created_at AS sort_at_asc,
        t.id AS sort_id_asc,
        NULL::timestamptz(3) AS sort_at_desc,
        NULL::uuid AS sort_id_desc,
        NULL::uuid,
        NULL::text,
        NULL::text,
        NULL::uuid,
        NULL::text AS reasoning_effort,
        NULL::text,
        NULL::boolean,
        NULL::bigint,
        NULL::timestamptz(3),
        NULL::timestamptz(3),
        NULL::boolean,
        NULL::boolean,
        NULL::bigint,
        NULL::bigint,
        NULL::bigint,
        t.id AS item_id,
        t.created_at AS item_created_at,
        t.trigger_type,
        t.source AS trigger_source,
        t.events AS trigger_events,
        t.repositories AS trigger_repositories,
        t.verifier_scheme,
        t.verifier_header,
        t.secret_name,
        t.channel,
        NULL::text,
        NULL::text,
        NULL::uuid,
        NULL::text,
        NULL::text,
        NULL::text
    FROM target_fleet AS f
    JOIN fleet.triggers AS t
      ON t.fleet_id = f.id AND t.workspace_id = f.workspace_id

    UNION ALL

    SELECT
        $5::text AS row_kind,
        NULL::timestamptz(3) AS sort_at_asc,
        NULL::uuid AS sort_id_asc,
        r.created_at AS sort_at_desc,
        r.id AS sort_id_desc,
        NULL::uuid,
        NULL::text,
        NULL::text,
        NULL::uuid,
        NULL::text AS reasoning_effort,
        NULL::text,
        NULL::boolean,
        NULL::bigint,
        NULL::timestamptz(3),
        NULL::timestamptz(3),
        NULL::boolean,
        NULL::boolean,
        NULL::bigint,
        NULL::bigint,
        NULL::bigint,
        r.id AS item_id,
        r.created_at AS item_created_at,
        NULL::text,
        NULL::text,
        NULL::text[],
        NULL::text[],
        NULL::text,
        NULL::text,
        NULL::text,
        NULL::text,
        r.resource_namespace,
        r.resource_name,
        open_card.id AS pending_gate_id,
        NULL::text,
        NULL::text,
        NULL::text
    FROM target_fleet AS f
    JOIN fleet.access_restrictions AS r ON r.fleet_id = f.id
    LEFT JOIN fleet.approvals AS open_card
           ON open_card.fleet_id = r.fleet_id
          AND open_card.resource_namespace = r.resource_namespace
          AND open_card.resource_name = r.resource_name
          AND open_card.resolved_at IS NULL

    UNION ALL

    SELECT
        $6::text AS row_kind,
        repo.created_at AS sort_at_asc,
        repo.id AS sort_id_asc,
        NULL::timestamptz(3) AS sort_at_desc,
        NULL::uuid AS sort_id_desc,
        NULL::uuid,
        NULL::text,
        NULL::text,
        NULL::uuid,
        NULL::text AS reasoning_effort,
        NULL::text,
        NULL::boolean,
        NULL::bigint,
        NULL::timestamptz(3),
        NULL::timestamptz(3),
        NULL::boolean,
        NULL::boolean,
        NULL::bigint,
        NULL::bigint,
        NULL::bigint,
        repo.id AS item_id,
        repo.created_at AS item_created_at,
        NULL::text,
        NULL::text,
        NULL::text[],
        NULL::text[],
        NULL::text,
        NULL::text,
        NULL::text,
        NULL::text,
        NULL::text,
        NULL::text,
        NULL::uuid,
        repo.provider AS repo_provider,
        repo.repository AS repo_repository,
        repo.base_branch AS repo_base_branch
    FROM target_fleet AS f
    JOIN fleet.repositories AS repo ON repo.fleet_id = f.id
)
SELECT
    row_kind,
    fleet_id,
    fleet_name,
    fleet_status,
    tenant_model_id,
    reasoning_effort,
    http_egress,
    package_domains,
    resource_version,
    fleet_created_at,
    fleet_updated_at,
    memory_reads_workspace,
    memory_publishes_workspace,
    events_processed,
    budget_used_nanos,
    pending_approvals,
    item_id,
    item_created_at,
    trigger_type,
    trigger_source,
    trigger_events,
    trigger_repositories,
    verifier_scheme,
    verifier_header,
    secret_name,
    channel,
    resource_namespace,
    resource_name,
    pending_gate_id,
    repo_provider,
    repo_repository,
    repo_base_branch
FROM detail
ORDER BY
    row_kind ASC,
    sort_at_asc ASC NULLS LAST,
    sort_id_asc ASC NULLS LAST,
    sort_at_desc DESC NULLS LAST,
    sort_id_desc DESC NULLS LAST
