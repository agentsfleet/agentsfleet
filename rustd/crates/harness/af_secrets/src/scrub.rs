//! The scrub: every known secret value becomes `«secret:NAME»`, and every NUL
//! becomes U+FFFD, before text reaches a frame, the trace, a record, the model
//! or the report.
//!
//! The values are the provider key and every string field of `secrets_map`
//! except `host`, which names where a credential goes rather than the
//! credential. A NUL is masked in the same pass because no stored trace or
//! record may hold one. A stream is scrubbed across its chunk boundaries: the
//! tail that could still be the start of a secret is held back until the next
//! chunk settles it.

use std::borrow::Cow;
use std::fmt;
use std::ops::Deref;

use af_wire::policy::ExecutionPolicy;
use aho_corasick::{AhoCorasick, MatchKind};
use serde_json::Value;
use zeroize::Zeroizing;

use crate::error::Result;
use crate::json;
use crate::statics::{SecretValue, StaticSecrets};

/// The name the provider key is masked under.
const API_KEY_NAME: &str = "llm.api_key";
/// The character no stored trace or record may hold.
const NUL: &str = "\0";
/// What a NUL becomes.
const NUL_STAND_IN: &str = "\u{fffd}";

/// A value the scrub has passed: no secret value and no NUL is left in it.
///
/// Only [`Scrub`] builds one, so the trace, a record or a frame that takes a
/// `Clean` cannot be handed text the scrub never saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clean<T>(T);

impl<T> Clean<T> {
    /// The scrubbed value.
    pub fn into_inner(self) -> T {
        self.0
    }
}

impl<T> Deref for Clean<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

/// The secret values of one run, and what each becomes.
///
/// Its `Debug` prints how many values it masks, never a value.
pub struct Scrub {
    matcher: AhoCorasick,
    /// The secret values alone, without the NUL, for the held-tail check.
    secrets: Vec<Zeroizing<String>>,
    /// One replacement per secret/NUL pattern (`0..replacements.len()`).
    replacements: Vec<String>,
    /// Exact own `«secret:NAME»` markers registered as identity patterns after
    /// `replacements` so double-scrubbing is strictly idempotent with zero
    /// adversarial bypass.
    markers: Vec<String>,
}

impl Scrub {
    /// The scrub for a run under `policy`.
    ///
    /// # Errors
    /// The matcher could not be built over the secret values. The run fails
    /// rather than go on with nothing masked.
    pub fn new(policy: &ExecutionPolicy<'_>) -> Result<Self> {
        let api_key = (
            API_KEY_NAME.to_owned(),
            SecretValue::Borrowed(policy.api_key.as_ref()),
        );
        let statics = StaticSecrets::new(policy.secrets_map.as_ref()).values();
        Self::of_values(std::iter::once(api_key).chain(statics))
    }

    /// A scrub masking each `(name, value)`; an empty value masks nothing.
    ///
    /// # Errors
    /// The matcher could not be built over the values.
    pub fn of<'v>(named: impl IntoIterator<Item = (String, &'v str)>) -> Result<Self> {
        Self::of_values(named)
    }

    /// A scrub masking each `(name, value)` where values implement `AsRef<str>`
    /// (such as [`crate::statics::SecretValue`]).
    ///
    /// # Errors
    /// The matcher could not be built over the values.
    pub fn of_values<V: AsRef<str>>(named: impl IntoIterator<Item = (String, V)>) -> Result<Self> {
        let (mut replacements, secrets): (Vec<String>, Vec<Zeroizing<String>>) = named
            .into_iter()
            .filter(|(_, value)| !value.as_ref().is_empty())
            .map(|(name, value)| {
                let safe_name = name.replace(NUL, NUL_STAND_IN);
                (
                    format!("«secret:{safe_name}»"),
                    Zeroizing::new(value.as_ref().to_owned()),
                )
            })
            .unzip();
        let mut markers: Vec<String> = Vec::new();
        for marker in &replacements {
            let collides = secrets.iter().any(|secret| {
                let value = secret.as_str();
                value == marker.as_str()
                    || (value.contains('»')
                        && marker
                            .char_indices()
                            .skip(1)
                            .any(|(idx, _)| value.starts_with(&marker[idx..])))
            });
            if !collides && !markers.iter().any(|existing| existing == marker) {
                markers.push(marker.clone());
            }
        }
        replacements.push(NUL_STAND_IN.to_owned());
        let patterns = secrets
            .iter()
            .map(|secret| secret.as_str())
            .chain([NUL])
            .chain(markers.iter().map(String::as_str));
        // Leftmost-longest, so a secret that contains another is masked whole
        // and an exact own marker starting earlier passes through unchanged.
        let matcher = AhoCorasick::builder()
            .match_kind(MatchKind::LeftmostLongest)
            .build(patterns)?;
        Ok(Self {
            matcher,
            secrets,
            replacements,
            markers,
        })
    }

    /// `text` with every secret value and NUL masked, borrowed when there was
    /// nothing to mask (including when `text` carries only own markers).
    #[must_use]
    pub fn text<'t>(&self, text: &'t str) -> Cow<'t, str> {
        let mut out: Option<String> = None;
        let mut cursor = 0;
        for found in self.matcher.find_iter(text) {
            if let Some(replacement) = self.replacements.get(found.pattern().as_usize()) {
                let buf = out.get_or_insert_with(|| String::with_capacity(text.len()));
                if let Some(prefix) = text.get(cursor..found.start()) {
                    buf.push_str(prefix);
                }
                buf.push_str(replacement);
                cursor = found.end();
            }
        }
        out.map_or(Cow::Borrowed(text), |mut buf| {
            if let Some(tail) = text.get(cursor..) {
                buf.push_str(tail);
            }
            Cow::Owned(buf)
        })
    }

    /// `text`, masked; the same buffer when there was nothing to mask.
    #[must_use]
    pub fn clean(&self, text: String) -> Clean<String> {
        Clean(self.masked(&text).unwrap_or(text))
    }

    /// `value` with every string, and every key, masked.
    #[must_use]
    pub fn clean_json(&self, mut value: Value) -> Clean<Value> {
        json::rewrite(&mut value, &|text| self.masked(text));
        Clean(value)
    }

    /// The masked text, when masking changed it.
    fn masked(&self, text: &str) -> Option<String> {
        match self.text(text) {
            Cow::Owned(masked) => Some(masked),
            Cow::Borrowed(_) => None,
        }
    }

    /// How many trailing bytes of `text` could still be the start of a secret
    /// a later chunk completes, rounded out to a character boundary.
    #[must_use]
    pub fn pending(&self, text: &str) -> usize {
        let held = self
            .secrets
            .iter()
            .map(|secret| secret.as_str())
            .chain(self.markers.iter().map(String::as_str))
            .map(|pattern| partial_head(text, pattern))
            .max()
            .unwrap_or(0);
        text.len() - text.floor_char_boundary(text.len() - held)
    }

    /// Where `text` may be cut so that everything before the cut is masked
    /// and sent: before any tail that could start a secret, and never inside
    /// a secret `text` holds whole. A whole secret whose last bytes also start
    /// one would otherwise be cut there, and the part before the cut, no
    /// longer the secret, would go out unmasked.
    #[must_use]
    pub fn safe_cut(&self, text: &str) -> usize {
        let mut cut = text.len() - self.pending(text);
        for found in self.matcher.find_iter(text) {
            if found.start() < cut && found.end() > cut {
                cut = found.start();
            }
        }
        cut
    }
    /// Single-pass streaming cut + mask: returns `(cut, masked_prefix)` without
    /// scanning `text` twice.
    fn mask_prefix(&self, text: &str) -> (usize, String) {
        let mut cut = text.len() - self.pending(text);
        let mut out: Option<String> = None;
        let mut cursor = 0;
        for found in self.matcher.find_iter(text) {
            if found.start() >= cut {
                break;
            }
            if found.end() > cut {
                cut = found.start();
                break;
            }
            if let Some(replacement) = self.replacements.get(found.pattern().as_usize()) {
                let buf = out.get_or_insert_with(|| String::with_capacity(cut));
                if let Some(prefix) = text.get(cursor..found.start()) {
                    buf.push_str(prefix);
                }
                buf.push_str(replacement);
                cursor = found.end();
            }
        }
        let emitted = out.map_or_else(
            || text.get(..cut).unwrap_or_default().to_owned(),
            |mut buf| {
                if let Some(rest) = text.get(cursor..cut) {
                    buf.push_str(rest);
                }
                buf
            },
        );
        (cut, emitted)
    }
}

/// The longest proper prefix of `secret` that `text` ends with; a one-byte
/// secret has none.
fn partial_head(text: &str, secret: &str) -> usize {
    let (text, secret) = (text.as_bytes(), secret.as_bytes());
    let upper = secret.len().min(text.len().saturating_add(1));
    (1..upper)
        .rev()
        .find(|&len| secret.get(..len).is_some_and(|head| text.ends_with(head)))
        .unwrap_or(0)
}

/// One stream's held tail, so a secret split across chunks is never sent in
/// pieces.
///
/// Its `Debug` prints how much is held, never the text: the tail may be the
/// start of a secret.
#[derive(Default)]
pub struct Carry {
    held: Zeroizing<String>,
}

impl fmt::Debug for Scrub {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Scrub")
            .field("secrets", &self.secrets.len())
            .finish_non_exhaustive()
    }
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
            if self.held.capacity().saturating_sub(self.held.len()) < chunk.len() {
                // Allocate fresh and drop the previous Zeroizing buffer so realloc
                // never frees unwiped secret prefix bytes.
                let mut grown = Zeroizing::new(String::with_capacity(
                    self.held.len().saturating_add(chunk.len()),
                ));
                grown.push_str(&self.held);
                grown.push_str(chunk);
                self.held = grown;
            } else {
                self.held.push_str(chunk);
            }
        }
        let (cut, emitted) = scrub.mask_prefix(&self.held);
        if cut > 0 {
            let tail = Zeroizing::new(self.held.get(cut..).unwrap_or_default().to_owned());
            // Dropping the old Zeroizing<String> wipes every ready and tail byte before free.
            self.held = tail;
        }
        emitted
    }
}
