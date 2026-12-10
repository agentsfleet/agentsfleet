-- Persists a reusable custom subagent role scoped to one root conversation lane.
INSERT INTO exec.subagent_roles
    (id, workspace_id, fleet_id, root_lane_id, name, description, system_prompt,
     write_tools, mcp_tools, subagent_tools, created_at, updated_at)
VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::text, $6::text, $7::text,
        $8::boolean, $9::boolean, $10::boolean, now(), now())
RETURNING id
