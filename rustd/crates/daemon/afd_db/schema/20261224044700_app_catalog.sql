-- The apps a person can connect: what each one is called, where it signs a
-- person in and what it asks for. The apps playbook publishes them, and every
-- daemon reads a row when it is asked about that app.
CREATE TABLE app.catalog (
    provider TEXT PRIMARY KEY,
    manifest JSONB NOT NULL,
    created_at TIMESTAMPTZ(3) NOT NULL,
    updated_at TIMESTAMPTZ(3) NOT NULL
);

GRANT SELECT ON app.catalog TO api_runtime;
