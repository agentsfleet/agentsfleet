-- Opens a child `loops.threads` row and queues its initial prompt in `loops.active_turns`
-- atomically under the caller's locked root and parent lanes.
WITH inserted_lane AS (
    INSERT INTO loops.threads
        (id, workspace_id, fleet_id, tenant_id, parent_thread_id, thread_type,
         role_name, model_override, workspace_mode, status, fencing_token,
         run_expires_at, head_checkpoint_id, ready_at, subagent_spec,
         created_at, updated_at)
    VALUES ($1::uuid, $2::uuid, $3::uuid, $4::uuid, $5::uuid, $6::text,
            $7::text, $8::text, $9::text, $10::text, 0,
            now() - interval '1 millisecond', $11::uuid, now(), $12::jsonb,
            now(), now())
    RETURNING id
), inserted_inbox AS (
    INSERT INTO loops.active_turns
        (id, thread_id, fleet_id, workspace_id, kind, actor, status,
         producer, payload_digest, request_json, created_at, updated_at)
    SELECT $13::uuid, il.id, $3::uuid, $2::uuid, $14::text, $15::text, $16::text,
           $18::text, encode(sha256(convert_to($17::jsonb::text, 'UTF8')), 'hex'),
           $17::jsonb, now(), now()
      FROM inserted_lane il
    RETURNING id
)
SELECT il.id AS thread_id, ii.id AS turn_id
  FROM inserted_lane il
  CROSS JOIN inserted_inbox ii
