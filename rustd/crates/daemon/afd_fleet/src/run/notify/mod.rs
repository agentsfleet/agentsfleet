//! Daemon-owned push notifications under the run's fence.
//!
//! Reads the deployment's `app-pushover` (`platform_key`) bag from the system
//! workspace and the run's workspace `pushover` (`connection`) row, masks fleet
//! static secrets from message and title, and delivers through
//! [`af_providers::notify::Vendor`]. Neither credential ever crosses to a
//! runner or model. No egress restriction applies and no allowance cap is
//! enforced here: Pushover's HTTP 429 is reported verbatim to the model and
//! operator.

pub mod failure;

use std::sync::Arc;

use af_core::error_code::ErrorCode;
use af_core::id::Uuid7;
use af_crypto::secret::SecretString;
use af_providers::notify::{NotifyFailure, OutboundNotification, Pushover, Vendor};
use af_wire::notify::{NOTIFY_DEADLINE, NotifyPriority, NotifyRequest, NotifyResponse};
use afd_connector::{Provider, subscription};
use afd_vault::bag::{self, Bag, BagFault};
use afd_vault::{Classified, Kind, SecretName, SecretSummary};
use tokio::sync::OnceCell;

pub use self::failure::Failure;
use crate::Result;
use crate::run::{RunService, Runs, Standing};

const EVENT_SENT: &str = "notify_sent";
const EVENT_REFUSED: &str = "notify_refused";
const EVENT_QUOTA_EXHAUSTED: &str = "notify_quota_exhausted";
const EVENT_APP_UNUSABLE: &str = "notify_app_unusable";
const EVENT_CONNECTION_UNUSABLE: &str = "notify_connection_unusable";
const EVENT_CLIENT_INIT_FAILED: &str = "notify_client_init_failed";

/// Lazy notification vendor handle held on [`Runs`].
#[derive(Debug, Clone, Default)]
pub(super) struct NotifyRuntime {
    vendor: Arc<OnceCell<Arc<dyn Vendor>>>,
}

impl NotifyRuntime {
    async fn vendor(&self) -> Result<&Arc<dyn Vendor>> {
        self.vendor_with(Pushover::new).await
    }

    async fn vendor_with<F, E>(&self, init: F) -> Result<&Arc<dyn Vendor>>
    where
        F: FnOnce() -> std::result::Result<Pushover, E>,
        E: std::fmt::Display,
    {
        self.vendor
            .get_or_try_init(async || {
                let pushover = init().map_err(|err| {
                    let (event, error_code, reason, message) = (
                        EVENT_CLIENT_INIT_FAILED,
                        af_core::error_code::NOTIFY_UNCONFIGURED.as_str(),
                        err.to_string(),
                        format_args!("could not construct Pushover HTTP client"),
                    );
                    tracing::error!(message, event, error_code, reason);
                    crate::Error::from(Failure::Unconfigured)
                })?;
                Ok(Arc::new(pushover) as Arc<dyn Vendor>)
            })
            .await
    }
}

impl Runs {
    /// Substitutes the notification vendor backend for tests.
    #[cfg(any(test, feature = "test-util"))]
    #[must_use]
    pub fn with_notifier(mut self, vendor: Arc<dyn Vendor>) -> Self {
        self.notify.vendor = Arc::new(OnceCell::new_with(Some(vendor)));
        self
    }

    pub(super) fn platform_admin(&self) -> Option<&Uuid7> {
        self.web.admin.as_ref()
    }
}

/// What a delivered notification produced: the wire response and masked audit fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotifyDelivered {
    /// Wire response returned to the runner and cached by `run::effect`.
    pub response: NotifyResponse,
    /// Masked notification body recorded on the turn item.
    pub masked_message: String,
    /// Masked notification title recorded on the turn item, when supplied.
    pub masked_title: Option<String>,
    /// Urgency level requested by the model.
    pub priority: NotifyPriority,
}

#[derive(serde::Deserialize)]
struct StoredAppBag {
    token: Option<SecretString>,
    subscription_code: Option<String>,
}

struct PushoverAppBag {
    token: SecretString,
}

impl Bag for PushoverAppBag {
    type Stored = StoredAppBag;

    fn from_stored(stored: StoredAppBag) -> core::result::Result<Self, BagFault> {
        let token = bag::secret(stored.token, "token")?;
        let code = bag::filled(stored.subscription_code, "subscription_code")?;
        if !subscription::is_valid_code(&code) {
            return Err(BagFault::Unparsed("subscription_code"));
        }
        Ok(Self { token })
    }
}

#[derive(serde::Deserialize)]
struct StoredConnection {
    integration: Option<String>,
    user_key: Option<SecretString>,
}

struct PushoverConnectionBag {
    user_key: SecretString,
}

impl Bag for PushoverConnectionBag {
    const EXPECTED_KIND: Kind = Kind::Connection;
    type Stored = StoredConnection;

    fn from_stored(stored: StoredConnection) -> core::result::Result<Self, BagFault> {
        let integration = bag::filled(stored.integration, "integration")?;
        if integration != Provider::Pushover.id() {
            return Err(BagFault::Unparsed("integration"));
        }
        let user_key = bag::secret(stored.user_key, "user_key")?;
        Ok(Self { user_key })
    }
}

impl RunService {
    /// Reports `(workspace_connected, platform_configured)` for conditional
    /// offering of the `notify` tool at run assembly.
    ///
    /// Short-circuits without opening any envelope when the workspace holds no
    /// `pushover` row of kind `connection`.
    ///
    /// # Errors
    /// Reports datastore or vault envelope-open failures.
    pub(super) async fn notify_readiness(
        &self,
        workspace_id: &Uuid7,
        workspace_entries: &[SecretSummary],
    ) -> Result<(bool, bool)> {
        let has_connection_row = workspace_entries.iter().any(|entry| {
            entry.name == Provider::Pushover.grant_key()
                && matches!(entry.classified, Classified::Connection)
        });
        if !has_connection_row {
            return Ok((false, false));
        }
        let workspace_connected = self.pushover_user_key(workspace_id).await?.is_some();
        if !workspace_connected {
            return Ok((false, false));
        }
        let platform_configured = self.pushover_app_token().await?.is_some();
        Ok((workspace_connected, platform_configured))
    }

    /// Sends one notification for a proven live run through the configured
    /// Pushover vendor, scrubbing fleet static secrets before dispatch.
    ///
    /// Does not gate on `http_egress`, does not impose a platform allowance
    /// cap, and does not auto-forget the workspace connection on vendor 4xx.
    ///
    /// # Errors
    /// Returns [`Failure`] mapped to `UZ-CONN-010..014`, or datastore/vault errors.
    pub async fn notify(
        &self,
        standing: &Standing,
        request: &NotifyRequest<'_>,
    ) -> Result<NotifyDelivered> {
        let run_id = standing.run_id.as_str();
        {
            let mut connection = self.runs.pool().acquire().await?;
            let restricted = crate::policy::access::is_restricted_on(
                &mut connection,
                &standing.fleet_id,
                afd_api_wire::access::namespace::VAULT,
                Provider::Pushover.grant_key(),
            )
            .await?;
            if restricted {
                return Err(crate::error::access_restricted());
            }
        }
        let Some(app_token) = self.pushover_app_token().await? else {
            log_refused(
                run_id,
                "unconfigured",
                af_core::error_code::NOTIFY_UNCONFIGURED,
                None,
            );
            return Err(Failure::Unconfigured.into());
        };
        let Some(user_key) = self.pushover_user_key(&standing.workspace_id).await? else {
            log_refused(
                run_id,
                "not_connected",
                af_core::error_code::NOTIFY_NOT_CONNECTED,
                None,
            );
            return Err(Failure::NotConnected.into());
        };
        let scrubber = self.scrubber_for(standing).await?;
        let masked_message =
            scrub_credentials(&scrubber.text(&request.message), &app_token, &user_key);
        let masked_title = request
            .title
            .as_deref()
            .map(|title| scrub_credentials(&scrubber.text(title), &app_token, &user_key));
        let vendor = self.runs.notify.vendor().await?;
        let outbound = OutboundNotification {
            message: &masked_message,
            title: masked_title.as_deref(),
            priority: request.priority,
        };
        let send_result = tokio::time::timeout(
            NOTIFY_DEADLINE,
            vendor.send(&app_token, &user_key, outbound, NOTIFY_DEADLINE),
        )
        .await
        .unwrap_or(Err(NotifyFailure::DeadlineExceeded));
        record_send_outcome(
            run_id,
            send_result,
            masked_message,
            masked_title,
            request.priority,
        )
    }

    async fn pushover_app_token(&self) -> Result<Option<SecretString>> {
        let Some(admin) = self.runs.platform_admin() else {
            return Ok(None);
        };
        let key = Provider::Pushover.app_key();
        let name = SecretName::parse(&key)?;
        let Some(opened) = self.vault.load_with_kind(admin, &name).await? else {
            return Ok(None);
        };
        if opened.kind != Kind::PlatformKey {
            return Ok(None);
        }
        let parsed = bag::parse::<PushoverAppBag>(&opened.bytes);
        let usable = bag::usable(
            parsed,
            &key,
            EVENT_APP_UNUSABLE,
            af_core::error_code::NOTIFY_UNCONFIGURED.as_str(),
        );
        Ok(usable.map(|bag| bag.token))
    }

    async fn pushover_user_key(&self, workspace_id: &Uuid7) -> Result<Option<SecretString>> {
        let key = Provider::Pushover.grant_key();
        let name = SecretName::parse(key)?;
        let Some(opened) = self.vault.load_with_kind(workspace_id, &name).await? else {
            return Ok(None);
        };
        if opened.kind != Kind::Connection {
            return Ok(None);
        }
        let parsed = bag::parse::<PushoverConnectionBag>(&opened.bytes);
        let usable = bag::usable(
            parsed,
            key,
            EVENT_CONNECTION_UNUSABLE,
            af_core::error_code::NOTIFY_NOT_CONNECTED.as_str(),
        );
        Ok(usable.map(|bag| bag.user_key))
    }
}

fn record_send_outcome(
    run_id: &str,
    send_result: core::result::Result<(), NotifyFailure>,
    masked_message: String,
    masked_title: Option<String>,
    priority: NotifyPriority,
) -> Result<NotifyDelivered> {
    let err = match send_result {
        Ok(()) => {
            let level = priority.as_str();
            tracing::info!(event = EVENT_SENT, run_id, priority = level);
            return Ok(NotifyDelivered {
                response: NotifyResponse { delivered: true },
                masked_message,
                masked_title,
                priority,
            });
        }
        Err(err) => err,
    };
    let (reason, code, vendor_status, failure) = classify_send_failure(run_id, err);
    log_refused(run_id, reason, code, vendor_status);
    Err(failure.into())
}

type SendRefusal = (&'static str, ErrorCode, Option<u16>, Failure);

fn classify_send_failure(run_id: &str, err: NotifyFailure) -> SendRefusal {
    use af_core::error_code as ec;
    match err {
        NotifyFailure::AllowanceExhausted => {
            let error_code = ec::NOTIFY_ALLOWANCE_EXHAUSTED.as_str();
            tracing::warn!(event = EVENT_QUOTA_EXHAUSTED, error_code, run_id);
            (
                "allowance_exhausted",
                ec::NOTIFY_ALLOWANCE_EXHAUSTED,
                Some(429),
                Failure::AllowanceExhausted,
            )
        }
        NotifyFailure::VendorRefused { status, detail } => (
            "vendor_refused",
            ec::NOTIFY_VENDOR_REFUSED,
            Some(status),
            Failure::VendorRefused { status, detail },
        ),
        NotifyFailure::DeadlineExceeded => (
            "deadline_exceeded",
            ec::NOTIFY_DEADLINE_EXCEEDED,
            None,
            Failure::DeadlineExceeded,
        ),
        NotifyFailure::InvalidCredential => (
            "unconfigured",
            ec::NOTIFY_UNCONFIGURED,
            None,
            Failure::Unconfigured,
        ),
    }
}

fn scrub_credentials(text: &str, token: &SecretString, user_key: &SecretString) -> String {
    text.replace(token.expose(), "[masked]")
        .replace(user_key.expose(), "[masked]")
}

fn log_refused(run_id: &str, reason: &'static str, code: ErrorCode, vendor_status: Option<u16>) {
    let (event, error_code) = (&EVENT_REFUSED, code.as_str());
    tracing::warn!(event, error_code, run_id, reason, vendor_status);
}

#[cfg(test)]
mod tests;
