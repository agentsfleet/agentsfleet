-- The fleet's assignment. Its `won_thread` step is `../shared/assign_thread.sql`, fused here
-- with the expiry of the prior run and the fleet's turn, which the assignment stamps and opens
-- as the fleet's event in one update, so a chat's assignment stays one round trip: a change to
-- the thread's bookkeeping belongs in both.
WITH fleet AS MATERIALIZED (
  SELECT f.id, f.workspace_id, f.tenant_id, f.name, f.status, f.tenant_model_id, f.http_egress,
         f.package_domains, f.memory_reads_workspace, f.memory_publishes_workspace
  FROM fleet.fleets f
  JOIN runner.runners placed ON placed.id = $2
  WHERE f.id = $1 AND f.status = $11
    -- A tenant's runner takes only its tenant's work. Without this row the thread
    -- below is never written, so a foreign assignment changes nothing.
    AND (placed.platform_owned OR placed.tenant_id = f.tenant_id)
), locked_thread AS MATERIALIZED (
  SELECT s.id FROM thread.threads s
  WHERE s.id = COALESCE($15::uuid, $1)
  FOR NO KEY UPDATE OF s SKIP LOCKED
), instant AS MATERIALIZED (
  SELECT clock_timestamp() AS checked_at FROM (SELECT count(*) FROM locked_thread) locked
), prior_park AS MATERIALIZED (
  SELECT pk.expires_at > instant.checked_at AS parked,
         pk.runner_id AS keeper
  FROM runner.parks pk, instant
  WHERE pk.lane_id = $1 AND $15::uuid IS NULL
), won_thread AS (
  INSERT INTO thread.threads AS s
    (id, fleet_id, last_runner_id, fencing_token, run_expires_at, active_conn_id,
     created_at, updated_at)
  SELECT COALESCE($15::uuid, $1), $1, $2, 1,
         COALESCE(
           (SELECT c.lease_expires_at FROM runner.connections c
             WHERE c.id = $21::uuid AND c.closed_at IS NULL),
           instant.checked_at + $3::interval
         ),
         $21::uuid, now(), now()
  FROM instant
  WHERE EXISTS (SELECT 1 FROM fleet)
    AND EXISTS (SELECT 1 FROM runner.runners host WHERE host.id = $2 AND host.cordon_reason IS NULL)
    AND ($21::uuid IS NULL OR EXISTS (
          SELECT 1 FROM runner.connections c
          WHERE c.id = $21::uuid AND c.closed_at IS NULL AND c.lease_expires_at > instant.checked_at
        ))
    -- Invariant 3: a task row is written only for an unsettled turn of this fleet,
    -- which `fk_turns_durable_task_id_scope` ties to the fleet.
    AND ($15::uuid IS NULL OR EXISTS (
          SELECT 1 FROM thread.turns a
          WHERE a.thread_id = $1 AND a.durable_task_id = $15::uuid AND a.settled_at IS NULL
        ))
    AND (EXISTS (SELECT 1 FROM locked_thread)
         OR NOT EXISTS (SELECT 1 FROM thread.threads WHERE id = COALESCE($15::uuid, $1)))
  ON CONFLICT (id) DO UPDATE
    SET last_runner_id = EXCLUDED.last_runner_id,
        fencing_token = s.fencing_token + 1,
        run_expires_at = EXCLUDED.run_expires_at,
        active_conn_id = $21::uuid,
        updated_at = now()
    WHERE (CASE
             WHEN s.active_conn_id IS NULL THEN s.run_expires_at
             ELSE COALESCE(
               (SELECT CASE WHEN c.closed_at IS NULL THEN c.lease_expires_at
                            ELSE LEAST(c.closed_at, c.lease_expires_at) END
                  FROM runner.connections c WHERE c.id = s.active_conn_id),
               s.run_expires_at
             )
           END) < (SELECT checked_at FROM instant)
      AND ($15::uuid IS NOT NULL
           OR NOT COALESCE((SELECT parked FROM prior_park), false)
           OR (SELECT keeper FROM prior_park) = $2
           OR NOT EXISTS (
             SELECT 1 FROM runner.runners r
             WHERE r.id = (SELECT keeper FROM prior_park)
               AND r.last_seen_at > (SELECT checked_at FROM instant) - $4::interval
               AND r.status = $5 AND r.degraded_reason IS NULL))
  RETURNING s.fencing_token, s.run_expires_at
), cleared_park AS (
  DELETE FROM runner.parks pk
  WHERE pk.lane_id = $1 AND $15::uuid IS NULL
    AND EXISTS (SELECT 1 FROM won_thread)
    AND (pk.runner_id <> $2 OR pk.expires_at <= (SELECT checked_at FROM instant))
), first_head AS MATERIALIZED (
  SELECT a.id, a.durable_task_id, host.platform_owned AS host_platform FROM thread.turns a
  JOIN fleet f ON f.id = a.thread_id AND f.workspace_id = a.workspace_id
  JOIN runner.runners host ON host.id = $2
  WHERE a.thread_id = $1 AND a.settled_at IS NULL AND host.cordon_reason IS NULL
    AND (($15::uuid IS NULL AND a.durable_task_id IS NULL AND a.durable_task_generation IS NULL)
         OR ($15::uuid IS NOT NULL AND a.durable_task_id = $15::uuid AND EXISTS (
           SELECT 1 FROM fleet.durable_tasks t JOIN runner.runners r ON r.id = $2
           WHERE t.id = a.durable_task_id AND t.generation = a.durable_task_generation AND t.fleet_id = a.thread_id AND t.workspace_id = a.workspace_id
             AND r.durable_tasks_enabled AND r.capability_report @> jsonb_build_object($8::text, true)
             AND t.status IN ($9, $10) AND t.terminal_at IS NULL
             AND t.expires_at > (SELECT checked_at FROM instant) AND t.used_runs < t.max_runs
             AND t.used_model_nanos < t.max_model_nanos
             AND t.used_running_nanos < t.max_running_nanos)))
  ORDER BY a.sequence
  LIMIT 1
), head AS MATERIALIZED (
  -- A tenant runner never receives the platform model key: the fleet must name the
  -- tenant's own model (`tenant_model_id IS NOT NULL`). Tested after the head is chosen,
  -- so a refused head blocks its fleet instead of being jumped.
  SELECT h.id FROM first_head h
  CROSS JOIN fleet f
  WHERE h.host_platform OR f.tenant_model_id IS NOT NULL
), locked AS (
  SELECT a.id FROM thread.turns a
  JOIN head h ON h.id = a.id
  CROSS JOIN won_thread
  WHERE a.settled_at IS NULL
    AND ($13::boolean OR a.durable_task_id IS NOT NULL OR a.head_checkpoint_id IS NULL)
  FOR UPDATE OF a SKIP LOCKED
), stamped AS (
  -- Stamps the fence and, the first time a run takes the turn, opens its event: one
  -- update, since one statement may change a row once.
  UPDATE thread.turns a
  SET run_fence = won_thread.fencing_token,
      status = CASE WHEN a.opened_at IS NULL THEN $12 ELSE a.status END,
      opened_at = COALESCE(a.opened_at, now()),
      updated_at = now()
  FROM locked l, won_thread
  WHERE a.id = l.id AND a.settled_at IS NULL
  RETURNING WITH (OLD AS prior)
            a.id, a.workspace_id, a.actor, a.kind AS event_type, a.request_json::text AS request_json,
            a.created_at, a.durable_task_id, a.durable_task_generation,
            a.sequence, a.reply_provider, a.reply_address, a.status,
            a.head_checkpoint_id IS NOT NULL OR a.producer = $14 AS may_resume_checkpoint,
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
               WHEN l.active_conn_id IS NULL THEN l.run_expires_at
               WHEN c.closed_at IS NULL THEN LEAST(
                   c.lease_expires_at,
                   COALESCE(l.durable_task_execution_deadline_at, c.lease_expires_at)
               )
               ELSE LEAST(
                   c.closed_at,
                   c.lease_expires_at,
                   COALESCE(l.durable_task_execution_deadline_at, c.lease_expires_at)
               )
             END
           )
         ) AS metered_until
  FROM thread.runs l
  JOIN stamped a ON a.id = l.turn_id
  LEFT JOIN runner.connections c ON c.id = l.active_conn_id
  WHERE l.fleet_id = $1
  ORDER BY l.fencing_token DESC LIMIT 1
  FOR NO KEY UPDATE OF l
), bumped AS (
  UPDATE thread.runs l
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
       unpriced_token_count, charged_nanos, attempt_opened, event_counted, created_at)
  SELECT $20::uuid, m.id, $18::text,
         GREATEST(0::bigint, (EXTRACT(EPOCH FROM m.last_metered_at - m.created_at) * $16::bigint)::bigint),
         m.tenant_id, m.workspace_id, m.fleet_id, f.name, m.turn_id,
         m.provider, m.model, m.posture, m.metered_until,
         0, 0, 0, 0, 0, 0, m.d_ms, NULL, 0,
         (m.d_ms * $17::bigint + $16::bigint - 1) / $16::bigint,
         (m.last_metered_at = m.created_at), TRUE,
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
  -- The active default's secret, chosen as the platform resolution chooses it,
  -- and the digest of what it holds: the same expression `platform.sql` computes
  -- over the ciphertext and the endpoint beside it, so a key read once is found
  -- again by the assignment's witnesses.
  SELECT s.id AS platform_secret_id,
         encode(sha256(convert_to(jsonb_build_array(
             s.meta_base_url, encode(sha256(s.secret_ciphertext), 'hex')
         )::text, 'UTF8')), 'hex') AS platform_secret_digest
  FROM model.platform_defaults p
  JOIN vault.secrets s ON s.workspace_id = p.source_workspace_id AND s.key_name = p.provider
  WHERE p.active AND s.meta_has_key AND s.meta_provider = p.provider
  ORDER BY p.provider LIMIT 1
)
SELECT a.id AS turn_id, a.workspace_id, a.durable_task_id, a.actor, a.event_type,
       a.request_json, a.created_at AS turn_created_at, a.redelivered,
       won_thread.fencing_token, won_thread.run_expires_at,
       COALESCE((SELECT parked FROM prior_park), false) AS parked,
       (SELECT keeper FROM prior_park) AS keeper,
       b.id AS predecessor_run_id, b.id IS NOT NULL AS reassigned,
       -- The lapsed holder whose run this assignment expired, counted once it commits.
       (SELECT runner_id FROM bumped) AS expired_runner_id,
       -- The runs this turn was issued before this assignment. A report settles
       -- its turn, so each one is a run that lapsed without reporting.
       (SELECT count(*) FROM thread.runs x
         WHERE x.turn_id = a.id AND x.fleet_id = $1) AS earlier_runs,
       f.tenant_id, f.name, f.status, f.tenant_model_id, f.http_egress, f.package_domains,
       f.memory_reads_workspace, f.memory_publishes_workspace,
       a.inserted, a.created_at AS opened_at, a.status AS event_status,
       k.event_count, k.budget_used_nanos,
       (SELECT number FROM catalogue) AS catalogue_version,
       pl.platform_secret_id, pl.platform_secret_digest,
       -- Whether the head belongs to a durable task: only such an issue reads
       -- its task source (`task/sql/issue_source.sql`).
       (a.durable_task_id IS NOT NULL OR a.durable_task_generation IS NOT NULL) AS tasked,
       -- Whether this turn carries a checkpoint head or answers an asking turn
       -- that may carry one; fresh plain turns skip the 12-RT resume probe.
       a.may_resume_checkpoint,
       -- Whether the host can judge a task: task-capable, with a decision profile selected.
       -- Only such a run is offered the task tools.
       (SELECT r.durable_tasks_enabled
               AND COALESCE(r.capability_report @> jsonb_build_object($8::text, true), false)
               AND r.decision_platform_model_id IS NOT NULL
          FROM runner.runners r WHERE r.id = $2) AS judged,
       -- Whether a later message waits in the head's conversation, foldable
       -- or not: the run's first fold ask finds nothing when this is false.
       -- assign_inputs.sql's two branches, through the same index. A durable
       -- task's inbox stays closed, so its run says false.
       a.durable_task_id IS NULL AND CASE
         WHEN a.reply_provider IS NOT NULL THEN EXISTS (
           SELECT 1 FROM thread.turns w
           WHERE w.thread_id = $1 AND w.durable_task_id IS NULL AND w.durable_task_generation IS NULL
             AND w.reply_provider = a.reply_provider
             AND w.reply_address = a.reply_address
             AND w.settled_at IS NULL AND w.sequence > a.sequence)
         ELSE EXISTS (
           SELECT 1 FROM thread.turns w
           WHERE w.thread_id = $1 AND w.durable_task_id IS NULL AND w.durable_task_generation IS NULL
             AND w.reply_provider IS NULL AND w.reply_address IS NULL
             AND w.settled_at IS NULL AND w.sequence > a.sequence)
       END AS inputs_waiting
FROM stamped a CROSS JOIN won_thread
LEFT JOIN prior_run b ON true
CROSS JOIN fleet f
CROSS JOIN counters k
LEFT JOIN platform pl ON true
