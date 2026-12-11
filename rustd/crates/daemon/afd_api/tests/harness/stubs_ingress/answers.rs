//! What each arm of [`HarnessIngress`] answers across the ingress seam.
//!
//! Split from the types beside it: those say what a test can arrange, and this
//! is how an arrangement becomes the answer a route acts on — the production
//! store's call in one arm, the script's recorded reply in the other. A child
//! module, so it reads [`Scripted`]'s fields without widening them.

use af_core::id::Uuid7;
use af_crypto::secret::SecretBytes;
use af_fleet_runtime::config::ChannelId;
use afd_db::test_util::mint_id;
use afd_http::services::{MentionIngress, WebhookDelivery};
use afd_ingress::slack::{MentionTurn, NoticeOwed, NoticeOwner, Subscriber};
use afd_ingress::{Binding, Delivery, Fanout, Result as IngressResult, Surface};
use afd_turns::{Admitted, Repeated};
use jiff::Timestamp;

use super::{HarnessIngress, Recorded, Scripted};

impl WebhookDelivery for HarnessIngress {
    async fn binding(&self, fleet: &Uuid7, source: &str) -> IngressResult<Option<Binding>> {
        match self {
            Self::Unreachable(ingress) => {
                WebhookDelivery::binding(ingress.as_ref(), fleet, source).await
            }
            Self::Scripted(scripted) => {
                scripted
                    .asked
                    .lock()
                    .expect("no test holds this lock across a panic")
                    .push(source.to_owned());
                Ok(scripted.binding.clone())
            }
        }
    }

    async fn signing_secret(&self, binding: &Binding) -> IngressResult<Option<SecretBytes>> {
        match self {
            Self::Unreachable(ingress) => {
                WebhookDelivery::signing_secret(ingress.as_ref(), binding).await
            }
            Self::Scripted(scripted) => Ok(scripted.secret.clone()),
        }
    }

    async fn platform_secret(
        &self,
        admin_workspace: &Uuid7,
        key: &str,
    ) -> IngressResult<Option<SecretBytes>> {
        match self {
            Self::Unreachable(ingress) => {
                WebhookDelivery::platform_secret(ingress.as_ref(), admin_workspace, key).await
            }
            Self::Scripted(scripted) => Ok(scripted.platform_secret.clone()),
        }
    }

    async fn installation_workspace(
        &self,
        provider: &str,
        installation: &str,
    ) -> IngressResult<Option<Uuid7>> {
        match self {
            Self::Unreachable(ingress) => {
                WebhookDelivery::installation_workspace(ingress.as_ref(), provider, installation)
                    .await
            }
            Self::Scripted(scripted) => Ok(scripted.installation.clone()),
        }
    }

    async fn subscribers(
        &self,
        workspace: &Uuid7,
        provider: &str,
        repository: &str,
        event: &str,
    ) -> IngressResult<Fanout> {
        match self {
            Self::Unreachable(ingress) => {
                WebhookDelivery::subscribers(
                    ingress.as_ref(),
                    workspace,
                    provider,
                    repository,
                    event,
                )
                .await
            }
            Self::Scripted(scripted) => Ok(scripted.fanout()),
        }
    }

    async fn deliver(
        &self,
        surface: Surface,
        binding: &Binding,
        delivery: &Delivery<'_>,
    ) -> IngressResult<Admitted> {
        match self {
            Self::Unreachable(ingress) => {
                WebhookDelivery::deliver(ingress.as_ref(), surface, binding, delivery).await
            }
            Self::Scripted(scripted) => Ok(scripted.append(surface, binding, delivery)),
        }
    }

    async fn provider_subscribers(
        &self,
        workspace: &Uuid7,
        provider: &str,
        event: &str,
    ) -> IngressResult<Fanout> {
        match self {
            Self::Unreachable(ingress) => {
                WebhookDelivery::provider_subscribers(ingress.as_ref(), workspace, provider, event)
                    .await
            }
            Self::Scripted(scripted) => Ok(scripted.fanout()),
        }
    }

    async fn deliver_with_reply(
        &self,
        surface: Surface,
        binding: &Binding,
        delivery: &Delivery<'_>,
        reply: Option<(&'static str, &str)>,
    ) -> IngressResult<Admitted> {
        match self {
            Self::Unreachable(ingress) => {
                WebhookDelivery::deliver_with_reply(
                    ingress.as_ref(),
                    surface,
                    binding,
                    delivery,
                    reply,
                )
                .await
            }
            Self::Scripted(scripted) => Ok(scripted.append(surface, binding, delivery)),
        }
    }
}

impl MentionIngress for HarnessIngress {
    async fn mention_subscribers(
        &self,
        workspace: &Uuid7,
        provider: &str,
        channel: &ChannelId,
    ) -> IngressResult<Vec<Subscriber>> {
        match self {
            Self::Unreachable(ingress) => {
                MentionIngress::mention_subscribers(ingress.as_ref(), workspace, provider, channel)
                    .await
            }
            // A script arranges no chat channel: every mention it sees is one
            // nobody attached a fleet to. The live suite owns routing.
            Self::Scripted(_) => Ok(Vec::new()),
        }
    }

    async fn admit_mention(&self, mention: MentionTurn<'_>) -> IngressResult<Admitted> {
        match self {
            Self::Unreachable(ingress) => {
                MentionIngress::admit_mention(ingress.as_ref(), mention).await
            }
            Self::Scripted(scripted) => {
                let key = format!("{}:{}", mention.team_id, mention.event_id);
                Ok(scripted.claim(&key, mention.fleet))
            }
        }
    }

    // Scripts arrange no channel carrier; the live suite owns binding races.
    async fn notice_owner(
        &self,
        workspace: &Uuid7,
        provider: &str,
        team: &str,
        channel: &ChannelId,
    ) -> IngressResult<Option<NoticeOwner>> {
        match self {
            Self::Unreachable(ingress) => {
                MentionIngress::notice_owner(ingress.as_ref(), workspace, provider, team, channel)
                    .await
            }
            Self::Scripted(_) => Ok(None),
        }
    }

    async fn bind_notice_owner(
        &self,
        workspace: &Uuid7,
        provider: &str,
        team: &str,
        channel: &ChannelId,
        fleet: &Uuid7,
        now: Timestamp,
    ) -> IngressResult<Uuid7> {
        match self {
            Self::Unreachable(ingress) => {
                MentionIngress::bind_notice_owner(
                    ingress.as_ref(),
                    workspace,
                    provider,
                    team,
                    channel,
                    fleet,
                    now,
                )
                .await
            }
            Self::Scripted(_) => Ok(fleet.clone()),
        }
    }

    async fn workspace_active_fleets(&self, workspace: &Uuid7) -> IngressResult<Vec<Subscriber>> {
        match self {
            Self::Unreachable(ingress) => {
                MentionIngress::workspace_active_fleets(ingress.as_ref(), workspace).await
            }
            Self::Scripted(_) => Ok(Vec::new()),
        }
    }

    async fn fleet_workspace(&self, fleet: &Uuid7) -> IngressResult<Option<Uuid7>> {
        match self {
            Self::Unreachable(ingress) => {
                MentionIngress::fleet_workspace(ingress.as_ref(), fleet).await
            }
            Self::Scripted(_) => Ok(None),
        }
    }

    async fn slack_person_allowed(
        &self,
        workspace: &Uuid7,
        team_id: &str,
        user_id: &str,
    ) -> IngressResult<bool> {
        match self {
            Self::Unreachable(ingress) => {
                MentionIngress::slack_person_allowed(ingress.as_ref(), workspace, team_id, user_id)
                    .await
            }
            Self::Scripted(_) => Ok(true),
        }
    }

    async fn owe_notice(&self, owed: NoticeOwed<'_>, now: Timestamp) -> IngressResult<Uuid7> {
        match self {
            Self::Unreachable(ingress) => {
                MentionIngress::owe_notice(ingress.as_ref(), owed, now).await
            }
            Self::Scripted(_) => Ok(owed.owner.clone()),
        }
    }
}

impl Scripted {
    /// The two answers a route acts on, from what this store was told.
    fn fanout(&self) -> Fanout {
        if self.subscribers.is_empty() {
            Fanout::Nobody
        } else {
            Fanout::To(self.subscribers.clone())
        }
    }

    /// Records one append and answers it, repeating the first id for a repeat.
    ///
    /// The claim key is [`afd_ingress`]'s own — `{fleet}:{provider event id}` —
    /// composed here rather than imported because the production one is built
    /// inside `deliver` and never crosses a seam. That duplication is the
    /// reason this cannot stand in for the script: the two could drift, and
    /// only the integration lane would notice.
    fn append(&self, surface: Surface, binding: &Binding, delivery: &Delivery<'_>) -> Admitted {
        let fleet = binding.fleet();
        let key = format!("{fleet}:{}", delivery.event_id);

        let mut log = self
            .log
            .lock()
            .expect("no test holds this lock across a panic");
        let mut claimed = self
            .claimed
            .lock()
            .expect("no test holds this lock across a panic");

        log.push(Recorded {
            surface,
            fleet: fleet.clone(),
            event_id: delivery.event_id.to_owned(),
            actor: delivery.actor.to_owned(),
            request_json: delivery.request_json.to_owned(),
        });

        let replayed = claimed.contains_key(&key);
        let id = claimed.entry(key).or_insert_with(mint_id).clone();

        // The ledger answers a LOGICAL id, so the stub does too: a receipt is
        // what the append returns and is not what a route renders back.
        answer(id, fleet, replayed)
    }

    /// Answers one claim key, repeating its first id for a repeat — the
    /// ledger's rule, for a mention the script admits without a binding.
    fn claim(&self, key: &str, fleet: &Uuid7) -> Admitted {
        let mut claimed = self
            .claimed
            .lock()
            .expect("no test holds this lock across a panic");
        let replayed = claimed.contains_key(key);
        let id = claimed
            .entry(key.to_owned())
            .or_insert_with(mint_id)
            .clone();
        answer(id, fleet, replayed)
    }
}

/// The ledger's answer for one claim, for the fleet the claim was made for.
/// The stub keeps no payload digests, and no ingress producer compares them —
/// only a steer, which never comes here.
fn answer(id: Uuid7, fleet: &Uuid7, replayed: bool) -> Admitted {
    Admitted {
        replayed,
        stored: Repeated {
            id,
            digest: String::new(),
            fleet: fleet.clone(),
            created_at: Timestamp::UNIX_EPOCH,
        },
    }
}
