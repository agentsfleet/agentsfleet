-- Single-statement `FOR NO KEY UPDATE SKIP LOCKED` lane claim over `loops.threads`
-- (`idx_threads_ready_schedule`), joining `fleet.fleets` (`SQL-ONEFACT` for `required_tags`),
-- claiming one disjoint eligible lane, opening its oldest `loops.active_turns` head turn, and
-- metering any lapsed predecessor attempt in one transaction with zero candidate collisions.
-- Pre-probes `idx_threads_ready_schedule` unlocked so idle polls take zero row locks and gates
-- downstream CTEs on their prerequisite CTE so empty or fresh claims skip unused table scans.
--
-- $1 runner · $2 active fleet status · $3 run ttl · $4 offline_after · $5 active runner status ·
-- $6 active run status · $7 expired run status · $8 durable task capability ·
-- $9 dt ready status · $10 dt running status · $11 received turn status ·
-- $12 checkpoint resume enabled · $13 question_answer producer ·
-- $14 ms_per_sec · $15 run_nanos_per_sec · $16 runtime line kind · $17 max_runtime_ms ·
-- $18 runtime line id · $19 active_connection_id · $20 parked fleet ids · $21 wake hint lane id ·
-- $22 thread_type 'chat' · $23 thread_type 'task' · $24 initial lane status ·
-- $25 lane status 'cancelled' · $26 slack_mention producer · $27 slack provider ·
-- $28 slack actor pattern · $29 slack actor separator · $30 stream revision
WITH has_ready AS MATERIALIZED (
  SELECT 1 FROM loops.threads WHERE ready_at IS NOT NULL LIMIT 1
), host AS MATERIALIZED (
  SELECT id, platform_owned, tenant_id, run_version,
         (durable_tasks_enabled AND COALESCE(capability_report @> jsonb_build_object($8::text, true), false)) AS durable_task_capable,
         (durable_tasks_enabled AND COALESCE(capability_report @> jsonb_build_object($8::text, true), false)
          AND decision_platform_model_id IS NOT NULL) AS judged,
         CASE WHEN jsonb_typeof(labels) = 'array'
              THEN COALESCE(ARRAY(SELECT jsonb_array_elements_text(labels)), '{}'::text[])
              ELSE '{}'::text[] END AS tags
  FROM runner.runners
  WHERE EXISTS (SELECT 1 FROM has_ready)
    AND id = $1 AND cordon IS NULL
    AND ($30::bigint IS NULL OR (run_version = $30 AND connection_id = $19))
  -- Before any lane, the order a starting run takes them in. A lane another claim just won
  -- stays locked here though it is passed over, so waiting for the host after it could deadlock.
  FOR KEY SHARE
), instant AS MATERIALIZED (
  SELECT clock_timestamp() AS checked_at FROM (SELECT count(*) FROM host) locked
), conn_ok AS MATERIALIZED (
  SELECT COALESCE(
           (SELECT c.heartbeat_expires_at FROM runner.connections c
             WHERE c.id = $19::uuid AND c.closed_at IS NULL AND c.heartbeat_expires_at > i.checked_at),
           i.checked_at + $3::interval
         ) AS hold_until
  FROM instant i
  WHERE EXISTS (SELECT 1 FROM host)
    AND ($19::uuid IS NULL
         OR EXISTS (
           SELECT 1 FROM runner.connections c
           WHERE c.id = $19::uuid AND c.closed_at IS NULL AND c.heartbeat_expires_at > i.checked_at
         ))
), claimed_lane AS MATERIALIZED (
  SELECT l.id, l.fleet_id, l.workspace_id, l.tenant_id, l.thread_type,
         l.parent_thread_id, l.role_name, l.model_override, l.workspace_mode, l.subagent_spec,
         f.name, f.status, f.tenant_model_id, f.reasoning_effort, f.http_egress, f.package_domains,
         f.memory_reads_workspace, f.memory_publishes_workspace,
         COALESCE(pk.expires_at > i.checked_at, false) AS parked,
         pk.runner_id AS keeper
  FROM loops.threads l
  JOIN fleet.fleets f ON f.id = l.fleet_id
  CROSS JOIN instant i
  CROSS JOIN host h
  CROSS JOIN conn_ok
  LEFT JOIN runner.parks pk ON pk.thread_id = l.id AND l.thread_type = $22
  WHERE EXISTS (SELECT 1 FROM host)
    AND l.ready_at IS NOT NULL
    AND l.active_run_id IS NULL
    AND l.active_connection_id IS NULL
    AND l.status <> $25
    AND l.run_expires_at < i.checked_at
    AND f.status = $2
    AND (h.platform_owned OR h.tenant_id = f.tenant_id)
    AND (h.platform_owned OR f.tenant_model_id IS NOT NULL)
    AND f.required_tags <@ h.tags
    AND EXISTS (SELECT 1 FROM loops.active_turns head_i WHERE head_i.thread_id = l.id)
    AND (l.thread_type <> $22
         OR pk.thread_id IS NULL
         OR pk.expires_at <= i.checked_at
         OR pk.runner_id = $1
         OR NOT EXISTS (
           SELECT 1 FROM runner.runners r
           WHERE r.id = pk.runner_id
             AND r.last_seen_at > i.checked_at - $4::interval
             AND r.status = $5 AND r.degraded_reason IS NULL))
    AND (l.thread_type <> $23 OR (
         h.durable_task_capable
         AND EXISTS (
           SELECT 1 FROM fleet.tasks t
           WHERE t.id = l.id AND t.fleet_id = l.fleet_id AND t.workspace_id = l.workspace_id
             AND t.status IN ($9, $10) AND t.terminal_at IS NULL
             AND EXISTS (
               SELECT 1 FROM loops.active_turns ti
               WHERE ti.thread_id = l.id AND ti.durable_task_id = t.id
                 AND ti.durable_task_generation = t.generation))))
    AND ($12::boolean OR l.thread_type <> $22 OR NOT EXISTS (
         SELECT 1 FROM (
           SELECT a.id FROM loops.active_turns a WHERE a.thread_id = l.id ORDER BY a.sequence LIMIT 1
         ) first_a
         JOIN runner.checkpoint_heads ch ON ch.turn_id = first_a.id
         WHERE ch.head_checkpoint_id IS NOT NULL))
  ORDER BY (l.thread_type <> $22) ASC,
           (l.thread_type = $22 AND l.id = ANY($20)) DESC,
           (l.id = $21 OR l.fleet_id = $21) DESC NULLS LAST,
           (l.last_runner_id = $1) DESC NULLS LAST,
           l.ready_at ASC,
           l.id ASC
  LIMIT 1
  FOR KEY SHARE OF f SKIP LOCKED
  FOR NO KEY UPDATE OF l SKIP LOCKED
), head AS MATERIALIZED (
  SELECT a.id
  FROM loops.active_turns a
  JOIN claimed_lane cl ON cl.id = a.thread_id
  WHERE EXISTS (SELECT 1 FROM claimed_lane)
    AND (cl.thread_type <> $23 OR EXISTS (
    SELECT 1 FROM fleet.tasks t
    WHERE t.id = a.durable_task_id AND t.generation = a.durable_task_generation
      AND t.fleet_id = cl.fleet_id AND t.workspace_id = cl.workspace_id
  ))
  ORDER BY a.sequence
  LIMIT 1
), locked AS MATERIALIZED (
  SELECT a.id
  FROM loops.active_turns a
  JOIN head h ON h.id = a.id
  WHERE EXISTS (SELECT 1 FROM head)
  FOR UPDATE OF a SKIP LOCKED
), won_lane AS (
  UPDATE loops.threads s
  SET last_runner_id = $1,
      fencing_token = s.fencing_token + 1,
      run_expires_at = (SELECT hold_until FROM conn_ok),
      active_connection_id = $19::uuid,
      status = $24,
      ready_at = NULL,
      updated_at = now()
  FROM claimed_lane cl
  WHERE s.id = cl.id AND EXISTS (SELECT 1 FROM locked)
  RETURNING s.id, s.fencing_token, s.run_expires_at
), cleared_park AS (
  DELETE FROM runner.parks pk
  USING claimed_lane cl
  WHERE pk.thread_id = cl.id AND cl.thread_type = $22
    AND EXISTS (SELECT 1 FROM won_lane)
    AND (pk.runner_id <> $1 OR pk.expires_at <= (SELECT checked_at FROM instant))
), stamped AS (
  UPDATE loops.active_turns a
  SET run_fence = won_lane.fencing_token,
      status = CASE WHEN a.opened_at IS NULL THEN $11 ELSE a.status END,
      opened_at = COALESCE(a.opened_at, now()),
      updated_at = now()
  FROM locked l, won_lane
  WHERE a.id = l.id AND EXISTS (SELECT 1 FROM won_lane)
  RETURNING WITH (OLD AS prior)
            a.id, a.thread_id, a.fleet_id, a.workspace_id, a.actor, a.kind AS event_type,
            a.producer, a.resumes_turn_id,
            a.producer IN ('steer', 'question_answer') AND a.request_json ? 'reply_to_fleet_id' AS addressed,
            -- Reply routing belongs to the ledger, outside the runner's strict turn body.
            CASE WHEN a.producer IN ('steer', 'question_answer') AND a.request_json ? 'reply_to_fleet_id'
                 THEN a.request_json - 'reply_to_fleet_id'
                 ELSE a.request_json END::text AS request_json, a.created_at, a.durable_task_id,
            a.durable_task_generation, a.sequence, a.reply_provider, a.reply_address, a.status,
            (EXISTS (SELECT 1 FROM runner.checkpoint_heads ch
                      WHERE ch.turn_id = a.id AND ch.head_checkpoint_id IS NOT NULL)
             OR COALESCE(a.producer = $13, false)) AS may_resume_checkpoint,
            prior.run_fence IS NOT NULL AS redelivered,
            prior.opened_at IS NULL AS inserted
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
  WHERE EXISTS (SELECT 1 FROM stamped)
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
    AND EXISTS (SELECT 1 FROM prior_run)
  RETURNING l.id, l.runner_id, p.tenant_id, p.workspace_id, p.fleet_id, p.turn_id,
            p.posture, p.provider, p.model, p.created_at, p.last_metered_at, p.metered_until
), bumped_measured AS MATERIALIZED (
  SELECT b.*,
         LEAST((EXTRACT(EPOCH FROM b.metered_until - b.last_metered_at) * $14::bigint)::bigint,
               $17::bigint) AS d_ms
  FROM bumped b
), bumped_runtime AS (
  INSERT INTO billing.usage_events
      (id, run_id, kind, seq, tenant_id, workspace_id, fleet_id, fleet_name, turn_id,
       provider, model, posture, requested_at, input_token_count,
       cached_input_token_count, cache_write_token_count, cache_write_5m_token_count,
       cache_write_1h_token_count, output_token_count, runtime_ms, platform_model_price_id,
       unpriced_token_count, charged_nanos, run_opened, created_at)
  SELECT $18::uuid, m.id, $16::text,
         GREATEST(0::bigint, (EXTRACT(EPOCH FROM m.last_metered_at - m.created_at) * $14::bigint)::bigint),
         m.tenant_id, m.workspace_id, m.fleet_id, cl.name, m.turn_id,
         m.provider, m.model, m.posture, m.metered_until,
         0, 0, 0, 0, 0, 0, m.d_ms, NULL, 0,
         (m.d_ms * $15::bigint + $14::bigint - 1) / $14::bigint,
         (m.last_metered_at = m.created_at),
         now()
  FROM bumped_measured m
  CROSS JOIN claimed_lane cl
  WHERE m.d_ms > 0
    AND EXISTS (SELECT 1 FROM bumped_measured)
  ON CONFLICT (run_id, kind, seq) DO NOTHING
  RETURNING charged_nanos
), counters AS (
  SELECT COALESCE(k.event_count, 0) + CASE WHEN a.inserted THEN 1 ELSE 0 END AS event_count,
         COALESCE(k.budget_used_nanos, 0)
           + COALESCE((SELECT sum(charged_nanos) FROM bumped_runtime), 0)::bigint AS budget_used_nanos
  FROM stamped a
  LEFT JOIN fleet.activity_counters k ON k.fleet_id = a.fleet_id
  WHERE EXISTS (SELECT 1 FROM stamped)
), catalogue AS MATERIALIZED (
  SELECT c.number FROM model.revision c
  WHERE c.id = 1 AND EXISTS (SELECT 1 FROM stamped)
), platform AS MATERIALIZED (
  SELECT s.id AS platform_secret_id,
         encode(sha256(convert_to(jsonb_build_array(
             s.meta_base_url, encode(sha256(s.secret_ciphertext), 'hex')
         )::text, 'UTF8')), 'hex') AS platform_secret_digest
  FROM model.platform_defaults p
  JOIN vault.secrets s ON s.workspace_id = p.source_workspace_id
  WHERE EXISTS (SELECT 1 FROM stamped)
    AND p.active AND s.meta_has_key AND s.meta_provider = p.provider
  ORDER BY p.provider LIMIT 1
), claim AS MATERIALIZED (
  SELECT cl.id AS thread_id, cl.thread_type, cl.parent_thread_id, cl.role_name, cl.model_override,
         cl.workspace_mode, cl.subagent_spec,
         cl.fleet_id, a.id AS turn_id, a.workspace_id, a.durable_task_id, a.actor, a.event_type,
         a.addressed, a.request_json, a.created_at AS turn_created_at, a.redelivered,
         won_lane.fencing_token, won_lane.run_expires_at,
         cl.parked, cl.keeper,
         b.id AS predecessor_run_id, b.id IS NOT NULL AS reassigned,
         (SELECT runner_id FROM bumped) AS expired_runner_id,
         (SELECT count(*) FROM loops.runs x
           WHERE x.turn_id = a.id AND x.fleet_id = cl.fleet_id) AS earlier_runs,
         cl.tenant_id, cl.name, cl.status, cl.tenant_model_id, cl.reasoning_effort, cl.http_egress, cl.package_domains,
         cl.memory_reads_workspace, cl.memory_publishes_workspace,
         a.inserted, a.created_at AS opened_at, a.status AS event_status,
         k.event_count, k.budget_used_nanos,
         (SELECT number FROM catalogue) AS catalogue_version,
         pl.platform_secret_id, pl.platform_secret_digest,
         (a.durable_task_id IS NOT NULL OR a.durable_task_generation IS NOT NULL) AS tasked,
         a.may_resume_checkpoint,
         h.judged,
         h.run_version AS host_run_version,
         a.producer,
         a.resumes_turn_id,
         CASE
           WHEN a.resumes_turn_id IS NULL AND a.producer = $26::text THEN
             COALESCE(
               app.slack_person_allowed(a.workspace_id, a.actor, $27::text, $28::text, $29::text),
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
  FROM stamped a
  CROSS JOIN claimed_lane cl
  CROSS JOIN won_lane
  CROSS JOIN host h
  LEFT JOIN prior_run b ON true
  CROSS JOIN counters k
  LEFT JOIN platform pl ON true
)
SELECT c.thread_id IS NOT NULL AS claimed,
       c.thread_id, c.thread_type, c.parent_thread_id, c.role_name, c.model_override,
       c.workspace_mode, c.subagent_spec,
       c.fleet_id, c.turn_id, c.workspace_id, c.durable_task_id, c.actor, c.event_type,
       c.addressed, c.request_json, c.turn_created_at, c.redelivered,
       c.fencing_token, c.run_expires_at,
       c.parked, c.keeper,
       c.predecessor_run_id, c.reassigned,
       c.expired_runner_id, c.earlier_runs,
       c.tenant_id, c.name, c.status, c.tenant_model_id, c.reasoning_effort, c.http_egress, c.package_domains,
       c.memory_reads_workspace, c.memory_publishes_workspace,
       c.inserted, c.opened_at, c.event_status,
       c.event_count, c.budget_used_nanos,
       c.catalogue_version,
       c.platform_secret_id, c.platform_secret_digest,
       c.tasked, c.may_resume_checkpoint, c.judged, c.host_run_version,
       c.producer, c.resumes_turn_id, c.slack_person_allowed, c.inputs_waiting
FROM (SELECT 1) AS anchor
LEFT JOIN claim c ON true
WHERE c.thread_id IS NOT NULL
   OR NOT EXISTS (SELECT 1 FROM loops.active_turns LIMIT 1)
