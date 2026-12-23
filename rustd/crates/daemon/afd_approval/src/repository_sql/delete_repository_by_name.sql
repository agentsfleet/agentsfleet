-- Removes any existing `(provider, lower(repository))` row after the caller
-- has already serialized on canonical `fleet -> threads` order via
-- `lock_fleet_thread.sql` in the same transaction.
-- $1 fleet_id · $2 provider · $3 repository
DELETE FROM fleet.repositories
WHERE fleet_id = $1
  AND provider = $2
  AND lower(repository) = lower($3)
