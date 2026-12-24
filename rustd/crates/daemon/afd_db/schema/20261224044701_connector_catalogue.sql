-- The registry loads the current revision and the seeder reads its generation.
-- The external provider key stays stable through edits and retirement.
CREATE TABLE connector.catalogue (
    provider TEXT PRIMARY KEY,
    revision TEXT NOT NULL,
    generation BIGINT NOT NULL,
    created_at TIMESTAMPTZ(3) NOT NULL,
    updated_at TIMESTAMPTZ(3) NOT NULL,
    FOREIGN KEY (provider, revision) REFERENCES connector.provider_versions (provider, revision)
);
GRANT SELECT ON connector.catalogue TO api_runtime;
