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
use std::collections::HashSet;
use std::fmt;
use std::ops::Deref;

use af_wire::policy::ExecutionPolicy;
use aho_corasick::{AhoCorasick, MatchKind};
use serde_json::Value;
use zeroize::Zeroizing;

use crate::credentials::{RunCredentials, SecretValue};
use crate::error::Result;
use crate::json;

mod carry;
mod prefix;

pub use self::carry::Carry;
use self::prefix::PrefixIndex;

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
    /// Whether `NUL` is matched inside `matcher` (only when a secret contains
    /// `NUL`); otherwise `NUL` is checked separately so single-byte `NUL` never
    /// shrinks `AhoCorasick` SIMD prefilter masks.
    nul_in_matcher: bool,
    /// The secret values alone, without the NUL, for the held-tail check.
    secrets: Vec<Zeroizing<String>>,
    /// One replacement per secret (and trailing `NUL` when `nul_in_matcher`).
    replacements: Vec<String>,
    /// Own `«secret:NAME»` markers that contain a secret substring, registered
    /// as identity patterns after `replacements` so double-scrubbing stays
    /// idempotent without polluting the automaton with non-ASCII markers.
    markers: Vec<String>,
    /// Prefix lookup accelerating `pending()` over streamed chunks.
    prefix: PrefixIndex,
}

fn build_matcher<'a>(patterns: impl IntoIterator<Item = &'a str>) -> Result<AhoCorasick> {
    // Leftmost-longest, so a secret that contains another is masked whole
    // and an exact own marker starting earlier passes through unchanged.
    Ok(AhoCorasick::builder()
        .match_kind(MatchKind::LeftmostLongest)
        .build(patterns)?)
}

fn collides_with_secret(marker: &str, secrets: &[Zeroizing<String>]) -> bool {
    secrets.iter().any(|secret| {
        let value = secret.as_str();
        value == marker
            || (value.contains('»')
                && marker
                    .char_indices()
                    .skip(1)
                    .any(|(idx, _)| value.starts_with(&marker[idx..])))
    })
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
        let credentials = RunCredentials::new(policy.secrets_map.as_ref()).values();
        Self::of_values(std::iter::once(api_key).chain(credentials))
    }

    /// A scrub masking each `(name, value)`; an empty value masks nothing.
    ///
    /// # Errors
    /// The matcher could not be built over the values.
    pub fn of<'v>(named: impl IntoIterator<Item = (String, &'v str)>) -> Result<Self> {
        Self::of_values(named)
    }

    /// A scrub masking each `(name, value)` where values implement `AsRef<str>`
    /// (such as [`crate::credentials::SecretValue`]).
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
        let nul_in_matcher = secrets.iter().any(|secret| secret.as_bytes().contains(&0));
        if nul_in_matcher {
            replacements.push(NUL_STAND_IN.to_owned());
        }
        let mut matcher = build_matcher(
            secrets
                .iter()
                .map(|secret| secret.as_str())
                .chain(nul_in_matcher.then_some(NUL)),
        )?;
        let mut seen = HashSet::with_capacity(replacements.len());
        let mut markers: Vec<String> = Vec::new();
        for marker in &replacements {
            if seen.insert(marker.as_str())
                && matcher.is_match(marker)
                && !collides_with_secret(marker, &secrets)
            {
                markers.push(marker.clone());
            }
        }
        if !markers.is_empty() {
            matcher = build_matcher(
                secrets
                    .iter()
                    .map(|secret| secret.as_str())
                    .chain(nul_in_matcher.then_some(NUL))
                    .chain(markers.iter().map(String::as_str)),
            )?;
        }
        let prefix = PrefixIndex::build(&secrets, &markers);
        Ok(Self {
            matcher,
            nul_in_matcher,
            secrets,
            replacements,
            markers,
            prefix,
        })
    }

    /// `text` with every secret value and NUL masked, borrowed when there was
    /// nothing to mask (including when `text` carries only own markers).
    #[must_use]
    pub fn text<'t>(&self, text: &'t str) -> Cow<'t, str> {
        let scrubbed = self.scrub_matches(text);
        if self.nul_in_matcher || !scrubbed.as_bytes().contains(&0) {
            return scrubbed;
        }
        Cow::Owned(scrubbed.replace(NUL, NUL_STAND_IN))
    }

    fn scrub_matches<'t>(&self, text: &'t str) -> Cow<'t, str> {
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
        let bytes = text.as_bytes();
        let Some(&last) = bytes.last() else {
            return 0;
        };
        if !self.prefix.contains_byte(last) {
            return 0;
        }
        let window_start = bytes
            .len()
            .saturating_sub(self.prefix.max_len().saturating_sub(1));
        let window = bytes.get(window_start..).unwrap_or_default();
        let held = window
            .iter()
            .enumerate()
            .find_map(|(offset, &first)| {
                let tail = window.get(offset..).unwrap_or_default();
                self.prefix
                    .bucket(first)
                    .iter()
                    .any(|&index| {
                        self.pattern_bytes(index)
                            .is_some_and(|pat| pat.len() > tail.len() && pat.starts_with(tail))
                    })
                    .then_some(tail.len())
            })
            .unwrap_or(0);
        text.len() - text.floor_char_boundary(text.len() - held)
    }

    fn pattern_bytes(&self, index: usize) -> Option<&[u8]> {
        self.secrets
            .get(index)
            .map(|secret| secret.as_bytes())
            .or_else(|| {
                index
                    .checked_sub(self.secrets.len())
                    .and_then(|marker_idx| self.markers.get(marker_idx))
                    .map(String::as_bytes)
            })
    }

    /// Where `text` may be cut so that everything before the cut is masked
    /// and sent: before any tail that could start a secret, and never inside
    /// a secret `text` holds whole. A whole secret whose last bytes also start
    /// one would otherwise be cut there, and the part before the cut, no
    /// longer the secret, would go out unmasked.
    #[must_use]
    pub fn safe_cut(&self, text: &str) -> usize {
        let pending = self.pending(text);
        if pending == 0 {
            return text.len();
        }
        let mut cut = text.len() - pending;
        for found in self.matcher.find_iter(text) {
            if found.start() < cut && found.end() > cut {
                cut = found.start();
            }
        }
        cut
    }
}

impl fmt::Debug for Scrub {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Scrub")
            .field("secrets", &self.secrets.len())
            .finish_non_exhaustive()
    }
}
