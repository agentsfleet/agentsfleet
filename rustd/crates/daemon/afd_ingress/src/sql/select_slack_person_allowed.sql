-- Verifies a Slack user is linked to a current member of the workspace via connector.person_links.
--
-- $1 workspace · $2 slack:{team}:{user} actor · $3 provider · $4 actor regex · $5 separator
SELECT COALESCE(connector.slack_person_allowed($1, $2, $3, $4, $5), FALSE)
