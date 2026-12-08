SELECT settled_events,
       oldest_created_at,
       expired_high_tranches,
       expired_mid_tranches,
       released_holds
  FROM billing.settle_usage_events($1, $2, $3)
