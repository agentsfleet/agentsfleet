WITH fleet AS (
    INSERT INTO fleet.fleets (id, workspace_id, tenant_id, name, status, tenant_model_id, http_egress, package_domains, required_tags, memory_reads_workspace, memory_publishes_workspace, resource_version, created_at, updated_at)
    VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9::text[], $10, $11, $12, coalesce($13::timestamptz, now()), coalesce($14::timestamptz, $13::timestamptz, now()))
    RETURNING id, workspace_id, tenant_id, created_at
)
-- Every inbox/message turn names its lane, so a fleet's chat lane is written with it.
INSERT INTO loops.threads
    (id, workspace_id, fleet_id, tenant_id, thread_type, status, fencing_token,
     run_expires_at, created_at, updated_at)
SELECT id, workspace_id, id, tenant_id, $15, $16, 0,
       clock_timestamp() - interval '1 millisecond', created_at, created_at
FROM fleet
