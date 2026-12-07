-- One bounded manifest page of a checkpoint or of a retained repository base, exactly one of the
-- two. Page identities are allocated with their owner; a page's first complete body is final.
CREATE TABLE runner.checkpoint_pages (
    id UUID PRIMARY KEY,
    checkpoint_id UUID REFERENCES runner.checkpoints (id) ON DELETE CASCADE,
    checkpoint_base_id UUID REFERENCES runner.checkpoint_bases (id) ON DELETE CASCADE,
    page_number INTEGER NOT NULL CHECK (page_number >= 0),
    digest TEXT,
    body BYTEA,
    created_at TIMESTAMPTZ(3) NOT NULL,
    updated_at TIMESTAMPTZ(3) NOT NULL,
    CONSTRAINT ck_checkpoint_pages_one_owner CHECK (num_nonnulls(checkpoint_id, checkpoint_base_id) = 1),
    CONSTRAINT ck_checkpoint_pages_body CHECK ((digest IS NULL) = (body IS NULL))
);

-- A page has one owner (`ck_checkpoint_pages_one_owner`), so each owner's key holds only its pages.
CREATE UNIQUE INDEX uq_checkpoint_pages_checkpoint_id_page_number
    ON runner.checkpoint_pages (checkpoint_id, page_number) WHERE checkpoint_id IS NOT NULL;
CREATE UNIQUE INDEX uq_checkpoint_pages_checkpoint_base_id_page_number
    ON runner.checkpoint_pages (checkpoint_base_id, page_number) WHERE checkpoint_base_id IS NOT NULL;

CREATE FUNCTION runner.checkpoint_pages_freeze() RETURNS trigger AS $$
BEGIN
    IF OLD.body IS NOT NULL OR
       ROW(NEW.id, NEW.checkpoint_id, NEW.checkpoint_base_id, NEW.page_number) IS DISTINCT FROM
       ROW(OLD.id, OLD.checkpoint_id, OLD.checkpoint_base_id, OLD.page_number) THEN
        RAISE EXCEPTION 'completed checkpoint pages are immutable';
    END IF;
    RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER trg_checkpoint_pages_freeze BEFORE UPDATE ON runner.checkpoint_pages
    FOR EACH ROW EXECUTE FUNCTION runner.checkpoint_pages_freeze();

GRANT SELECT, INSERT, UPDATE, DELETE ON runner.checkpoint_pages TO api_runtime;

-- Walk a checkpoint's delta chain from head (depth 0) through its full-manifest ancestor.
-- Callers that want strict ancestors filter `WHERE depth > 0`.
CREATE FUNCTION runner.checkpoint_chain(p_head_id UUID)
RETURNS TABLE (id UUID, depth INTEGER)
LANGUAGE SQL STABLE PARALLEL SAFE
SET search_path = pg_catalog, runner
AS $$
    WITH RECURSIVE chain (id, depth) AS (
        SELECT p_head_id, 0 WHERE p_head_id IS NOT NULL
        UNION ALL
        SELECT c.parent_checkpoint_id, chain.depth + 1
        FROM runner.checkpoints c
        JOIN chain ON c.id = chain.id
        WHERE c.parent_checkpoint_id IS NOT NULL
    ) CYCLE id SET is_cycle USING path
    SELECT c.id, c.depth FROM chain c WHERE NOT c.is_cycle;
$$;

GRANT EXECUTE ON FUNCTION runner.checkpoint_chain(UUID) TO api_runtime;
