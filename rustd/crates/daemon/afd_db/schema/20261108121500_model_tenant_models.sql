-- `secret_id` points at the `vault.secrets` row, never the plaintext secret. NULL `workspace_id`
-- and `secret_id` mean the source workspace was removed; the model row is kept for history.
-- `selected` marks the tenant's chosen model, read by provider selection, the registry's active
-- flag, setup's default model and the preference signals; no selected row means the platform
-- default. Activation moves it with one UPDATE, so the one-per-tenant exclusion is deferrable:
-- a non-deferrable unique index checks each row as it changes and refuses the swap mid-statement.
CREATE TABLE model.tenant_models (
    id           UUID PRIMARY KEY,
    tenant_id    UUID    NOT NULL REFERENCES identity.tenants(id) ON DELETE CASCADE,
    workspace_id UUID,
    model_name   TEXT    NOT NULL,
    secret_id    UUID,
    selected     BOOLEAN NOT NULL,
    created_at   TIMESTAMPTZ(3) NOT NULL,
    updated_at   TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT chk_tenant_models_workspace_and_secret_paired
        CHECK ((workspace_id IS NULL) = (secret_id IS NULL)),
    CONSTRAINT fk_tenant_models_workspace
        FOREIGN KEY (workspace_id, tenant_id)
        REFERENCES identity.workspaces (id, tenant_id)
        ON DELETE SET NULL (workspace_id),
    CONSTRAINT fk_tenant_models_secret
        FOREIGN KEY (secret_id, workspace_id)
        REFERENCES vault.secrets (id, workspace_id),
    CONSTRAINT uq_tenant_models_tenant_workspace_model_secret
        UNIQUE (tenant_id, workspace_id, model_name, secret_id),
    CONSTRAINT ex_tenant_models_one_selected
        EXCLUDE USING btree (tenant_id WITH =) WHERE (selected)
        DEFERRABLE INITIALLY IMMEDIATE
);

CREATE INDEX idx_tenant_models_tenant_id_created_at
    ON model.tenant_models (tenant_id, created_at DESC);

CREATE INDEX idx_tenant_models_workspace_id
    ON model.tenant_models (workspace_id) WHERE workspace_id IS NOT NULL;

-- Backs `fk_tenant_models_secret` checks on `DELETE FROM vault.secrets` without scanning the table.
CREATE INDEX idx_tenant_models_secret_scope
    ON model.tenant_models (secret_id, workspace_id) WHERE secret_id IS NOT NULL;

-- When workspace deletion fires `ON DELETE SET NULL (workspace_id)`, clear `secret_id` in the
-- same row rewrite so both columns become NULL together before `fk_tenant_models_secret` checks
-- at statement end (`M265_002` S15).
CREATE FUNCTION model.tenant_models_clear_secret_on_workspace_null() RETURNS trigger AS $$
BEGIN
    NEW.secret_id := NULL;
    RETURN NEW;
END
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_tenant_models_clear_secret_on_workspace_null
    BEFORE UPDATE OF workspace_id ON model.tenant_models
    FOR EACH ROW
    WHEN (NEW.workspace_id IS NULL AND OLD.secret_id IS NOT NULL)
    EXECUTE FUNCTION model.tenant_models_clear_secret_on_workspace_null();

GRANT SELECT, INSERT, UPDATE, DELETE ON model.tenant_models TO api_runtime;
