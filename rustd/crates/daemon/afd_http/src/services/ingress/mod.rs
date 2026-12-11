//! Signed-ingress seams split by responsibility: [`WebhookDelivery`] for
//! signature-verified webhook fan-out and [`MentionIngress`] for chat mention
//! routing, composed under [`WebhookIngress`].

mod mention;
mod webhook;

pub use self::mention::MentionIngress;
pub use self::webhook::WebhookDelivery;

/// Combined ingress seam satisfied by any store implementing both
/// [`WebhookDelivery`] and [`MentionIngress`].
pub trait WebhookIngress: WebhookDelivery + MentionIngress {}

impl<T: WebhookDelivery + MentionIngress> WebhookIngress for T {}

/// The vault key the approval signing secret is stored under.
pub const APPROVAL_IDENTITY: &str = "approval-signing";

#[cfg(test)]
mod tests;
