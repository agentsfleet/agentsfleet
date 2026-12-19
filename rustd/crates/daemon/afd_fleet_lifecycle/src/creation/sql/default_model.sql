-- The workspace owner's runtime default: its selected tenant model, or no row for the
-- platform default when it selected none.
--
-- $1 tenant
SELECT m.id
  FROM model.tenant_models m
 WHERE m.tenant_id = $1 AND m.selected
