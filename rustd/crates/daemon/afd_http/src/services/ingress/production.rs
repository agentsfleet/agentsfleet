//! Production [`WebhookIngress`] implementation delegating directly to [`afd_ingress::Ingress`].

use af_core::id::Uuid7;
use af_crypto::secret::SecretBytes;
use af_fleet_runtime::config::ChannelId;
use afd_ingress::slack::{MentionTurn, NoticeOwed, NoticeOwner, Subscriber};
use afd_ingress::{Binding, Delivery, Fanout, Ingress, Result as IngressResult, Surface};
use afd_turns::Admitted;
use jiff::Timestamp;

use super::WebhookIngress;

impl WebhookIngress for Ingress {
    fn binding(
        &self,
        fleet: &Uuid7,
        source: &str,
    ) -> impl Future<Output = IngressResult<Option<Binding>>> + Send {
        Self::binding(self, fleet, source)
    }

    fn signing_secret(
        &self,
        binding: &Binding,
    ) -> impl Future<Output = IngressResult<Option<SecretBytes>>> + Send {
        Self::signing_secret(self, binding)
    }

    fn platform_secret(
        &self,
        admin_workspace: &Uuid7,
        key: &str,
    ) -> impl Future<Output = IngressResult<Option<SecretBytes>>> + Send {
        Self::platform_secret(self, admin_workspace, key)
    }

    fn installation_workspace(
        &self,
        provider: &str,
        installation: &str,
    ) -> impl Future<Output = IngressResult<Option<Uuid7>>> + Send {
        Self::installation_workspace(self, provider, installation)
    }

    fn subscribers(
        &self,
        workspace: &Uuid7,
        provider: &str,
        repository: &str,
        event: &str,
    ) -> impl Future<Output = IngressResult<Fanout>> + Send {
        Self::subscribers(self, workspace, provider, repository, event)
    }

    fn deliver(
        &self,
        surface: Surface,
        binding: &Binding,
        delivery: &Delivery<'_>,
    ) -> impl Future<Output = IngressResult<Admitted>> + Send {
        Self::deliver(self, surface, binding, delivery)
    }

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

    fn provider_subscribers(
        &self,
        workspace: &Uuid7,
        provider: &str,
        event: &str,
    ) -> impl Future<Output = IngressResult<Fanout>> + Send {
        Self::provider_subscribers(self, workspace, provider, event)
    }

    fn deliver_with_reply(
        &self,
        surface: Surface,
        binding: &Binding,
        delivery: &Delivery<'_>,
        reply: Option<(&'static str, &str)>,
    ) -> impl Future<Output = IngressResult<Admitted>> + Send {
        Self::deliver_with_reply(self, surface, binding, delivery, reply)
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
