-- The apps a person can connect: what each one is called, where it signs a
-- person in and what it asks for. The apps playbook publishes them, and every
-- daemon reads a row when it is asked about that app.
CREATE TABLE connector.apps (
    provider TEXT PRIMARY KEY,
    manifest JSONB NOT NULL,
    created_at TIMESTAMPTZ(3) NOT NULL,
    updated_at TIMESTAMPTZ(3) NOT NULL
);

GRANT SELECT ON connector.apps TO api_runtime;
