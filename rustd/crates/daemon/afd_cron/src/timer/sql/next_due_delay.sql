SELECT EXTRACT(EPOCH FROM (MIN(fire_at) - statement_timestamp()))::double precision
FROM loops.timers
WHERE cancelled_at IS NULL
  AND fired_at IS NULL
