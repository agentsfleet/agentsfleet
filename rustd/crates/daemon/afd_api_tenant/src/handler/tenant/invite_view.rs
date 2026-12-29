//! An invite as the owner sees it on the wire, and the link that accepts it.
//!
//! Shared by the invite routes and the send-again route, which both answer
//! with a link or need one for the email.

use std::borrow::Cow;

use af_core::id::Uuid7;
use afd_api_wire::team::InviteSummary;
use afd_app::Dashboard;
use afd_tenant::team::Invitation;

/// The dashboard path an invite's accept page lives under.
const INVITES_PATH: &str = "invites";

/// One invite, with `link`, the dashboard page that accepts it.
///
/// The link comes in built rather than built here: the create already built it
/// for the email, and a list builds one per row off a base parsed at boot.
pub(super) fn summary(invite: &Invitation, link: String) -> InviteSummary<'_> {
    InviteSummary {
        id: Cow::Borrowed(invite.id.as_str()),
        email: Cow::Borrowed(&invite.email),
        role: Cow::Borrowed(invite.role.wire()),
        expires_at: invite.expires_at,
        created_at: invite.created_at,
        link: Cow::Owned(link),
        email_status: Cow::Borrowed(invite.email_status.wire()),
        email_sent_at: invite.email_sent_at,
    }
}

/// `{dashboard}/invites/{invite_id}`, the page that accepts `invite`.
pub(super) fn invite_link(dashboard: &Dashboard, invite: &Uuid7) -> String {
    dashboard.page([INVITES_PATH, invite.as_str()]).into()
}
