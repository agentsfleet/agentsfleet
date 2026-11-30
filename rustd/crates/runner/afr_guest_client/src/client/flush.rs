//! `fs/sync`: the guest's unsaved writes flushed to its drives, which an
//! engine asks for before it stops the guest's monitor and keeps its disk.

use std::time::Duration;

use super::Client;
use super::call::Reply;
use af_guest_wire::error::Result;
use af_guest_wire::protocol::METHOD_SYNC;

impl Client {
    /// Has the guest agent write every dirty page the guest holds back to
    /// its drives, and answers once they are written. The guest agent makes
    /// the call itself, outside the tenant leaf, so it flushes a leaf that is
    /// frozen, which no process started there could.
    ///
    /// Waits `within` in place of the call deadline: a flush takes as long as
    /// the guest's dirty memory takes to cross its drive, which its caller
    /// knows and no other call needs.
    ///
    /// # Errors
    /// The guest agent did not answer within `within`, and the link is given
    /// up as for any call past its deadline.
    pub async fn sync(&self, within: Duration) -> Result<()> {
        // No parameters: an empty object, as every call's parameters are one.
        let none = serde_json::Map::new();
        self.ask(within, METHOD_SYNC, &none, Reply::Value)
            .await
            .map(drop)
    }
}
