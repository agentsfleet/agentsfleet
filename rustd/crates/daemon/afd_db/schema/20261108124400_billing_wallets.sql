-- The only row money moves on; amounts are nanodollars. Synchronous billing triggers
-- debit `balance_nanos` atomically on every inserted `billing.usage_events` row and
-- stamp `exhausted_at` when `balance_nanos` reaches or crosses zero.
CREATE TABLE billing.wallets (
    tenant_id      UUID PRIMARY KEY REFERENCES identity.tenants(id) ON DELETE CASCADE,
    balance_nanos  BIGINT NOT NULL,
    exhausted_at   TIMESTAMPTZ(3),
    created_at     TIMESTAMPTZ(3) NOT NULL,
    updated_at     TIMESTAMPTZ(3) NOT NULL
) WITH (fillfactor = 70);

GRANT SELECT, INSERT, UPDATE, DELETE ON billing.wallets TO api_runtime;
