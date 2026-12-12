UPDATE fleet.tasks
SET target = jsonb_set(jsonb_set(target, '{head}', to_jsonb($3::text)), '{tree}', to_jsonb($4::text)),
    version = version + 1,
    updated_at = now()
WHERE id = $1 AND target->>'head' = $2
