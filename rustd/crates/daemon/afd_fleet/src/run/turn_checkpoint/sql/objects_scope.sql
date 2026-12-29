-- Objects $1 that checkpoint $3, or a generation its pages are a delta through, names.
WITH locked AS MATERIALIZED (
    SELECT o.id, o.content_identity, o.plaintext_digest, o.plaintext_size, o.kind, o.format_version,
           o.owner_checkpoint_id, o.owner_run_id, o.owner_fence, o.bucket_reference, o.cipher, o.ciphertext_digest, o.ciphertext_length,
           o.accounted_bytes, o.verified_at IS NOT NULL AS verified, o.tombstoned_at IS NOT NULL AS tombstoned, o.object_nonce
    FROM runner.checkpoint_objects o
    WHERE o.id = ANY($1::uuid[]) AND o.workspace_id = $2
      AND o.repository IS NULL AND o.scope_id = $4
      AND o.tombstoned_at IS NULL
      AND EXISTS (
          SELECT 1 FROM runner.checkpoint_object_refs r
          WHERE r.checkpoint_object_id = o.id AND r.workspace_id = o.workspace_id
            AND r.checkpoint_id IN (SELECT id FROM runner.checkpoint_chain($3))
      )
    ORDER BY o.id FOR UPDATE OF o
), clock AS MATERIALIZED (
    SELECT clock_timestamp() AS checked_at
    FROM (SELECT count(*) FROM locked) _locked
)
SELECT l.id, l.content_identity, l.plaintext_digest, l.plaintext_size, l.kind, l.format_version,
       l.owner_checkpoint_id, l.owner_run_id, l.owner_fence, l.bucket_reference, l.cipher, l.ciphertext_digest, l.ciphertext_length,
       l.accounted_bytes, l.verified, l.tombstoned, l.object_nonce, c.checked_at
FROM locked l
CROSS JOIN clock c
ORDER BY l.id
