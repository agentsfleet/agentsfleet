INSERT INTO memory.ingest_jobs (
    id,
    fleet_id,
    workspace_id,
    turn_id,
    payload_json,
    attempt_count,
    next_attempt_at,
    created_at,
    updated_at
)
VALUES ($1, $2, $3, $4, $5, 0, $6, $6, $6)
ON CONFLICT (fleet_id, turn_id) DO NOTHING
