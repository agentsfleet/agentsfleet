//! The people in an account: who is invited, who accepted, who may be removed.
//!
//! One store over the two halves of one question. An owner invites an address;
//! the person holding it accepts, which writes the membership the access check
//! reads; the owner may later remove them, but never the account's last owner.
//! Invites grant the whole account, and every invite grants the member role.

pub mod email;
pub mod invitation;

mod member;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_db::Db;
use jiff::Timestamp;

use crate::workspace::access::Role;

pub use self::email::Email;
pub use self::invitation::{
    Acceptance, EMAIL_STATUS_FAILED, EMAIL_STATUS_SENT, EMAIL_STATUS_UNCONFIGURED, EmailAttempt,
    EmailStatus, INVITE_TTL, INVITE_VALID_DAYS, Invitation,
};

/// Invites, acceptance and members, over one pool.
///
/// Cheap to clone: both members are handles.
#[derive(Debug, Clone)]
pub struct Team {
    database: Db,
    entropy: Entropy,
    invite_valid_days: i64,
}

impl Team {
    /// A store over `database`, minting identifiers from `entropy`.
    #[must_use]
    pub const fn new(database: Db, entropy: Entropy) -> Self {
        Self {
            database,
            entropy,
            invite_valid_days: INVITE_VALID_DAYS,
        }
    }

    /// Replaces how many days a newly issued invitation can be accepted.
    #[must_use]
    pub const fn with_invite_valid_days(mut self, days: i64) -> Self {
        self.invite_valid_days = days;
        self
    }

    /// How many days a newly issued invitation can be accepted.
    #[must_use]
    pub const fn invite_valid_days(&self) -> i64 {
        self.invite_valid_days
    }

    pub(crate) const fn invite_ttl(&self) -> std::time::Duration {
        std::time::Duration::from_secs(
            af_core::timing::DAY
                .as_secs()
                .saturating_mul(self.invite_valid_days.unsigned_abs()),
        )
    }
}

/// What a new invite needs.
#[derive(Debug, Clone, Copy)]
pub struct NewInvite<'a> {
    /// The account the invite opens.
    pub tenant: &'a Uuid7,
    /// The owner issuing it.
    pub inviter: &'a Uuid7,
    /// The address it is for.
    pub email: &'a Email,
}

/// One invite waiting for an address, with the account it opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    /// The invite's identifier.
    pub id: Uuid7,
    /// The account it opens.
    pub tenant: Uuid7,
    /// What a person calls that account.
    pub owner_name: String,
    /// When it stops being acceptable.
    pub expires_at: Timestamp,
}

/// The person accepting an invite.
#[derive(Debug, Clone, Copy)]
pub struct Invitee<'a> {
    /// Their user row.
    pub user: &'a Uuid7,
    /// The address the identity provider verified for them, as stored.
    pub email: &'a str,
}

/// What an accept opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepted {
    /// The account joined.
    pub tenant: Uuid7,
    /// Its workspaces, oldest first.
    pub workspaces: Vec<Uuid7>,
}

/// One member of an account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// Their user row.
    pub user: Uuid7,
    /// Their name, when the identity provider supplied one.
    pub display_name: Option<String>,
    /// Their address, as stored.
    pub email: String,
    /// The identity provider's subject for them, which a steer they send
    /// records as its actor.
    pub subject: String,
    /// Their role in the account.
    pub role: Role,
    /// When their membership began.
    pub joined_at: Timestamp,
}

/// What a removal did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    /// The membership was removed.
    Removed,
    /// There was no such membership; removing it again changes nothing.
    Absent,
}
