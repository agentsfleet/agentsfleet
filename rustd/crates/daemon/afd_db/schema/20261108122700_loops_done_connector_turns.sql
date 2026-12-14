-- An answer owed to a destination until delivered or abandoned. A lane is one (provider,
-- workspace) pair ordered by `sequence`. Every claim writes a fresh `receipt` and every later
-- write matches it, so a lapsed holder's late write changes nothing. `workspace_id` names the
-- lane and is no foreign key: a workspace's deletion reaches its deliveries through its fleets.
CREATE TABLE loops.done_connector_turns (
    id              UUID PRIMARY KEY,
    sequence        BIGINT GENERATED ALWAYS AS IDENTITY,
    fleet_id        UUID   NOT NULL REFERENCES fleet.fleets(id) ON DELETE CASCADE,
    workspace_id    UUID   NOT NULL,
    provider        TEXT   NOT NULL,
    destination     TEXT   NOT NULL,
    -- No FK on `turn_id`: deliveries cascade through `fleet_id`, and a turn is never deleted
    -- independently of its fleet (`M265_002` TS6.2).
    turn_id         UUID   NOT NULL,
    answer          TEXT   NOT NULL,
    receipt         UUID NOT NULL,
    claim_expires_at TIMESTAMPTZ(3) NOT NULL,
    delivered_at    TIMESTAMPTZ(3),
    attempt_count   BIGINT NOT NULL,
    abandoned_at    TIMESTAMPTZ(3),
    created_at      TIMESTAMPTZ(3) NOT NULL,
    updated_at      TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT uq_done_connector_turns_fleet_id_turn_id UNIQUE (fleet_id, turn_id)
);

CREATE INDEX idx_done_connector_turns_open_lane
    ON loops.done_connector_turns (provider, workspace_id, sequence)
    WHERE delivered_at IS NULL AND abandoned_at IS NULL;

GRANT SELECT, INSERT, UPDATE ON loops.done_connector_turns TO api_runtime;
