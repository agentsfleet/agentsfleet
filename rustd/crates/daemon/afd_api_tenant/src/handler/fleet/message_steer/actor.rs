//! Who a steer is attributed to.

use afd_auth::principal::{Person, PersonCredential};

/// The sender a steer is recorded under.
///
/// A person, whichever way they reached the fleet: the dashboard, the command
/// line, or an AI app they let in, whose message joins a live run as theirs
/// would. An API key names the machine, because a key is automation even though
/// a person created it.
pub(super) fn actor_for(person: &Person) -> String {
    match person.credential() {
        PersonCredential::SessionToken { .. }
        | PersonCredential::CliSession
        | PersonCredential::McpGrant { .. } => {
            afd_turns::view::steer_actor(person.subject().as_str())
        }
        PersonCredential::TenantApiKey => afd_turns::view::ACTOR_MACHINE.to_owned(),
    }
}
