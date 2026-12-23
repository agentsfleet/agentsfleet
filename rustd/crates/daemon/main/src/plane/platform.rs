//! The stores that open this deployment's own platform credentials in the
//! system workspace: the connect flow, which also seals a tenant's handle, and
//! the invite mailer, which reads the `mail-smtp` bag.

use std::sync::Arc;

use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use afd_db::Db;
use afd_mail::InviteMailer;
use afd_vault::Vault as SecretVault;

/// The connect flow, over this deployment's own vault and a tenant's.
///
/// Lifted out of the constructor because it is the largest thing there that
/// stands alone, and because the paragraph below wants somewhere to live that
/// is not the middle of a struct literal.
///
/// The SAME key every other sealing store takes, twice over and deliberately:
/// the platform half opens this deployment's own `app-<provider>` bags in the
/// system workspace, and the grant half seals a tenant's handle in theirs. Two
/// `Vault` values over one table, for the reason the ingress beside them is
/// two — a reader of the deployment's credentials and a writer of a
/// workspace's are different surfaces, and one value serving both would let a
/// connector route reach the wrong workspace's secrets by holding the wrong
/// handle.
pub(super) fn connect_flow(
    database: &Db,
    kek: &Arc<Kek>,
    notices: &afd_turns::view::activity::Notices,
    vendor_client: reqwest::Client,
    timing: afd_connector::Timing,
) -> afd_connector::Connectors {
    afd_connector::Connectors::new(
        afd_connector::PlatformApp::new(SecretVault::new(
            database.clone(),
            Arc::clone(kek),
            Entropy::new(),
        )),
        afd_connector::Grants::new(
            SecretVault::new(database.clone(), Arc::clone(kek), Entropy::new())
                .with_activity_notices(notices.clone()),
            database.clone(),
            Entropy::new(),
        ),
        afd_connector::Exchange::new(vendor_client.clone()),
        vendor_client,
        database.clone(),
        Entropy::new(),
    )
    .with_timing(timing)
}

/// The invite mailer, over its own reader of the admin workspace's vault.
///
/// Its own `Vault` value for the reason the connect flow's platform half is
/// one: it opens this deployment's credentials and nothing a tenant stored.
pub(super) fn invite_mailer(
    database: &Db,
    kek: &Arc<Kek>,
    deadline: std::time::Duration,
) -> InviteMailer {
    InviteMailer::new(SecretVault::new(
        database.clone(),
        Arc::clone(kek),
        Entropy::new(),
    ))
    .with_deadline(deadline)
}

/// The interim message poster: a Slack poster over its own grant store, posting
/// to the base the outbound worker posts answers to.
///
/// Its own grant store for the reason the worker has one: it opens a
/// workspace's bot token and nothing else, and sharing the connect flow's
/// would hand a sealing surface to a path that only ever reads.
pub(super) fn interjector(
    database: &Db,
    kek: &Arc<Kek>,
    vendor_client: reqwest::Client,
    slack_api_base: String,
    deadlines: afd_outbound::SlackDeadlines,
) -> afd_outbound::Interjector {
    afd_outbound::Interjector::new(
        afd_outbound::SlackPoster::new(
            afd_connector::Grants::new(
                SecretVault::new(database.clone(), Arc::clone(kek), Entropy::new()),
                database.clone(),
                Entropy::new(),
            ),
            vendor_client,
            slack_api_base,
        )
        .with_restrictions(database.clone())
        .with_deadlines(deadlines),
    )
}
