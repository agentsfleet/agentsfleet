-- Whether a workspace has connected a provider account that can receive fleet reports.
--
-- $1 workspace · $2 provider
SELECT EXISTS (
    SELECT 1 FROM connector.installs WHERE workspace_id = $1 AND provider = $2
)
