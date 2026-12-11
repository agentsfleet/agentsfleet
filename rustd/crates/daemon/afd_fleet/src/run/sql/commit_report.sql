-- The fleet's terminal report: settles the attempt, writes usage events, archives plain
-- chat turns from `exec.inbox` into append-only `exec.messages`, releases the lane,
-- updates warm parks, and owes outbound delivery in one statement.
-- Durable-task turns (`m.durable_task_id IS NOT NULL`) remain locked in `exec.inbox` inside
-- the report's explicit transaction until `apply_report_notice.sql` archives them with the
-- final task notice/answer right before commit.
--
-- $1..$49 as documented in `report_statement.rs`, `$50` lane status `'idle'`, `$51` lane type `'chat'`.
WITH scope AS MATERIALIZED (
  SELECT f.id
  FROM fleet.fleets f
  JOIN identity.lock_workspace($41) w ON w.id = f.workspace_id
  WHERE f.id = $40
  FOR KEY SHARE OF f
), park_host AS MATERIALIZED (
  SELECT r.id
  FROM scope
  JOIN runner.runners r ON r.id = $2
  WHERE $35::timestamptz IS NOT NULL
    AND r.degraded_reason IS NULL AND r.status = ANY($48::text[])
    AND ($46::text IS NULL OR (r.token_hash = $46 AND r.connection_id IS NOT DISTINCT FROM $47::uuid))
  FOR SHARE OF r
), target_lanes AS MATERIALIZED (
  -- Lock child and parent rows in canonical `id` order before inserting
  -- `billing.usage_events` (whose trigger locks `billing.usage_daily`,
  -- `fleet.activity_counters`, and `billing.wallets`), so concurrent parent
  -- and subagent reports never AB-BA deadlock during subagent rollup.
  SELECT l.lane_id AS id
  FROM exec.attempts l
  WHERE l.id = $1 AND l.runner_id = $2 AND l.status = $4
  UNION
  SELECT s.parent_lane_id AS id
  FROM exec.attempts l
  JOIN exec.lanes s ON s.id = l.lane_id
  WHERE l.id = $1 AND l.runner_id = $2 AND l.status = $4
    AND s.parent_lane_id IS NOT NULL
), locked_lanes AS MATERIALIZED (
  SELECT s.id, s.fleet_id, s.lane_type, s.fencing_token, s.active_attempt_id,
         s.active_conn_id, s.run_expires_at
  FROM exec.lanes s
  JOIN scope sc ON sc.id = s.fleet_id
  JOIN target_lanes tl ON tl.id = s.id
  ORDER BY s.id
  FOR NO KEY UPDATE OF s
), locked_lane AS MATERIALIZED (
  SELECT s.id, s.fleet_id, s.lane_type, s.fencing_token, s.active_attempt_id,
         CASE
           WHEN s.active_conn_id IS NULL THEN s.run_expires_at
           WHEN c.closed_at IS NULL THEN c.lease_expires_at
           ELSE LEAST(c.closed_at, c.lease_expires_at)
         END AS thread_expires_at,
         h.id IS NOT NULL AS park_authorized
  FROM locked_lanes s
  JOIN exec.attempts l ON s.id = l.lane_id
  LEFT JOIN runner.connections c ON c.id = s.active_conn_id
  LEFT JOIN park_host h ON h.id = l.runner_id
  WHERE l.id = $1 AND l.runner_id = $2 AND l.status = $4
), probe AS MATERIALIZED (
  SELECT l.id, l.lane_id, l.fleet_id, l.workspace_id, l.tenant_id, l.turn_id, l.fencing_token,
         l.created_at,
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
         END AS run_expires_at,
         l.last_metered_at,
         l.posture, l.provider, l.model, l.durable_task_id, a.lane_type, a.fencing_token AS live_fence,
         a.active_attempt_id AS live_attempt_id,
         a.thread_expires_at, a.park_authorized
  FROM exec.attempts l
  JOIN locked_lane a ON a.id = l.lane_id
  LEFT JOIN runner.connections c ON c.id = l.active_conn_id
  WHERE l.id = $1 AND l.runner_id = $2 AND l.status = $4
  FOR NO KEY UPDATE OF l
), locked_inbox AS MATERIALIZED (
  -- Lock the active inbox turn BEFORE `fleet.durable_tasks` and `billing.usage_events`
  -- so callers locking `exec.inbox` → `fleet.durable_tasks` share one strict lock order.
  SELECT a.id
  FROM probe p
  JOIN exec.inbox a
    ON a.id = p.turn_id AND a.fleet_id = p.fleet_id AND a.run_fence = p.fencing_token
  FOR UPDATE OF a
), subagent_root_task AS MATERIALIZED (
  SELECT COALESCE(
           NULLIF(s.subagent_spec ->> 'root_durable_task_id', '')::uuid,
           CASE WHEN parent.lane_type = 'task' THEN parent.id END
         ) AS task_id
  FROM probe p
  JOIN exec.lanes s ON s.id = p.lane_id
  LEFT JOIN exec.lanes parent ON parent.id = s.parent_lane_id
  WHERE s.parent_lane_id IS NOT NULL
), locked_durable_tasks AS MATERIALIZED (
  -- Lock any owning durable task AFTER `exec.inbox` and BEFORE `billing.usage_events`
  -- so `billing.wallets` remains a strict DAG leaf lock.
  SELECT t.id
  FROM fleet.durable_tasks t
  WHERE (SELECT count(*) FROM locked_inbox) >= 0
    AND t.id IN (
      SELECT p.durable_task_id FROM probe p WHERE p.durable_task_id IS NOT NULL
      UNION
      SELECT r.task_id FROM subagent_root_task r WHERE r.task_id IS NOT NULL
    )
  ORDER BY t.id
  FOR UPDATE OF t
), instant AS MATERIALIZED (
  SELECT clock_timestamp() AS checked_at
  FROM (SELECT count(*) FROM probe) locked
  WHERE (SELECT count(*) FROM locked_durable_tasks) >= 0
), catalogue AS MATERIALIZED (
  SELECT c.number FROM model.revision c WHERE c.id = 1
), guard AS MATERIALIZED (
  SELECT p.*, GREATEST(p.last_metered_at, LEAST(i.checked_at, p.run_expires_at)) AS metered_until
  FROM probe p
  CROSS JOIN instant i
  WHERE p.fencing_token >= p.live_fence
    AND (p.live_attempt_id IS NULL OR p.live_attempt_id = p.id)
    AND p.posture = $9 AND p.provider = $10 AND p.model = $11
    AND ($12::bigint IS NULL OR (SELECT number FROM catalogue) = $12::bigint)
    AND (
      EXISTS (
        SELECT 1 FROM exec.inbox a
        WHERE a.id = p.turn_id AND a.fleet_id = p.fleet_id AND a.run_fence = p.fencing_token
      )
      OR EXISTS (
        SELECT 1 FROM exec.messages a
        WHERE a.id = p.turn_id AND a.fleet_id = p.fleet_id
          AND a.run_fence = p.fencing_token AND a.status = $49
      )
    )
), measured AS MATERIALIZED (
  SELECT g.*,
         LEAST((EXTRACT(EPOCH FROM g.metered_until - g.last_metered_at) * $3::bigint)::bigint,
               $42::bigint) AS d_ms
  FROM guard g
), runtime AS MATERIALIZED (
  SELECT (EXTRACT(EPOCH FROM m.last_metered_at - m.created_at) * $3::bigint)::bigint AS seq,
         m.metered_until AS requested_at,
         m.d_ms AS runtime_ms,
         (m.d_ms * $7::bigint + $3::bigint - 1) / $3::bigint AS charged
  FROM measured m
  WHERE m.d_ms > 0
), lines AS (
  INSERT INTO billing.usage_events
      (id, run_id, kind, seq, tenant_id, workspace_id, fleet_id, fleet_name, turn_id,
       provider, model, posture, requested_at, input_token_count,
       cached_input_token_count, cache_write_token_count, cache_write_5m_token_count,
       cache_write_1h_token_count, output_token_count, runtime_ms, platform_model_price_id,
       unpriced_token_count, charged_nanos, attempt_opened, event_counted, created_at)
  SELECT line.id, m.id, line.kind, line.seq, m.tenant_id, m.workspace_id, m.fleet_id, f.name, m.turn_id,
         m.provider, m.model, m.posture, line.requested_at, line.input, line.cached,
         line.write, line.write_5m, line.write_1h, line.output, line.runtime_ms, line.price_id,
         line.unpriced, line.charged, (line.kind = $43::text AND line.seq = 0), TRUE, now()
  FROM measured m
  JOIN fleet.fleets f ON f.id = m.fleet_id
  CROSS JOIN (
      SELECT requested.id, $6::text AS kind, requested.seq, requested.requested_at, requested.input,
             requested.cached, requested.write, requested.write_5m, requested.write_1h,
             requested.output, 0::bigint AS runtime_ms, requested.price_id,
             requested.unpriced, requested.charged
      FROM unnest($13::uuid[], $14::bigint[], $15::timestamptz[], $16::bigint[],
                  $17::bigint[], $18::bigint[], $19::bigint[], $20::bigint[], $21::bigint[],
                  $22::uuid[], $23::bigint[], $24::bigint[])
          AS requested(id, seq, requested_at, input, cached, write, write_5m, write_1h,
                       output, price_id, unpriced, charged)
      UNION ALL
      SELECT $25::uuid, $43::text, r.seq, r.requested_at, 0, 0, 0, 0, 0, 0, r.runtime_ms, $8::uuid, 0,
             r.charged
      FROM runtime r
  ) line
  ON CONFLICT (run_id, kind, seq) DO NOTHING
  RETURNING kind, charged_nanos, input_token_count, cached_input_token_count,
            cache_write_token_count + cache_write_5m_token_count + cache_write_1h_token_count
                AS cache_write_tokens,
            output_token_count
), added AS MATERIALIZED (
  SELECT count(*)::bigint AS lines,
         COALESCE(sum(charged_nanos), 0)::bigint AS nanos,
         COALESCE(sum(charged_nanos) FILTER (WHERE kind = $6::text), 0)::bigint AS model_nanos,
         COALESCE(sum(input_token_count), 0)::bigint AS input_tokens,
         COALESCE(sum(cached_input_token_count), 0)::bigint AS cached_input_tokens,
         COALESCE(sum(cache_write_tokens), 0)::bigint AS cache_write_tokens,
         COALESCE(sum(output_token_count), 0)::bigint AS output_tokens
  FROM lines
), moved AS (
  UPDATE exec.attempts l
  SET status = $5,
      last_metered_at = m.metered_until,
      run_expires_at = m.metered_until,
      settled_at = (SELECT checked_at FROM instant),
      billed_at = (SELECT checked_at FROM instant),
      updated_at = now()
  FROM measured m
  WHERE l.id = m.id
  RETURNING l.id, l.lane_id, l.fleet_id, l.durable_task_id, l.turn_id, l.fencing_token, l.workspace_id,
            m.lane_type, m.run_expires_at, m.thread_expires_at, m.park_authorized,
            (SELECT checked_at FROM instant) AS checked_at
), saved_trace AS MATERIALIZED (
  SELECT CASE WHEN ($32::jsonb -> 'sources_in_items') = 'true'::jsonb THEN
    jsonb_build_object('calls', COALESCE((
      SELECT jsonb_agg(CASE WHEN i.sources IS NULL THEN c.data
               ELSE c.data || jsonb_build_object('sources', i.sources) END ORDER BY c.ordinal)
      FROM jsonb_array_elements($32::jsonb -> 'calls') WITH ORDINALITY c(data, ordinal)
      LEFT JOIN thread.items i ON i.run_id = m.id AND i.fencing_token = m.fencing_token
        AND i.sequence = split_part(c.data ->> 'call_id', ':', 2)::bigint
        AND i.tool = (c.data ->> 'name') AND i.status = (c.data ->> 'status')
    ), '[]'::jsonb))
  ELSE $32::jsonb END AS tool_calls FROM moved m
), removed_inbox AS (
  DELETE FROM exec.inbox a
  USING moved m
  WHERE m.durable_task_id IS NULL
    AND a.id = m.turn_id AND a.fleet_id = m.fleet_id AND a.run_fence = m.fencing_token
  RETURNING a.*
), archived_chat AS (
  INSERT INTO exec.messages
    (id, sequence, lane_id, fleet_id, workspace_id, kind, actor, status,
     producer, producer_key, payload_digest, request_json, reply_provider, reply_address,
     answer_text, tool_calls, token_count, wall_ms, failure_reason, failure_detail,
     resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at,
     settled_at, durable_task_id, durable_task_generation, durable_task_activity,
     durable_task_activity_sequence, opening_counted, created_at)
  SELECT r.id, r.sequence, r.lane_id, r.fleet_id, r.workspace_id, r.kind, r.actor,
         CASE WHEN r.status = $33 THEN $26 ELSE r.status END,
         r.producer, r.producer_key, r.payload_digest, r.request_json, r.reply_provider, r.reply_address,
         CASE WHEN r.status = $33 THEN $27::text ELSE NULL END,
         CASE WHEN r.status = $33 THEN (SELECT tool_calls FROM saved_trace) ELSE NULL END,
         CASE WHEN r.status = $33 THEN $28::bigint ELSE NULL END,
         CASE WHEN r.status = $33 THEN $29::bigint ELSE NULL END,
         CASE WHEN r.status = $33 THEN $30::text ELSE NULL END,
         CASE WHEN r.status = $33 THEN $31::text ELSE NULL END,
         r.resumes_turn_id, r.run_fence, r.input_run_id, r.input_fence,
         COALESCE(r.opened_at, now()), r.interpreted_at, clock_timestamp(),
         r.durable_task_id, r.durable_task_generation, r.durable_task_activity,
         r.durable_task_activity_sequence, (r.opened_at IS NOT NULL), r.created_at
  FROM removed_inbox r
  RETURNING reply_provider, reply_address,
            (SELECT ri.status = $33 FROM removed_inbox ri WHERE ri.id = exec.messages.id) AS closed,
            fleet_id, id AS turn_id, workspace_id, actor, kind AS event_type,
            status, token_count, wall_ms, failure_reason, failure_detail,
            resumes_turn_id, durable_task_id, created_at, settled_at AS updated_at
), task_preview AS (
  SELECT a.reply_provider, a.reply_address, (a.status = $33) AS closed,
         a.fleet_id, a.id AS turn_id, a.workspace_id, a.actor, a.kind AS event_type,
         CASE WHEN a.status = $33 THEN $26 ELSE a.status END AS status,
         CASE WHEN a.status = $33 THEN $28::bigint ELSE NULL END AS token_count,
         CASE WHEN a.status = $33 THEN $29::bigint ELSE NULL END AS wall_ms,
         CASE WHEN a.status = $33 THEN $30::text ELSE NULL END AS failure_reason,
         CASE WHEN a.status = $33 THEN $31::text ELSE NULL END AS failure_detail,
         a.resumes_turn_id, a.durable_task_id, a.created_at, now() AS updated_at
  FROM exec.inbox a
  JOIN moved m ON m.durable_task_id IS NOT NULL
    AND a.id = m.turn_id AND a.fleet_id = m.fleet_id AND a.run_fence = m.fencing_token
  FOR UPDATE OF a
), settled AS (
  SELECT * FROM archived_chat
  UNION ALL
  SELECT * FROM task_preview
), closed AS (
  SELECT * FROM settled WHERE closed
), dropped AS (
  DELETE FROM thread.items t
  USING moved m, exec.attempts r
  WHERE t.run_id = r.id AND r.fleet_id = m.fleet_id AND r.turn_id = m.turn_id AND r.id <> m.id
), released AS (
  UPDATE exec.lanes s
  SET run_expires_at = clock_timestamp() - interval '1 millisecond',
      active_conn_id = NULL,
      active_attempt_id = NULL,
      status = $50,
      ready_at = CASE WHEN m.durable_task_id IS NULL THEN
        (SELECT MIN(i.created_at) FROM exec.inbox i
          WHERE i.lane_id = s.id AND i.id NOT IN (SELECT id FROM removed_inbox))
      ELSE NULL END,
      updated_at = now()
  FROM moved m
  WHERE s.id = m.lane_id AND s.fencing_token = m.fencing_token
  RETURNING s.id,
            m.lane_type = $51 AS is_chat,
            CASE WHEN m.lane_type = $51
                 AND m.run_expires_at > m.checked_at AND m.thread_expires_at > m.checked_at
                 AND m.park_authorized
                 AND $35::timestamptz > clock_timestamp()
                 THEN LEAST($35::timestamptz, clock_timestamp() + $36::interval) END AS accepted_park
), parked_upserted AS (
  INSERT INTO runner.parks (lane_id, runner_id, expires_at, created_at, updated_at)
  SELECT r.id, $2, r.accepted_park, now(), now()
  FROM released r
  WHERE r.accepted_park IS NOT NULL
  ON CONFLICT (lane_id) DO UPDATE
    SET runner_id = EXCLUDED.runner_id,
        expires_at = EXCLUDED.expires_at,
        updated_at = now()
  RETURNING expires_at
), parked_cleared AS (
  DELETE FROM runner.parks pk
  USING released r
  WHERE pk.lane_id = r.id AND r.is_chat AND r.accepted_park IS NULL
), owed AS (
  INSERT INTO thread.deliveries
    (id, fleet_id, workspace_id, provider, destination, turn_id, answer,
     receipt, claim_expires_at, delivered_at, attempt_count, created_at, updated_at)
  SELECT $37, m.fleet_id, m.workspace_id, d.reply_provider, d.reply_address, m.turn_id,
         COALESCE(NULLIF($27::text, ''), $45::text), $38, clock_timestamp(), NULL, 0, now(), now()
  FROM moved m
  CROSS JOIN settled d
  WHERE d.reply_provider = ANY($39::text[])
    AND COALESCE(NULLIF($27::text, ''), $45::text) IS NOT NULL
  ON CONFLICT ON CONSTRAINT uq_deliveries_fleet_id_turn_id DO NOTHING
  RETURNING id
)
SELECT
    (SELECT count(*) FROM moved)::bigint AS moved_runs,
    (SELECT expires_at FROM parked_upserted) AS accepted_park,
    (SELECT l.status FROM exec.attempts l WHERE l.id = $1 AND l.runner_id = $2 FOR SHARE)
        AS run_status,
    p.posture AS held_posture, p.provider AS held_provider, p.model AS held_model,
    (SELECT number FROM catalogue) AS catalogue_version,
    (p.fencing_token >= p.live_fence
     AND (p.live_attempt_id IS NULL OR p.live_attempt_id = p.id)) AS fence_holds,
    p.durable_task_id IS NOT NULL AS has_durable_task,
    EXISTS (
      SELECT 1 FROM runner.checkpoint_heads h WHERE h.turn_id = p.turn_id
    ) AS has_checkpoint_head,
    (SELECT reply_provider FROM settled) AS reply_provider,
    (SELECT id FROM owed) AS owed_id,
    (SELECT tool_calls::text FROM saved_trace) AS resolved_tool_calls,
    CASE WHEN tk.input_tokens <= $44::bigint THEN tk.input_tokens::bigint END
        AS input_tokens,
    CASE WHEN tk.cached_input_tokens <= $44::bigint THEN tk.cached_input_tokens::bigint END
        AS cached_input_tokens,
    CASE WHEN tk.cache_write_tokens <= $44::bigint THEN tk.cache_write_tokens::bigint END
        AS cache_write_tokens,
    CASE WHEN tk.output_tokens <= $44::bigint THEN tk.output_tokens::bigint END
        AS output_tokens,
    ad.nanos AS charged_nanos, ad.model_nanos,
    c.fleet_id, c.turn_id, c.workspace_id, c.actor, c.event_type, c.status, c.token_count,
    c.wall_ms, c.failure_reason, c.failure_detail, c.resumes_turn_id, c.durable_task_id,
    dt.title AS durable_task_title, c.created_at, c.updated_at,
    CASE WHEN ad.lines = 0 AND NOT EXISTS (
              SELECT 1 FROM billing.usage_events charge
              WHERE charge.turn_id = c.turn_id AND charge.fleet_id = c.fleet_id)
         THEN NULL
         ELSE COALESCE((SELECT SUM(charge.charged_nanos) FROM billing.usage_events charge
                         WHERE charge.turn_id = c.turn_id AND charge.fleet_id = c.fleet_id), 0)::bigint
              + ad.nanos
    END AS cost_nanos,
    f.status AS fleet_status,
    (SELECT COUNT(*) FROM fleet.approval_gates g
      WHERE g.fleet_id = c.fleet_id AND g.status = $34) AS pending_approvals,
    COALESCE((SELECT k.event_count FROM fleet.activity_counters k
               WHERE k.fleet_id = c.fleet_id), 0) AS event_count,
    COALESCE((SELECT k.budget_used_nanos FROM fleet.activity_counters k
               WHERE k.fleet_id = c.fleet_id), 0) + ad.nanos AS budget_used_nanos
FROM (SELECT 1) AS one
CROSS JOIN added ad
CROSS JOIN LATERAL (
    SELECT COALESCE(sum(u.input_token_count), 0)::numeric + ad.input_tokens AS input_tokens,
           COALESCE(sum(u.cached_input_token_count), 0)::numeric + ad.cached_input_tokens
               AS cached_input_tokens,
           COALESCE(sum(u.cache_write_token_count::numeric + u.cache_write_5m_token_count
                        + u.cache_write_1h_token_count), 0) + ad.cache_write_tokens
               AS cache_write_tokens,
           COALESCE(sum(u.output_token_count), 0)::numeric + ad.output_tokens AS output_tokens
    FROM billing.usage_events u
    WHERE u.run_id = $1
) tk
LEFT JOIN probe p ON true
LEFT JOIN closed c ON true
LEFT JOIN fleet.fleets f ON f.id = c.fleet_id
LEFT JOIN fleet.durable_tasks dt ON dt.id = c.durable_task_id AND dt.fleet_id = c.fleet_id AND dt.workspace_id = c.workspace_id
