-- A new fleet and its chat lane commit together: every turn names its lane, so the lane
-- exists before the first message.
--
-- $1 id · $2 workspace · $3 tenant · $4 name · $5 status · $6 model · $7 HTTP egress ·
-- $8 package domains · $9 resource version · $10 thread_type ('chat') · $11 lane_status ('idle') · $12 effort override
WITH fleet AS (
    INSERT INTO fleet.fleets
        (id, workspace_id, tenant_id, name, status, tenant_model_id, http_egress, package_domains,
         required_tags, memory_reads_workspace, memory_publishes_workspace, resource_version,
         created_at, updated_at, reasoning_effort)
    VALUES ($1, $2, $3, $4, $5, $6, $7, $8,
            ARRAY[]::text[], false, false, $9, now(), now(), $12)
    ON CONFLICT (workspace_id, name) DO NOTHING
    RETURNING id, workspace_id, tenant_id, created_at
), lane AS (
    INSERT INTO loops.threads
        (id, workspace_id, fleet_id, tenant_id, thread_type, status, fencing_token,
         run_expires_at, created_at, updated_at)
    SELECT id, workspace_id, id, tenant_id, $10, $11, 0,
           clock_timestamp() - interval '1 millisecond', created_at, created_at
      FROM fleet
    RETURNING id
)
SELECT id FROM lane
