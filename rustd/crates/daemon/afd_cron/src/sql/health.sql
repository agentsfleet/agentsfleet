SELECT COUNT(*) FILTER (WHERE desired_status = 'active') AS active,
       COUNT(*) FILTER (WHERE desired_status = 'paused') AS paused,
       0::bigint AS deleting,
       COUNT(*) FILTER (WHERE desired_status = 'active') AS synced,
       0::bigint AS syncing,
       0::bigint AS failed,
       (SELECT COUNT(*)
          FROM thread.timers
         WHERE timer_type = 'one_shot'
           AND cancelled_at IS NULL
           AND fired_at IS NULL
           AND fire_at < $1) AS overdue_once
  FROM fleet.schedules
