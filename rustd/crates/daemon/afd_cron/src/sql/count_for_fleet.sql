SELECT COUNT(*)::bigint AS total,
       COUNT(*) FILTER (WHERE source = 'fleet')::bigint AS fleet_authored
  FROM fleet.schedules
 WHERE fleet_id = $1
