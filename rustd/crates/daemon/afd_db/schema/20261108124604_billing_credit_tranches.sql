-- Per-replica leased credit buckets backing in-memory mid-run spend authorization.
-- Active rows contribute `leased_nanos` to `billing.wallets.reserved_nanos`; depleted tranches
-- release once their usage events settle, and crashed-replica tranches release after `expires_at`.
CREATE TABLE billing.credit_tranches (
    id              UUID PRIMARY KEY,
    tenant_id       UUID NOT NULL REFERENCES identity.tenants(id) ON DELETE CASCADE,
    replica_id      UUID NOT NULL,
    tier            TEXT NOT NULL,
    leased_nanos    BIGINT NOT NULL,
    consumed_nanos  BIGINT NOT NULL DEFAULT 0,
    expires_at      TIMESTAMPTZ(3) NOT NULL,
    depleted_at     TIMESTAMPTZ(3),
    released_at     TIMESTAMPTZ(3),
    created_at      TIMESTAMPTZ(3) NOT NULL,
    updated_at      TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT ck_credit_tranches_amounts
        CHECK (leased_nanos > 0 AND consumed_nanos >= 0 AND consumed_nanos <= leased_nanos)
) WITH (fillfactor = 70);

CREATE INDEX idx_credit_tranches_active_expiry
    ON billing.credit_tranches (expires_at ASC, id ASC)
    WHERE released_at IS NULL;

CREATE INDEX idx_credit_tranches_replica_active
    ON billing.credit_tranches (replica_id, id)
    WHERE released_at IS NULL;

CREATE INDEX idx_credit_tranches_tenant_active
    ON billing.credit_tranches (tenant_id, id)
    WHERE released_at IS NULL;

GRANT SELECT, INSERT, UPDATE, DELETE ON billing.credit_tranches TO api_runtime;
