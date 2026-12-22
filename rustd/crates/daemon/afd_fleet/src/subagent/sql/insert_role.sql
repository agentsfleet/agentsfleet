-- Persists a reusable custom subagent role scoped to one root conversation thread.
INSERT INTO loops.subagent_roles
    (id, root_thread_id, name, description, system_prompt, created_at, updated_at)
VALUES ($1::uuid, $2::uuid, $3::text, $4::text, $5::text, now(), now())
RETURNING id
