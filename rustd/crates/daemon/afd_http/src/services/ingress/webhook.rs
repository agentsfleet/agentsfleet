//! Webhook verification, installation lookup, subscriber fan-out, and turn delivery.

use af_core::id::Uuid7;
use af_crypto::secret::SecretBytes;
use afd_ingress::{Binding, Delivery, Fanout, Ingress, Result as IngressResult, Surface};
use afd_turns::Admitted;

/// Signed webhook verification and delivery seam.
pub trait WebhookDelivery: Send + Sync + std::fmt::Debug + 'static {
    /// What this fleet's row says about receiving a signed delivery.
    fn binding(
        &self,
        fleet: &Uuid7,
        source: &str,
    ) -> impl Future<Output = IngressResult<Option<Binding>>> + Send;

    /// The shared secret this fleet's provider signs with.
    fn signing_secret(
        &self,
        binding: &Binding,
    ) -> impl Future<Output = IngressResult<Option<SecretBytes>>> + Send;

    /// The App's own signing secret, held by the platform admin workspace.
    fn platform_secret(
        &self,
        admin_workspace: &Uuid7,
        key: &str,
    ) -> impl Future<Output = IngressResult<Option<SecretBytes>>> + Send;

    /// The workspace a provider's App installation was connected to.
    fn installation_workspace(
        &self,
        provider: &str,
        installation: &str,
    ) -> impl Future<Output = IngressResult<Option<Uuid7>>> + Send;

    /// The fleets that subscribed to this repository and event.
    fn subscribers(
        &self,
        workspace: &Uuid7,
        provider: &str,
        repository: &str,
        event: &str,
    ) -> impl Future<Output = IngressResult<Fanout>> + Send;

    /// Active fleets in `workspace` subscribed to `provider` events.
    fn provider_subscribers(
        &self,
        workspace: &Uuid7,
        provider: &str,
        event: &str,
    ) -> impl Future<Output = IngressResult<Fanout>> + Send;

    /// Admits one verified delivery, at most once however often it arrives.
    fn deliver(
        &self,
        surface: Surface,
        binding: &Binding,
        delivery: &Delivery<'_>,
    ) -> impl Future<Output = IngressResult<Admitted>> + Send;

    /// Admits one verified delivery with an optional outbound reply target.
    fn deliver_with_reply(
        &self,
        surface: Surface,
        binding: &Binding,
        delivery: &Delivery<'_>,
        reply: Option<(&'static str, &str)>,
    ) -> impl Future<Output = IngressResult<Admitted>> + Send;
}

impl WebhookDelivery for Ingress {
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

    fn provider_subscribers(
        &self,
        workspace: &Uuid7,
        provider: &str,
        event: &str,
    ) -> impl Future<Output = IngressResult<Fanout>> + Send {
        Self::provider_subscribers(self, workspace, provider, event)
    }

    fn deliver(
        &self,
        surface: Surface,
        binding: &Binding,
        delivery: &Delivery<'_>,
    ) -> impl Future<Output = IngressResult<Admitted>> + Send {
        Self::deliver(self, surface, binding, delivery)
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
}
