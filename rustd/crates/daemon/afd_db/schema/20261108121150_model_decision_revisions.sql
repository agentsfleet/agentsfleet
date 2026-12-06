-- Append-only reviewed decision definitions for a catalogue model. `platform_models` selects the
-- current one; run and call snapshots bind the same revision.
CREATE TABLE model.decision_revisions (
    id UUID PRIMARY KEY,
    platform_model_id UUID NOT NULL REFERENCES model.platform_models(id) ON DELETE CASCADE,
    revision TEXT NOT NULL,
    definition JSONB NOT NULL,
    created_at TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT uq_decision_revisions_model_revision UNIQUE (platform_model_id, revision),
    -- Lets a decision quote in `platform_model_prices` prove the owning model beside the revision.
    CONSTRAINT uq_decision_revisions_id_model UNIQUE (id, platform_model_id)
);

CREATE FUNCTION model.decision_revisions_refuse_update() RETURNS trigger AS $$
BEGIN
    RAISE EXCEPTION 'decision_revisions is append-only';
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_decision_revisions_refuse_update
    BEFORE UPDATE ON model.decision_revisions
    FOR EACH ROW EXECUTE FUNCTION model.decision_revisions_refuse_update();

GRANT SELECT, INSERT ON model.decision_revisions TO api_runtime;

-- Proves `decision_revision_id` belongs to the same `platform_models` row without a
-- `SECURITY DEFINER` trigger, leveraging `uq_decision_revisions_id_model` (`M265_002` S13).
ALTER TABLE model.platform_models
    ADD CONSTRAINT fk_platform_models_decision_revision
        FOREIGN KEY (decision_revision_id, id)
        REFERENCES model.decision_revisions (id, platform_model_id)
        DEFERRABLE INITIALLY DEFERRED;
