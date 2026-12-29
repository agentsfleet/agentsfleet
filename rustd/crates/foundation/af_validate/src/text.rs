//! The one ceiling on text a person or a model hands the system: a fleet's
//! first message, a message typed into a running fleet, a fleet's message to
//! another.
//!
//! Past it a text is refused with [`TEXT_TOO_LONG`]. Below it, the limit a
//! person meets is the model's context window, which every model call already
//! checks. Each field declares it with garde,
//! `length(chars, max = TEXT_MAX_CHARS)`, beside the field's own rules.

/// The most characters one text may hold, counted as `char`s: the unit a
/// published `maxLength` counts.
// limit: CH01
pub const TEXT_MAX_CHARS: usize = 1 << 20;

/// The refusal a text past [`TEXT_MAX_CHARS`] earns, naming the ceiling.
///
/// The number is written out because a constant's name means nothing to the
/// person reading the refusal; the test beside it pins the two together.
pub const TEXT_TOO_LONG: &str = "Input exceeds the maximum length of 1,048,576 characters.";

/// The widest one character can arrive in JSON a client wrote: a character
/// outside the Basic Multilingual Plane, escaped as a surrogate pair
/// (`\uD83D\uDE00`), which is one `char` against the ceiling.
const JSON_INPUT_CHAR_BYTES: usize = 12;

/// The most bytes a text at [`TEXT_MAX_CHARS`] takes as a JSON string a
/// client wrote.
///
/// Every character at the widest escape a client may send: what a body
/// carrying one such text must be allowed, so the transport never refuses
/// what the ceiling admits, and a text past the ceiling is refused with
/// [`TEXT_TOO_LONG`] rather than for its body's size.
pub const TEXT_MAX_JSON_BYTES: usize = JSON_INPUT_CHAR_BYTES * TEXT_MAX_CHARS;
