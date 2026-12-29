-- $1 provider, $2 deployed model. The caller holds the catalogue version row.
SELECT inference FROM model.platform_models WHERE provider = $1 AND model_name = $2
