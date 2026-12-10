-- The only row money moves on; amounts are nanodollars. Active credit tranches and per-attempt
-- holds increment `reserved_nanos` atomically so available spendable balance is
-- `balance_nanos - reserved_nanos`. The async settler debits settled `billing.usage_events` from
-- `balance_nanos` and releases depleted/expired reservations in one transaction.
CREATE TABLE billing.wallets (
    tenant_id      UUID PRIMARY KEY REFERENCES identity.tenants(id) ON DELETE CASCADE,
    balance_nanos  BIGINT NOT NULL,
    reserved_nanos BIGINT NOT NULL DEFAULT 0,
    exhausted_at   TIMESTAMPTZ(3),
    created_at     TIMESTAMPTZ(3) NOT NULL,
    updated_at     TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT ck_wallets_reserved_non_negative CHECK (reserved_nanos >= 0)
) WITH (fillfactor = 70);

GRANT SELECT, INSERT, UPDATE, DELETE ON billing.wallets TO api_runtime;
