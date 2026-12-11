//! Chat mention routing, notice ownership, and Slack person-link verification.

use af_core::id::Uuid7;
use af_fleet_runtime::config::ChannelId;
use afd_ingress::slack::{MentionTurn, NoticeOwed, NoticeOwner, Subscriber};
use afd_ingress::{Ingress, Result as IngressResult};
use afd_turns::Admitted;
use jiff::Timestamp;

/// Chat mention routing and notice ownership seam.
pub trait MentionIngress: Send + Sync + std::fmt::Debug + 'static {
    /// The fleets in `workspace` attached to `channel` on `provider`.
    fn mention_subscribers(
        &self,
        workspace: &Uuid7,
        provider: &str,
        channel: &ChannelId,
    ) -> impl Future<Output = IngressResult<Vec<Subscriber>>> + Send;

    /// Admits one routed mention, at most once however often it arrives.
    fn admit_mention(
        &self,
        mention: MentionTurn<'_>,
    ) -> impl Future<Output = IngressResult<Admitted>> + Send;

    /// The fleet bound as a chat channel's notice owner in `workspace`, when one is.
    fn notice_owner(
        &self,
        workspace: &Uuid7,
        provider: &str,
        team: &str,
        channel: &ChannelId,
    ) -> impl Future<Output = IngressResult<Option<NoticeOwner>>> + Send;

    /// Binds `fleet` as the channel's notice owner unless `workspace` already has one bound.
    fn bind_notice_owner(
        &self,
        workspace: &Uuid7,
        provider: &str,
        team: &str,
        channel: &ChannelId,
        fleet: &Uuid7,
        now: Timestamp,
    ) -> impl Future<Output = IngressResult<Uuid7>> + Send;

    /// Active fleets in `workspace` for direct messages and unconfigured hints.
    fn workspace_active_fleets(
        &self,
        workspace: &Uuid7,
    ) -> impl Future<Output = IngressResult<Vec<Subscriber>>> + Send;

    /// Owning workspace of `fleet`, or `None` if absent.
    fn fleet_workspace(
        &self,
        fleet: &Uuid7,
    ) -> impl Future<Output = IngressResult<Option<Uuid7>>> + Send;

    /// Whether Slack `(team_id, user_id)` is linked to a current workspace member.
    fn slack_person_allowed(
        &self,
        workspace: &Uuid7,
        team_id: &str,
        user_id: &str,
    ) -> impl Future<Output = IngressResult<bool>> + Send;

    /// Owes deterministic routing text through the ordinary outbound ledger.
    fn owe_notice(
        &self,
        owed: NoticeOwed<'_>,
        now: Timestamp,
    ) -> impl Future<Output = IngressResult<Uuid7>> + Send;
}

impl MentionIngress for Ingress {
    fn mention_subscribers(
        &self,
        workspace: &Uuid7,
        provider: &str,
        channel: &ChannelId,
    ) -> impl Future<Output = IngressResult<Vec<Subscriber>>> + Send {
        Self::mention_subscribers(self, workspace, provider, channel)
    }

    fn admit_mention(
        &self,
        mention: MentionTurn<'_>,
    ) -> impl Future<Output = IngressResult<Admitted>> + Send {
        Self::admit_mention(self, mention)
    }

    fn notice_owner(
        &self,
        workspace: &Uuid7,
        provider: &str,
        team: &str,
        channel: &ChannelId,
    ) -> impl Future<Output = IngressResult<Option<NoticeOwner>>> + Send {
        Self::notice_owner(self, workspace, provider, team, channel)
    }

    fn bind_notice_owner(
        &self,
        workspace: &Uuid7,
        provider: &str,
        team: &str,
        channel: &ChannelId,
        fleet: &Uuid7,
        now: Timestamp,
    ) -> impl Future<Output = IngressResult<Uuid7>> + Send {
        Self::bind_notice_owner(self, workspace, provider, team, channel, fleet, now)
    }

    fn workspace_active_fleets(
        &self,
        workspace: &Uuid7,
    ) -> impl Future<Output = IngressResult<Vec<Subscriber>>> + Send {
        Self::workspace_active_fleets(self, workspace)
    }

    fn fleet_workspace(
        &self,
        fleet: &Uuid7,
    ) -> impl Future<Output = IngressResult<Option<Uuid7>>> + Send {
        Self::fleet_workspace(self, fleet)
    }

    fn slack_person_allowed(
        &self,
        workspace: &Uuid7,
        team_id: &str,
        user_id: &str,
    ) -> impl Future<Output = IngressResult<bool>> + Send {
        Self::slack_person_allowed(self, workspace, team_id, user_id)
    }

    fn owe_notice(
        &self,
        owed: NoticeOwed<'_>,
        now: Timestamp,
    ) -> impl Future<Output = IngressResult<Uuid7>> + Send {
        Self::owe_notice(self, owed, now)
    }
}
