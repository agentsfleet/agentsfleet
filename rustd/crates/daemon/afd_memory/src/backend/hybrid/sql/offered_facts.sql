-- A fleet's facts as the extraction model is offered them: the most related to
-- the turn first, the newest first among equals, for as long as their prompt
-- lines fit `$7` bytes. A turn that could not be embedded (`$4` NULL) ranks by
-- its words alone.
-- A fact too long for any prompt is passed over, so it hides none behind it.
WITH near AS (
    SELECT id,
           row_number() OVER (
               ORDER BY embedding <=> $4::text::public.vector, updated_at DESC, id DESC
           ) AS place
      FROM memory.entries
     WHERE fleet_id = $1
       AND workspace_id = $2
       AND category = $3
       AND embedding IS NOT NULL
       AND $4::text IS NOT NULL
),
worded AS (
    SELECT id,
           row_number() OVER (
               ORDER BY ts_rank_cd(tsv, websearch_to_tsquery('simple', $5)) DESC,
                        updated_at DESC,
                        id DESC
           ) AS place
      FROM memory.entries
     WHERE fleet_id = $1
       AND workspace_id = $2
       AND category = $3
       AND tsv @@ websearch_to_tsquery('simple', $5)
),
offered AS (
    SELECT e.id,
           e.content,
           e.updated_at,
           row_number() OVER related_first AS place,
           sum(octet_length(e.content) + $6::bigint) OVER related_first AS filled
      FROM memory.entries e
      LEFT JOIN near ON near.id = e.id
      LEFT JOIN worded ON worded.id = e.id
     WHERE e.fleet_id = $1
       AND e.workspace_id = $2
       AND e.category = $3
       AND octet_length(e.content) + $6::bigint <= $7
    WINDOW related_first AS (
        ORDER BY COALESCE(1.0 / (60.0 + near.place), 0.0)
               + COALESCE(1.0 / (60.0 + worded.place), 0.0) DESC,
                 e.updated_at DESC,
                 e.id DESC
    )
)
SELECT id, content, updated_at
  FROM offered
 WHERE filled <= $7
 ORDER BY place
