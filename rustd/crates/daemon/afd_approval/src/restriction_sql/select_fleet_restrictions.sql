SELECT r.id, r.resource_namespace, r.resource_name, r.actor, r.created_at,
       open_card.id AS pending_gate_id
FROM fleet.fleets f
LEFT JOIN fleet.access_restrictions r ON r.fleet_id = f.id
LEFT JOIN fleet.approvals open_card
       ON open_card.fleet_id = r.fleet_id
      AND open_card.resource_namespace = r.resource_namespace
      AND open_card.resource_name = r.resource_name
      AND open_card.resolved_at IS NULL
WHERE f.id = $1 AND f.workspace_id = $2
ORDER BY r.created_at DESC NULLS LAST, r.id DESC NULLS LAST
