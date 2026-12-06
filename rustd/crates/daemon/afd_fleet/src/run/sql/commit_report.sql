-- The fleet's report: the run settled with the fleet's usage lines, turn, delivery, session
-- and tool records in the same statement.
--
-- A terminal report in one statement: every write the report's
-- transaction made under the run's own lock. A potential sandbox park
-- shares the host lock through commit to serialize with worker placement.
--
-- Lock the fleet's scope before the optional host, thread and run.
-- READ COMMITTED re-reads a locked row's latest version,
-- so the run's cursor is current, and the runtime line is numbered by its
-- slice's start: a racing renewal waiting on the same lock bills a later slice
-- under a later number. A common table expression cannot see its own statement's
-- writes, nor the triggers' (`trg_usage_lines_bump_budget`), so the closing
-- row's cost and counters and the run's token sums add the lines inserted here.
--
-- Guarded on the posture, provider, model and catalogue version the lines were
-- priced at: a wrong guess writes nothing, and the final row names the run's
-- own facts for the caller's one retry. When the guard fails, the row says
-- whether this runner already settled the run or lost its fence.
--
-- $1 run · $2 runner · $3 milliseconds per second · $4 active status ·
-- $5 the status the run settles in, `reported` or `stopped` · $6 the run work type ·
-- $7 the model line kind · $8 run nanos per second ·
-- $9 the runtime line's price · $10 posture · $11 provider · $12 model ·
-- $13 the catalogue version the lines were priced at ·
-- $14-$25 the runner's request lines, in parallel arrays: id, seq, requested
-- at, input, cached input, cache write, 5-minute write, 1-hour write, output,
-- price, unpriced tokens, charged · $26 the runtime line's id ·
-- $27 the event's status · $28 response, which is also the answer owed ·
-- $29 tokens · $30 wall time ·
-- $31 failure label · $32 failure detail · $33 tool calls · $34 the status an
-- open event holds · $35 the pending gate status ·
-- $36 the park the runner asked for · $37 the park's idle cap ·
-- $38 the delivery's id · $39 its receipt ·
-- $40 the connectors an answer can be owed to · $41 the audit row's id ·
-- $42 its event type · $43 its metadata · $44 the fleet · $45 its workspace ·
-- $46 the longest runtime one line may claim · $47 the runtime line kind ·
-- $48 the largest count a bigint holds ·
-- $49 the notice owed in the answer's place when a failed run wrote none ·
-- $50-$51 the opening's credential proof and connection · $52 renewable states ·
-- $53 the status Stop writes
WITH scope AS MATERIALIZED (
  SELECT f.id
  FROM fleet.fleets f
  JOIN identity.lock_workspace($45) w ON w.id = f.workspace_id
  WHERE f.id = $44
  FOR KEY SHARE OF f
), park_host AS MATERIALIZED (
  SELECT r.id
  FROM scope
  JOIN runner.runners r ON r.id = $2
  WHERE $36::timestamptz IS NOT NULL
    AND r.degraded_reason IS NULL AND r.status = ANY($52::text[])
    AND ($50::text IS NULL OR (r.token_hash = $50 AND r.connection_id IS NOT DISTINCT FROM $51::uuid))
  FOR SHARE OF r
), locked_thread AS MATERIALIZED (
  SELECT s.id, s.fleet_id, s.fencing_token, s.run_expires_at AS thread_expires_at,
         h.id IS NOT NULL AS park_authorized
  FROM thread.threads s
  JOIN scope sc ON sc.id = s.fleet_id
  JOIN thread.runs l ON s.id = COALESCE(l.durable_task_id, l.fleet_id)
  LEFT JOIN park_host h ON h.id = l.runner_id
  WHERE l.id = $1 AND l.runner_id = $2 AND l.status = $4
  FOR NO KEY UPDATE OF s
), probe AS MATERIALIZED (
  SELECT l.id, l.fleet_id, l.workspace_id, l.tenant_id, l.turn_id, l.fencing_token,
         l.created_at, l.run_expires_at, l.last_metered_at,
         l.posture, l.provider, l.model, l.durable_task_id, a.fencing_token AS live_fence,
         a.thread_expires_at, a.park_authorized
  FROM thread.runs l
  JOIN locked_thread a ON a.id = COALESCE(l.durable_task_id, l.fleet_id)
  WHERE l.id = $1 AND l.runner_id = $2 AND l.status = $4
  FOR NO KEY UPDATE OF l
), instant AS MATERIALIZED (
  -- Read once the thread and run locks are held, so the slice is measured to
  -- the moment the report owns the run, never before a lock wait.
  SELECT clock_timestamp() AS checked_at FROM (SELECT count(*) FROM probe) locked
), catalogue AS MATERIALIZED (
  SELECT c.number FROM model.revision c WHERE c.id = 1
), guard AS MATERIALIZED (
  SELECT p.*, GREATEST(p.last_metered_at, LEAST(i.checked_at, p.run_expires_at)) AS metered_until
  FROM probe p
  CROSS JOIN instant i
  WHERE p.fencing_token >= p.live_fence
    AND p.posture = $10 AND p.provider = $11 AND p.model = $12
    AND ($13::bigint IS NULL OR (SELECT number FROM catalogue) = $13::bigint)
    -- A turn Stop settled as cancelled still lets its run settle, so the run is
    -- billed; the `settled` step below then finds no open turn and answers none.
    AND EXISTS (
        SELECT 1 FROM thread.turns a
        WHERE a.id = p.turn_id AND a.thread_id = p.fleet_id
          AND a.run_fence = p.fencing_token AND (a.settled_at IS NULL OR a.status = $53))
), measured AS MATERIALIZED (
  -- Capped at the longest runtime one line may claim ($46), which is where the
  -- rater caps it too, so the charge here is the one the per-run path makes.
  SELECT g.*,
         LEAST((EXTRACT(EPOCH FROM g.metered_until - g.last_metered_at) * $3::bigint)::bigint,
               $46::bigint) AS d_ms
  FROM guard g
), runtime AS MATERIALIZED (
  -- Charged as the rater charges run time: whole nanos, rounded up, in integers.
  -- Numbered by the slice's start, in milliseconds from the run's start.
  SELECT (EXTRACT(EPOCH FROM m.last_metered_at - m.created_at) * $3::bigint)::bigint AS seq,
         m.metered_until AS requested_at,
         m.d_ms AS runtime_ms,
         (m.d_ms * $8::bigint + $3::bigint - 1) / $3::bigint AS charged
  FROM measured m
  WHERE m.d_ms > 0
), lines AS (
  INSERT INTO billing.usage_lines
      (id, work_type, work_id, kind, seq, tenant_id, workspace_id, fleet_id, fleet_name, turn_id,
       run_id, provider, model, posture, requested_at, input_token_count,
       cached_input_token_count, cache_write_token_count, cache_write_5m_token_count,
       cache_write_1h_token_count, output_token_count, runtime_ms, platform_model_price_id,
       unpriced_token_count, charged_nanos, created_at)
  SELECT line.id, $6, m.id, line.kind, line.seq, m.tenant_id, m.workspace_id, m.fleet_id, f.name, m.turn_id,
         NULL, m.provider, m.model, m.posture, line.requested_at, line.input, line.cached,
         line.write, line.write_5m, line.write_1h, line.output, line.runtime_ms, line.price_id,
         line.unpriced, line.charged, now()
  FROM measured m
  JOIN fleet.fleets f ON f.id = m.fleet_id
  CROSS JOIN (
      SELECT requested.id, $7::text AS kind, requested.seq, requested.requested_at, requested.input,
             requested.cached, requested.write, requested.write_5m, requested.write_1h,
             requested.output, 0::bigint AS runtime_ms, requested.price_id,
             requested.unpriced, requested.charged
      FROM unnest($14::uuid[], $15::bigint[], $16::timestamptz[], $17::bigint[],
                  $18::bigint[], $19::bigint[], $20::bigint[], $21::bigint[], $22::bigint[],
                  $23::uuid[], $24::bigint[], $25::bigint[])
          AS requested(id, seq, requested_at, input, cached, write, write_5m, write_1h,
                       output, price_id, unpriced, charged)
      UNION ALL
      SELECT $26::uuid, $47::text, r.seq, r.requested_at, 0, 0, 0, 0, 0, 0, r.runtime_ms, $9::uuid, 0,
             r.charged
      FROM runtime r
  ) line
  ON CONFLICT (work_type, work_id, kind, seq) DO NOTHING
  RETURNING kind, charged_nanos, input_token_count, cached_input_token_count,
            cache_write_token_count + cache_write_5m_token_count + cache_write_1h_token_count
                AS cache_write_tokens,
            output_token_count
), added AS MATERIALIZED (
  SELECT count(*)::bigint AS lines,
         COALESCE(sum(charged_nanos), 0)::bigint AS nanos,
         COALESCE(sum(charged_nanos) FILTER (WHERE kind = $7::text), 0)::bigint AS model_nanos,
         COALESCE(sum(input_token_count), 0)::bigint AS input_tokens,
         COALESCE(sum(cached_input_token_count), 0)::bigint AS cached_input_tokens,
         COALESCE(sum(cache_write_tokens), 0)::bigint AS cache_write_tokens,
         COALESCE(sum(output_token_count), 0)::bigint AS output_tokens
  FROM lines
), moved AS (
  UPDATE thread.runs l
  SET status = $5,
      last_metered_at = m.metered_until,
      -- The run ended at its report. Its cursor then meets its deadline, so it
      -- leaves the metering sweep's partial index instead of riding it for as
      -- long as the row is kept.
      run_expires_at = m.metered_until,
      updated_at = now()
  FROM measured m
  WHERE l.id = m.id
  RETURNING l.id, l.fleet_id, l.durable_task_id, l.turn_id, l.fencing_token, l.workspace_id,
            m.run_expires_at, m.thread_expires_at, m.park_authorized,
            (SELECT checked_at FROM instant) AS checked_at
), saved_trace AS (
  -- Only a report whose citations exceed the frame takes this branch. Call
  -- numbers are validated and fenced before this statement receives them.
  SELECT CASE WHEN ($33::jsonb -> 'sources_in_items') = 'true'::jsonb THEN
    jsonb_build_object('calls', COALESCE((
      SELECT jsonb_agg(CASE WHEN i.sources IS NULL THEN c.data
               ELSE c.data || jsonb_build_object('sources', i.sources) END ORDER BY c.ordinal)
      FROM jsonb_array_elements($33::jsonb -> 'calls') WITH ORDINALITY c(data, ordinal)
      LEFT JOIN thread.items i ON i.run_id = m.id AND i.fencing_token = m.fencing_token
        AND i.sequence = split_part(c.data ->> 'call_id', ':', 2)::bigint
        AND i.tool = (c.data ->> 'name') AND i.status = (c.data ->> 'status')
    ), '[]'::jsonb))
  ELSE $33::jsonb END AS tool_calls FROM moved m
), settled AS (
  -- Settles the turn and, while its event is still open, closes it with the run's answer:
  -- one update, since one statement may change a row once. An event already closed keeps
  -- its result.
  UPDATE thread.turns a
  SET settled_at = clock_timestamp(), updated_at = now(),
      status = CASE WHEN a.status = $34 THEN $27 ELSE a.status END,
      answer_text = CASE WHEN a.status = $34 THEN $28 ELSE a.answer_text END,
      token_count = CASE WHEN a.status = $34 THEN $29 ELSE a.token_count END,
      wall_ms = CASE WHEN a.status = $34 THEN $30 ELSE a.wall_ms END,
      failure_reason = CASE WHEN a.status = $34 THEN $31 ELSE a.failure_reason END,
      failure_detail = CASE WHEN a.status = $34 THEN $32 ELSE a.failure_detail END,
      tool_calls = CASE WHEN a.status = $34 THEN (SELECT tool_calls FROM saved_trace) ELSE a.tool_calls END
  FROM moved m
  WHERE a.id = m.turn_id AND a.thread_id = m.fleet_id
    AND a.run_fence = m.fencing_token AND a.settled_at IS NULL
  RETURNING WITH (OLD AS prior)
            a.reply_provider, a.reply_address, prior.status = $34 AS closed,
            a.thread_id AS fleet_id, a.id AS turn_id, a.workspace_id, a.actor,
            a.kind AS event_type, a.status, a.token_count, a.wall_ms, a.failure_reason,
            a.failure_detail, a.resumes_turn_id AS resumes_turn_id, a.durable_task_id,
            a.created_at, a.updated_at
), closed AS (
  SELECT * FROM settled WHERE closed
), dropped AS (
  -- A reassigned run's records are of a run whose answer does not stand: every item another
  -- run of this turn kept, whichever turn each names.
  DELETE FROM thread.items t
  USING moved m, thread.runs r
  WHERE t.run_id = r.id AND r.fleet_id = m.fleet_id AND r.turn_id = m.turn_id AND r.id <> m.id
), released AS (
  UPDATE thread.threads s
  SET run_expires_at = clock_timestamp() - interval '1 millisecond', updated_at = now(),
      park_expires_at = CASE WHEN m.durable_task_id IS NULL
                             AND m.run_expires_at > m.checked_at AND m.thread_expires_at > m.checked_at
                             AND m.park_authorized
                             AND $36::timestamptz > clock_timestamp()
                             THEN LEAST($36::timestamptz, clock_timestamp() + $37::interval) END
  FROM moved m
  WHERE s.id = COALESCE(m.durable_task_id, m.fleet_id) AND s.fencing_token = m.fencing_token
  RETURNING s.park_expires_at
), owed AS (
  INSERT INTO thread.deliveries
    (id, fleet_id, workspace_id, provider, destination, turn_id, answer,
     receipt, claim_expires_at, delivered_at, attempt_count, created_at, updated_at)
  -- A run that wrote nothing owes nothing, unless it failed: then its thread
  -- is owed the notice, so a person who asked is not left reading silence.
  SELECT $38, m.fleet_id, m.workspace_id, d.reply_provider, d.reply_address, m.turn_id,
         COALESCE(NULLIF($28::text, ''), $49::text), $39, clock_timestamp(), NULL, 0, now(), now()
  FROM moved m
  CROSS JOIN settled d
  WHERE d.reply_provider = ANY($40::text[])
    AND COALESCE(NULLIF($28::text, ''), $49::text) IS NOT NULL
  ON CONFLICT ON CONSTRAINT uq_deliveries_fleet_id_turn_id DO NOTHING
  RETURNING id
), audit AS (
  INSERT INTO runner.history (id, runner_id, event_type, metadata, last_seen_at, created_at)
  SELECT $41, $2, $42::text, $43::jsonb, NULL, now() FROM moved
)
SELECT
    (SELECT count(*) FROM moved)::bigint AS moved_runs,
    (SELECT park_expires_at FROM released) AS accepted_park,
    -- A locking read answers the latest committed version, so a copy that
    -- waited behind the one that settled sees it settled, not its snapshot.
    (SELECT l.status FROM thread.runs l WHERE l.id = $1 AND l.runner_id = $2 FOR SHARE)
        AS run_status,
    p.posture AS held_posture, p.provider AS held_provider, p.model AS held_model,
    (SELECT number FROM catalogue) AS catalogue_version,
    p.fencing_token >= p.live_fence AS fence_holds,
    p.durable_task_id IS NOT NULL AS has_durable_task,
    (SELECT reply_provider FROM settled) AS reply_provider,
    (SELECT id FROM owed) AS owed_id,
    -- The run's token sums, this statement's lines included. Summed as
    -- numeric: a sum past a bigint answers NULL, and the caller records no
    -- tokens rather than failing a report whose money already settled.
    CASE WHEN tk.input_tokens <= $48::bigint THEN tk.input_tokens::bigint END
        AS input_tokens,
    CASE WHEN tk.cached_input_tokens <= $48::bigint THEN tk.cached_input_tokens::bigint END
        AS cached_input_tokens,
    CASE WHEN tk.cache_write_tokens <= $48::bigint THEN tk.cache_write_tokens::bigint END
        AS cache_write_tokens,
    CASE WHEN tk.output_tokens <= $48::bigint THEN tk.output_tokens::bigint END
        AS output_tokens,
    ad.nanos AS charged_nanos, ad.model_nanos,
    -- The closing row, as `update_turn_result.sql` answered it.
    c.fleet_id, c.turn_id, c.workspace_id, c.actor, c.event_type, c.status, c.token_count,
    c.wall_ms, c.failure_reason, c.failure_detail, c.resumes_turn_id, c.durable_task_id,
    dt.title AS durable_task_title, c.created_at, c.updated_at,
    -- NULL only when the event has no line at all, as before.
    CASE WHEN ad.lines = 0 AND NOT EXISTS (
              SELECT 1 FROM billing.usage_lines charge
              WHERE charge.turn_id = c.turn_id AND charge.fleet_id = c.fleet_id)
         THEN NULL
         ELSE COALESCE((SELECT SUM(charge.charged_nanos) FROM billing.usage_lines charge
                         WHERE charge.turn_id = c.turn_id AND charge.fleet_id = c.fleet_id), 0)::bigint
              + ad.nanos
    END AS cost_nanos,
    f.status AS fleet_status,
    (SELECT COUNT(*) FROM fleet.approval_gates g
      WHERE g.fleet_id = c.fleet_id AND g.status = $35) AS pending_approvals,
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
    FROM billing.usage_lines u
    WHERE u.work_type = $6 AND u.work_id = $1
) tk
LEFT JOIN probe p ON true
LEFT JOIN closed c ON true
LEFT JOIN fleet.fleets f ON f.id = c.fleet_id
LEFT JOIN fleet.durable_tasks dt ON dt.id = c.durable_task_id AND dt.fleet_id = c.fleet_id AND dt.workspace_id = c.workspace_id
