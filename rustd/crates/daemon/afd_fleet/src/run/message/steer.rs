//! The sender's work or a receipt that ends here, before admission.
use af_core::id::Uuid7;
use af_wire::steer_verb::FleetSteerIntent;
use af_wire::turn::FleetSteerBody;
use afd_turns::view::{FleetSteer, fleet_actor};

use super::require_active_fleet;
use crate::error::Result;
use crate::run::{RunService, Standing};

/// The previous pair plus this message is the history for the next side.
const PREVIOUS_PAIR: usize = 2;

/// The only outcome which needs a target turn is new work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SteerSender {
    /// The sender confirmed receipt without sending another message.
    Acknowledged,
    /// Both sides repeated their previous messages without a change.
    Unchanged,
    /// Masked work for the target, serialized once for admission.
    Work {
        /// The fingerprint used for retries.
        fingerprint: String,
        /// The attributed message for the target's live frame.
        message: String,
        /// The durable request including the bounded exchange.
        request_json: String,
    },
}

impl RunService {
    /// Acknowledgments cost no secret lookup. For work, derive the exchange
    /// from the proved actor and the same masked words the target will see.
    ///
    /// # Errors
    /// As for [`Self::masked`], or if the steer cannot be serialized.
    pub async fn sender(
        &self,
        standing: &Standing,
        target: &Uuid7,
        intent: FleetSteerIntent,
        text: &str,
    ) -> Result<SteerSender> {
        require_active_fleet(standing)?;
        if intent == FleetSteerIntent::Acknowledgment {
            return Ok(SteerSender::Acknowledged);
        }
        let text = self.mask_with(standing, text).await?;
        let fingerprint = FleetSteer::fingerprint(&text);
        let prior = if !standing.exchange.is_empty() && standing.actor == fleet_actor(target) {
            standing.exchange.as_slice()
        } else {
            &[]
        };
        // A:x → B:y → A:x → B:y. Compare both directions so the same
        // answer to a different question is delivered. A different peer,
        // a new root or changed words continue without a hop limit.
        if let [latest, previous, first] = prior
            && latest == first
            && previous == &fingerprint
        {
            return Ok(SteerSender::Unchanged);
        }
        let mut body = FleetSteerBody::new(
            &text,
            standing.fleet_id.as_str(),
            &standing.fleet_name,
            standing.turn_id.as_str(),
        );
        body.exchange = std::iter::once(&fingerprint)
            .chain(prior.iter().take(PREVIOUS_PAIR))
            .cloned()
            .collect();
        let request_json = serde_json::to_string(&body).map_err(af_core::json::Unreadable::from)?;
        Ok(SteerSender::Work {
            fingerprint,
            message: body.message.into_owned(),
            request_json,
        })
    }
}
