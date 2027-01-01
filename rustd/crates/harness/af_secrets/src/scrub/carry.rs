//! One stream's held tail, so a secret split across chunks is never sent in
//! pieces.

use std::fmt;

use zeroize::Zeroizing;

use super::Scrub;

/// One stream's held tail, so a secret split across chunks is never sent in
/// pieces.
///
/// Its `Debug` prints how much is held, never the text: the tail may be the
/// start of a secret.
#[derive(Default)]
pub struct Carry {
    held: Zeroizing<String>,
}

impl fmt::Debug for Carry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Carry")
            .field("held_bytes", &self.held.len())
            .finish()
    }
}

impl Carry {
    /// Appends `chunk` and returns what is safe to send now, masked.
    ///
    /// What to hold back is read from the raw text, before anything is
    /// masked: a tail that completes one secret may still be the head of a
    /// longer one, and masking it first would send the longer secret's rest
    /// in the clear with the next chunk. The cut never lands inside a secret
    /// the text holds whole, so a secret goes out masked in one piece or is
    /// held whole until the next chunk settles what follows it.
    pub fn push(&mut self, scrub: &Scrub, chunk: &str) -> String {
        if !chunk.is_empty() {
            if self.held.is_empty() {
                self.held.push_str(chunk);
            } else {
                // Allocate fresh and drop the previous Zeroizing buffer so realloc
                // never frees unwiped secret prefix bytes.
                let mut grown = Zeroizing::new(String::with_capacity(
                    self.held.len().saturating_add(chunk.len()),
                ));
                grown.push_str(&self.held);
                grown.push_str(chunk);
                self.held = grown;
            }
        }
        let cut = scrub.safe_cut(&self.held);
        let tail = self.held.split_off(cut);
        let mut ready = std::mem::replace(&mut self.held, Zeroizing::new(tail));
        // Masked raw bytes are wiped; an already-safe buffer moves without a copy.
        scrub
            .masked(&ready)
            .unwrap_or_else(|| std::mem::take(&mut *ready))
    }
}
