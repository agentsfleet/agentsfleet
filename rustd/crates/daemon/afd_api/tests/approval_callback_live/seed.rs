//! Slack member seeding and callback payload builders for `approval_callback_live`.

use afd_db::test_util::mint_id;

use super::fixture::{Fixture, SLACK_MEMBER};

impl Fixture {
    /// Links the fixture's person as [`SLACK_MEMBER`] of [`Self::slack_team`],
    /// the pair a callback must name to resolve a card.
    pub(super) async fn link_slack_member(&self) {
        let install = mint_id();
        let mut connection = self.database.acquire().await.expect("an API connection");
        sqlx::query(
            "INSERT INTO connector.installs (id, provider, external_account_id, workspace_id, created_at, updated_at) \
             VALUES ($1, 'slack', $2, $3, NOW(), NOW())",
        )
        .bind(&install)
        .bind(&self.slack_team)
        .bind(&self.workspace)
        .execute(&mut *connection)
        .await
        .expect("the Slack install seeds");
        sqlx::query(
            "INSERT INTO connector.person_links (workspace_id, install_id, team_id, external_user_id, user_id, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, NOW(), NOW())",
        )
        .bind(&self.workspace)
        .bind(&install)
        .bind(&self.slack_team)
        .bind(SLACK_MEMBER)
        .bind(&self.user)
        .execute(&mut *connection)
        .await
        .expect("the person link seeds");
    }

    /// An approver's answer as Slack posts it, pressed by the linked member.
    pub(super) fn answer(&self, action: &str, decision: &str) -> String {
        serde_json::json!({
            "action_id": action,
            "decision": decision,
            "team": {"id": self.slack_team},
            "user": {"id": SLACK_MEMBER},
        })
        .to_string()
    }
}
