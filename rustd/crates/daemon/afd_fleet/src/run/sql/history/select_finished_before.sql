-- One page of a fleet thread's finished turns before a cursor, newest first: what a chat run's
-- history is read from, a page at a time until the thread, the compaction watermark, or the run
-- frame runs out. Finished is the statement's predicate, so a running or refused row never takes a
-- finished one's place in a page. A turn that ended on a question or an armed timer is finished: its
-- row never changes again, and it holds the request the next message is about. A task's turn names
-- its task and that task's title, which the chat reads it under. Walks `idx_turns_thread_id_created_at_id`, and the task's primary key for
-- a task's turn.
--
-- $1 workspace · $2 fleet · $3 cursor instant · $4 cursor turn · $5 the finished statuses ·
-- $6 page size · $7 optional compaction watermark (`sequence > $7`)
SELECT a.id AS turn_id, a.created_at, a.sequence, a.actor, a.kind, a.status, a.failure_reason,
       a.request_json::text AS request_json, a.answer_text, a.durable_task_id,
       t.title AS task_title
  FROM loops.done_turns a
  LEFT JOIN fleet.tasks t ON t.id = a.durable_task_id
 WHERE a.workspace_id = $1 AND a.fleet_id = $2 AND a.opened_at IS NOT NULL
   AND (a.created_at, a.id) < ($3::timestamptz, $4)
   AND ($7::bigint IS NULL OR a.sequence > $7)
   AND a.status = ANY($5::text[])
 ORDER BY a.created_at DESC, a.id DESC
 LIMIT $6
