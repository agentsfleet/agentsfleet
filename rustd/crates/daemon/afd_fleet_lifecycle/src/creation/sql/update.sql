-- One change to a locked fleet's row, under the tag its caller checked.
--
-- $1 fleet · $2 workspace · $3 status · $4 name · $5 model · $6 HTTP egress · $7 package domains ·
-- $8 output_provider · $9 output_address · $10 output_mode
UPDATE fleet.fleets
   SET status = $3, name = $4, tenant_model_id = $5, http_egress = $6, package_domains = $7,
       output_provider = $8, output_address = $9, output_mode = $10,
       resource_version = resource_version + 1, updated_at = now()
 WHERE id = $1 AND workspace_id = $2
