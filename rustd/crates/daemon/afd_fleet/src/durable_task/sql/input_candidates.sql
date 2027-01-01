SELECT t.id, t.title, t.status AS state, t.generation,
       t.target::text AS target,
       (t.wait_state->'checks')::text AS wait_checks,
       pub.commit_oid AS last_commit,
       last_turn.answer_text AS last_answer,
       EXISTS (
           SELECT 1
           FROM runner.checkpoints rc
           WHERE rc.id = t.checkpoint_id
             AND rc.durable_task_id = t.id
             AND rc.workspace_id = t.workspace_id
             AND rc.ready_at IS NOT NULL
             AND rc.abandoned_at IS NULL
       ) AS checkpoint_available
FROM fleet.tasks t
LEFT JOIN LATERAL (
    SELECT e.commit_oid
    FROM fleet.task_commits e
    WHERE e.durable_task_id = t.id AND e.fleet_id = t.fleet_id
      AND e.workspace_id = t.workspace_id AND e.status = $3
    ORDER BY e.ordinal DESC LIMIT 1
) pub ON true
LEFT JOIN LATERAL (
    SELECT tr.answer_text
    FROM loops.done_turns tr
    WHERE tr.fleet_id = t.fleet_id AND tr.workspace_id = t.workspace_id
      AND tr.durable_task_id = t.id AND tr.answer_text IS NOT NULL
    ORDER BY tr.sequence DESC LIMIT 1
) last_turn ON true
WHERE t.fleet_id = $1 AND t.workspace_id = $2 AND t.terminal_at IS NULL
ORDER BY t.created_at DESC, t.id DESC
