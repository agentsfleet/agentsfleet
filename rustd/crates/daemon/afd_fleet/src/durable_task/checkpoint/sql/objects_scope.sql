-- Objects $1 that checkpoint $3, a generation its pages are a delta through, or its retained base
-- $4 names.
SELECT o.id, o.content_identity, o.plaintext_digest, o.plaintext_size, o.kind,
       o.format_version, o.owner_checkpoint_id, o.owner_run_id, o.owner_fence, o.bucket_reference, o.cipher,
       o.ciphertext_digest, o.ciphertext_length, o.accounted_bytes,
       o.verified_at IS NOT NULL AS verified, o.tombstoned_at IS NOT NULL AS tombstoned, o.object_nonce
FROM runner.checkpoint_objects o
WHERE o.id = ANY($1) AND o.workspace_id = $2
  AND o.repository IS NOT DISTINCT FROM $5
  AND o.scope_id IS NOT DISTINCT FROM $6
  AND o.tombstoned_at IS NULL
  AND EXISTS (
      SELECT 1 FROM runner.checkpoint_object_refs r
      WHERE r.checkpoint_object_id = o.id AND r.workspace_id = o.workspace_id
        AND (r.checkpoint_id IN (SELECT id FROM runner.checkpoint_chain($3)) OR r.checkpoint_base_id = $4)
  )
ORDER BY o.id FOR UPDATE OF o
