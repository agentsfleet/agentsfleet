-- Holds one effect of a turn until this transaction ends, so a retry of the same call, from
-- this run or a replacement, waits for the first to write its item. Transaction-scoped: a
-- rollback or a dropped connection lets it go, and a hash collision only makes two calls
-- take turns.
--
-- $1 the effect's key
SELECT pg_advisory_xact_lock(hashtextextended($1, 0))
