-- Immutable, reviewed definitions read by the hosted connector registry and the seeder.
-- The external provider key and manifest digest identify a revision.
CREATE TABLE connector.provider_versions (
    provider TEXT NOT NULL,
    revision TEXT NOT NULL,
    manifest JSONB NOT NULL,
    created_at TIMESTAMPTZ(3) NOT NULL,
    PRIMARY KEY (provider, revision)
);
CREATE FUNCTION connector.provider_versions_refuse_update() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'provider_versions is append-only';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_provider_versions_refuse_update
    BEFORE UPDATE ON connector.provider_versions
    FOR EACH ROW EXECUTE FUNCTION connector.provider_versions_refuse_update();

GRANT SELECT ON connector.provider_versions TO api_runtime;
