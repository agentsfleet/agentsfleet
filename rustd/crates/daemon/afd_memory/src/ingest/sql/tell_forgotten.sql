-- A fleet's turns that settled before $3 and are not saved yet, each told the
-- texts $4 of the facts forgotten since. The claim of a turn being saved now
-- moves on, so that save cannot finish it: `complete.sql` puts it back, and it
-- is saved once more with them.
UPDATE memory.ingest_jobs
   SET payload_json = jsonb_set(
           payload_json::jsonb,
           '{forgotten}',
           (payload_json::jsonb -> 'forgotten') || to_jsonb($4::text[])
       )::text,
       claimed_at = claimed_at + interval '1 millisecond',
       updated_at = now()
 WHERE fleet_id = $1
   AND workspace_id = $2
   AND created_at < $3
   AND completed_at IS NULL
   AND abandoned_at IS NULL
   AND payload_json IS JSON OBJECT
