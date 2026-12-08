-- Per-attempt credit holds for low-balance wallets below the tranche threshold.
-- Each active row contributes `held_nanos` to `billing.wallets.reserved_nanos` so parallel run
-- assignments cannot overdraw a low-balance wallet.
CREATE TABLE billing.credit_holds (
    id            UUID PRIMARY KEY,
    tenant_id     UUID NOT NULL REFERENCES identity.tenants(id) ON DELETE CASCADE,
    attempt_id    UUID NOT NULL,
    held_nanos    BIGINT NOT NULL,
    settle_ready  BOOLEAN NOT NULL DEFAULT FALSE,
    expires_at    TIMESTAMPTZ(3) NOT NULL,
    released_at   TIMESTAMPTZ(3),
    created_at    TIMESTAMPTZ(3) NOT NULL,
    updated_at    TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT uq_credit_holds_attempt_id UNIQUE (attempt_id),
    CONSTRAINT ck_credit_holds_positive CHECK (held_nanos > 0)
) WITH (fillfactor = 70);

CREATE INDEX idx_credit_holds_active_expiry
    ON billing.credit_holds (expires_at ASC, id ASC)
    WHERE released_at IS NULL;

CREATE INDEX idx_credit_holds_tenant_active
    ON billing.credit_holds (tenant_id, id)
    WHERE released_at IS NULL;

GRANT SELECT, INSERT, UPDATE, DELETE ON billing.credit_holds TO api_runtime;
