-- Targeted lane assignment used by recovery passes and lapsed-lane fallback.
-- Locks `loops.threads`, opens its oldest `loops.active_turns` turn, and reaps any lapsed predecessor attempt.
WITH fleet AS MATERIALIZED (
  SELECT f.id, f.workspace_id, f.tenant_id, f.name, f.status, f.tenant_model_id, f.reasoning_effort, f.http_egress,
         f.package_domains, f.memory_reads_workspace, f.memory_publishes_workspace,
         placed.run_version AS host_run_version
  FROM fleet.fleets f
  JOIN runner.runners placed ON placed.id = $2
  WHERE f.id = $1 AND f.status = $11
    AND ($29::bigint IS NULL OR (placed.run_version = $29 AND placed.connection_id = $21))
    AND (placed.platform_owned OR placed.tenant_id = f.tenant_id)
    AND f.required_tags <@ (
      CASE WHEN jsonb_typeof(placed.labels) = 'array'
           THEN COALESCE(ARRAY(SELECT jsonb_array_elements_text(placed.labels)), '{}'::text[])
           ELSE '{}'::text[]
      END
    )
  FOR KEY SHARE OF f, placed
), locked_lane AS MATERIALIZED (
  SELECT s.id, s.thread_type, s.status, s.active_run_id
  FROM fleet f
  JOIN loops.threads s ON s.id = COALESCE($15::uuid, $1) AND s.fleet_id = f.id
  FOR NO KEY UPDATE OF s SKIP LOCKED
), instant AS MATERIALIZED (
  SELECT clock_timestamp() AS checked_at FROM (SELECT count(*) FROM locked_lane) locked
), prior_park AS MATERIALIZED (
  SELECT pk.expires_at > instant.checked_at AS parked,
         pk.runner_id AS keeper
  FROM runner.parks pk, instant
  WHERE pk.thread_id = $1 AND $15::uuid IS NULL
), won_lane AS (
  INSERT INTO loops.threads AS s
    (id, workspace_id, fleet_id, tenant_id, thread_type, status, last_runner_id,
     fencing_token, run_expires_at, active_connection_id, ready_at, created_at, updated_at)
  SELECT COALESCE($15::uuid, $1), f.workspace_id, f.id, f.tenant_id,
         CASE WHEN $15::uuid IS NULL THEN $22 ELSE $23 END,
         $24, $2, 1,
         COALESCE(
           (SELECT c.heartbeat_expires_at FROM runner.connections c
             WHERE c.id = $21::uuid AND c.closed_at IS NULL),
           instant.checked_at + $3::interval
         ),
         $21::uuid, NULL, now(), now()
  FROM instant
  CROSS JOIN fleet f
  WHERE EXISTS (SELECT 1 FROM runner.runners host WHERE host.id = $2 AND host.cordon IS NULL)
    AND ($21::uuid IS NULL OR EXISTS (
          SELECT 1 FROM runner.connections c
          WHERE c.id = $21::uuid AND c.closed_at IS NULL AND c.heartbeat_expires_at > instant.checked_at
        ))
    AND ($15::uuid IS NULL
         OR EXISTS (
           SELECT 1 FROM loops.active_turns a
           WHERE a.fleet_id = $1 AND a.durable_task_id = $15::uuid
         )
         OR EXISTS (
           SELECT 1 FROM locked_lane ll
           WHERE ll.thread_type <> $22 AND ll.thread_type <> $23 AND ll.status <> 'cancelled'
         ))
    AND (EXISTS (SELECT 1 FROM locked_lane)
         OR NOT EXISTS (SELECT 1 FROM loops.threads WHERE id = COALESCE($15::uuid, $1)))
  ON CONFLICT (id) DO UPDATE
    SET last_runner_id = EXCLUDED.last_runner_id,
        fencing_token = s.fencing_token + 1,
        run_expires_at = EXCLUDED.run_expires_at,
        active_connection_id = $21::uuid,
        active_run_id = NULL,
        status = $24,
        ready_at = NULL,
        updated_at = now()
    WHERE (CASE
             WHEN s.active_connection_id IS NULL THEN s.run_expires_at
             ELSE COALESCE(
               (SELECT CASE WHEN c.closed_at IS NULL THEN c.heartbeat_expires_at
                            ELSE LEAST(c.closed_at, c.heartbeat_expires_at) END
                  FROM runner.connections c WHERE c.id = s.active_connection_id),
               s.run_expires_at
             )
           END) < (SELECT checked_at FROM instant)
      AND (s.thread_type IN ($22, $23) OR s.status <> 'cancelled')
      AND ($15::uuid IS NOT NULL
           OR NOT COALESCE((SELECT parked FROM prior_park), false)
           OR (SELECT keeper FROM prior_park) = $2
           OR NOT EXISTS (
             SELECT 1 FROM runner.runners r
             WHERE r.id = (SELECT keeper FROM prior_park)
               AND r.last_seen_at > (SELECT checked_at FROM instant) - $4::interval
               AND r.status = $5 AND r.degraded_reason IS NULL))
  RETURNING s.id, s.thread_type, s.parent_thread_id, s.role_name, s.model_override,
            s.workspace_mode, s.subagent_spec, s.fencing_token, s.run_expires_at
), cleared_park AS (
  DELETE FROM runner.parks pk
  WHERE pk.thread_id = $1 AND $15::uuid IS NULL
    AND EXISTS (SELECT 1 FROM won_lane)
    AND (pk.runner_id <> $2 OR pk.expires_at <= (SELECT checked_at FROM instant))
), first_head AS MATERIALIZED (
  SELECT a.id, a.durable_task_id, host.platform_owned AS host_platform
  FROM loops.active_turns a
  JOIN fleet f ON f.id = a.fleet_id AND f.workspace_id = a.workspace_id
  JOIN runner.runners host ON host.id = $2
  WHERE a.thread_id = COALESCE($15::uuid, $1) AND host.cordon IS NULL
    AND (($15::uuid IS NULL AND a.durable_task_id IS NULL AND a.durable_task_generation IS NULL)
         OR ($15::uuid IS NOT NULL AND a.durable_task_id IS NULL AND a.durable_task_generation IS NULL
             AND EXISTS (
               SELECT 1 FROM locked_lane ll
               WHERE ll.thread_type <> $22 AND ll.thread_type <> $23 AND ll.status <> 'cancelled'
             ))
         OR ($15::uuid IS NOT NULL AND a.durable_task_id = $15::uuid AND EXISTS (
           SELECT 1 FROM fleet.tasks t JOIN runner.runners r ON r.id = $2
           WHERE t.id = a.durable_task_id AND t.generation = a.durable_task_generation
             AND t.fleet_id = a.fleet_id AND t.workspace_id = a.workspace_id
             AND r.durable_tasks_enabled AND r.capability_report @> jsonb_build_object($8::text, true)
             AND t.status IN ($9, $10) AND t.terminal_at IS NULL)))
  ORDER BY a.sequence
  LIMIT 1
), head AS MATERIALIZED (
  SELECT h.id FROM first_head h
  CROSS JOIN fleet f
  WHERE h.host_platform OR f.tenant_model_id IS NOT NULL
), locked AS (
  SELECT a.id FROM loops.active_turns a
  JOIN head h ON h.id = a.id
  CROSS JOIN won_lane
  WHERE ($13::boolean OR a.durable_task_id IS NOT NULL OR NOT EXISTS (
          SELECT 1 FROM runner.checkpoint_heads ch
          WHERE ch.turn_id = a.id AND ch.head_checkpoint_id IS NOT NULL))
  FOR UPDATE OF a SKIP LOCKED
), stamped AS (
  UPDATE loops.active_turns a
  SET run_fence = won_lane.fencing_token,
      status = CASE WHEN a.opened_at IS NULL THEN $12 ELSE a.status END,
      opened_at = COALESCE(a.opened_at, now()),
      updated_at = now()
  FROM locked l, won_lane
  WHERE a.id = l.id
  RETURNING WITH (OLD AS prior)
            a.id, a.thread_id, a.workspace_id, a.actor, a.kind AS event_type,
            a.producer, a.resumes_turn_id,
            a.producer IN ('steer', 'question_answer') AND a.request_json ? 'reply_to_fleet_id' AS addressed,
            -- Reply routing belongs to the ledger, outside the runner's strict turn body.
            CASE WHEN a.producer IN ('steer', 'question_answer') AND a.request_json ? 'reply_to_fleet_id'
                 THEN a.request_json - 'reply_to_fleet_id'
                 ELSE a.request_json END::text AS request_json, a.created_at, a.durable_task_id,
            a.durable_task_generation, a.sequence, a.reply_provider, a.reply_address, a.status,
            (EXISTS (SELECT 1 FROM runner.checkpoint_heads ch
                      WHERE ch.turn_id = a.id AND ch.head_checkpoint_id IS NOT NULL)
             OR COALESCE(a.producer = $14, false)) AS may_resume_checkpoint,
            prior.run_fence IS NOT NULL AS redelivered,
            prior.opened_at IS NULL AS inserted
), unsent_runs AS (
  -- A fallback claim can beat the connection reaper after a restart.
  -- Discard the unsent attempt under the same lane lock as the new claim.
  DELETE FROM loops.runs l USING locked_lane ll
  WHERE ll.status = $30 AND l.id = ll.active_run_id AND l.status = $6
    AND l.thread_id = ll.id AND EXISTS (SELECT 1 FROM stamped)
  RETURNING l.id, l.runner_id
), prior_run AS MATERIALIZED (
  SELECT l.id, l.runner_id, l.tenant_id, l.workspace_id, l.fleet_id, l.turn_id,
         l.posture, l.provider, l.model, l.created_at, l.last_metered_at,
         GREATEST(
           l.last_metered_at,
           LEAST(
             (SELECT checked_at FROM instant),
             CASE
               WHEN l.active_connection_id IS NULL THEN l.run_expires_at
               WHEN c.closed_at IS NULL THEN LEAST(
                   c.heartbeat_expires_at,
                   COALESCE(l.durable_task_execution_deadline_at, c.heartbeat_expires_at)
               )
               ELSE LEAST(
                   c.closed_at,
                   c.heartbeat_expires_at,
                   COALESCE(l.durable_task_execution_deadline_at, c.heartbeat_expires_at)
               )
             END
           )
         ) AS metered_until
  FROM loops.runs l
  JOIN stamped a ON a.id = l.turn_id AND l.thread_id = a.thread_id
  LEFT JOIN runner.connections c ON c.id = l.active_connection_id
  WHERE NOT EXISTS (SELECT 1 FROM unsent_runs u WHERE u.id = l.id)
  ORDER BY l.fencing_token DESC LIMIT 1
  FOR NO KEY UPDATE OF l
), bumped AS (
  UPDATE loops.runs l
  SET status = $7,
      last_metered_at = p.metered_until,
      settled_at = COALESCE(l.settled_at, (SELECT checked_at FROM instant)),
      billed_at = COALESCE(l.billed_at, (SELECT checked_at FROM instant)),
      updated_at = now()
  FROM prior_run p
  WHERE l.id = p.id AND l.status = $6
  RETURNING l.id, l.runner_id, p.tenant_id, p.workspace_id, p.fleet_id, p.turn_id,
            p.posture, p.provider, p.model, p.created_at, p.last_metered_at, p.metered_until
), bumped_measured AS MATERIALIZED (
  SELECT b.*,
         LEAST((EXTRACT(EPOCH FROM b.metered_until - b.last_metered_at) * $16::bigint)::bigint,
               $19::bigint) AS d_ms
  FROM bumped b
), bumped_runtime AS (
  INSERT INTO billing.usage_events
      (id, run_id, kind, seq, tenant_id, workspace_id, fleet_id, fleet_name, turn_id,
       provider, model, posture, requested_at, input_token_count,
       cached_input_token_count, cache_write_token_count, cache_write_5m_token_count,
       cache_write_1h_token_count, output_token_count, runtime_ms, platform_model_price_id,
       unpriced_token_count, charged_nanos, run_opened, created_at)
  SELECT $20::uuid, m.id, $18::text,
         GREATEST(0::bigint, (EXTRACT(EPOCH FROM m.last_metered_at - m.created_at) * $16::bigint)::bigint),
         m.tenant_id, m.workspace_id, m.fleet_id, f.name, m.turn_id,
         m.provider, m.model, m.posture, m.metered_until,
         0, 0, 0, 0, 0, 0, m.d_ms, NULL, 0,
         (m.d_ms * $17::bigint + $16::bigint - 1) / $16::bigint,
         (m.last_metered_at = m.created_at),
         now()
  FROM bumped_measured m
  JOIN fleet f ON f.id = m.fleet_id
  WHERE m.d_ms > 0
  ON CONFLICT (run_id, kind, seq) DO NOTHING
  RETURNING charged_nanos
), counters AS (
  SELECT COALESCE(k.event_count, 0) + CASE WHEN a.inserted THEN 1 ELSE 0 END AS event_count,
         COALESCE(k.budget_used_nanos, 0)
           + COALESCE((SELECT sum(charged_nanos) FROM bumped_runtime), 0)::bigint AS budget_used_nanos
  FROM stamped a
  LEFT JOIN fleet.activity_counters k ON k.fleet_id = $1
), catalogue AS MATERIALIZED (
  SELECT c.number FROM model.revision c WHERE c.id = 1
), platform AS MATERIALIZED (
  SELECT s.id AS platform_secret_id,
         encode(sha256(convert_to(jsonb_build_array(
             s.meta_base_url, encode(sha256(s.secret_ciphertext), 'hex')
         )::text, 'UTF8')), 'hex') AS platform_secret_digest
  FROM model.platform_defaults p
  JOIN vault.secrets s ON s.workspace_id = p.source_workspace_id
  WHERE p.active AND s.meta_has_key AND s.meta_provider = p.provider
  ORDER BY p.provider LIMIT 1
)
SELECT won_lane.id AS thread_id, won_lane.thread_type, won_lane.parent_thread_id,
       won_lane.role_name, won_lane.model_override, won_lane.workspace_mode,
       won_lane.subagent_spec,
       f.id AS fleet_id, a.id AS turn_id, a.workspace_id, a.durable_task_id, a.actor, a.event_type,
       a.addressed, a.request_json, a.created_at AS turn_created_at, a.redelivered,
       won_lane.fencing_token, won_lane.run_expires_at,
       COALESCE((SELECT parked FROM prior_park), false) AS parked,
       (SELECT keeper FROM prior_park) AS keeper,
       b.id AS predecessor_run_id, b.id IS NOT NULL AS reassigned,
       COALESCE((SELECT runner_id FROM bumped), (SELECT runner_id FROM unsent_runs)) AS expired_runner_id,
       (SELECT count(*) FROM loops.runs x
         WHERE x.turn_id = a.id AND x.fleet_id = $1
           AND NOT EXISTS (SELECT 1 FROM unsent_runs u WHERE u.id = x.id)) AS earlier_runs,
       f.tenant_id, f.name, f.status, f.tenant_model_id, f.reasoning_effort, f.http_egress, f.package_domains,
       f.memory_reads_workspace, f.memory_publishes_workspace,
       a.inserted, a.created_at AS opened_at, a.status AS event_status,
       k.event_count, k.budget_used_nanos,
       (SELECT number FROM catalogue) AS catalogue_version,
       pl.platform_secret_id, pl.platform_secret_digest,
       (a.durable_task_id IS NOT NULL OR a.durable_task_generation IS NOT NULL) AS tasked,
       a.may_resume_checkpoint,
       (SELECT r.durable_tasks_enabled
               AND COALESCE(r.capability_report @> jsonb_build_object($8::text, true), false)
               AND r.decision_platform_model_id IS NOT NULL
          FROM runner.runners r WHERE r.id = $2) AS judged,
       f.host_run_version,
       a.producer,
       a.resumes_turn_id,
       CASE
         WHEN a.resumes_turn_id IS NULL AND a.producer = $25::text THEN
           COALESCE(
             app.slack_person_allowed(a.workspace_id, a.actor, $26::text, $27::text, $28::text),
             false
           )
         ELSE false
       END AS slack_person_allowed,
       a.durable_task_id IS NULL AND CASE
         WHEN a.reply_provider IS NOT NULL THEN EXISTS (
           SELECT 1 FROM loops.active_turns w
           WHERE w.thread_id = a.thread_id AND w.durable_task_id IS NULL AND w.durable_task_generation IS NULL
             AND w.reply_provider = a.reply_provider
             AND w.reply_address = a.reply_address
             AND w.sequence > a.sequence)
         ELSE EXISTS (
           SELECT 1 FROM loops.active_turns w
           WHERE w.thread_id = a.thread_id AND w.durable_task_id IS NULL AND w.durable_task_generation IS NULL
             AND w.reply_provider IS NULL AND w.reply_address IS NULL
             AND w.sequence > a.sequence)
       END AS inputs_waiting
FROM stamped a CROSS JOIN won_lane
LEFT JOIN prior_run b ON true
CROSS JOIN fleet f
CROSS JOIN counters k
LEFT JOIN platform pl ON true
