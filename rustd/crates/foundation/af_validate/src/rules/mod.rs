//! The `custom` rules garde does not ship, each a function garde calls as
//! `rule(&field, &context)`.
//!
//! Every rule is generic over the context, so one spelling serves a struct
//! validated with `()` and one validated against a route's [`crate::Ceiling`].
//! A rule's message is for logs and tests; the sentence a caller reads comes
//! from the route's [`crate::Sentences`], never from here.
//!
//! Each rule judges content only. Emptiness and length are garde's own
//! `length`, declared beside the rule on the same field, so a rule never
//! answers for a bound it does not own.

/// What [`finite`] reports.
pub const NOT_FINITE: &str = "must be a finite number";
/// What [`nul_free`] reports.
pub const HAS_NUL: &str = "must not contain a NUL character";
/// What [`ascii_digits`] reports.
pub const NOT_ASCII_DIGITS: &str = "must be ASCII digits only";
/// What [`charset`] reports.
pub const OUTSIDE_CHARSET: &str = "must use only the characters this field allows";
/// What [`not_relative`] reports.
pub const RELATIVE_SEGMENT: &str = "must not be a relative path step";
/// What [`exactly`] reports.
pub const NOT_EXACTLY: &str = "must be the one value this field allows";
/// What [`slug`] reports.
pub const NOT_SLUG: &str = "must use only lower-case letters, digits or `-`";
/// What [`https_origin`] reports.
pub const NOT_HTTPS_ORIGIN: &str =
    "must be an https:// origin naming a host, with no credentials, path, query or fragment";

/// The path step naming the directory itself.
const CURRENT_STEP: &str = ".";
/// The path step naming the parent directory.
const PARENT_STEP: &str = "..";

/// Refuses NaN and both infinities.
///
/// garde's `range` compares with `<` and `>`, and every comparison against NaN
/// is false, so `range(min = 0.0)` admits NaN. Declare this beside the range on
/// every float a caller or an author supplies.
///
/// # Errors
/// [`NOT_FINITE`] for NaN, +∞ or −∞.
pub fn finite<C: ?Sized>(value: &f64, _context: &C) -> garde::Result {
    refuse_unless(value.is_finite(), NOT_FINITE)
}

/// Refuses a NUL character.
///
/// Postgres refuses NUL inside `text`, so a value that carries one fails at
/// the store as an internal error instead of at the boundary as the caller's.
///
/// # Errors
/// [`HAS_NUL`] when the text contains `\0`.
pub fn nul_free<C: ?Sized>(value: &str, _context: &C) -> garde::Result {
    refuse_unless(!value.contains('\0'), HAS_NUL)
}

/// Refuses anything but `0`–`9`.
///
/// Stricter than `str::parse::<u32>`, which takes a leading `+`: a parameter
/// documented as a number is digits, and a sign is a different request.
///
/// # Errors
/// [`NOT_ASCII_DIGITS`] when any character is not an ASCII digit.
pub fn ascii_digits<C: ?Sized>(value: &str, _context: &C) -> garde::Result {
    refuse_unless(
        value.bytes().all(|byte| byte.is_ascii_digit()),
        NOT_ASCII_DIGITS,
    )
}

/// Whether `character` may appear in a slug (fleet name or secret name).
#[must_use]
pub const fn is_slug_char(character: char) -> bool {
    character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
}

/// Admits only lower-case ASCII letters, ASCII digits and `-`.
///
/// # Errors
/// [`NOT_SLUG`] when any character falls outside `[a-z0-9-]`.
pub fn slug<C: ?Sized>(value: &str, _context: &C) -> garde::Result {
    refuse_unless(value.chars().all(is_slug_char), NOT_SLUG)
}

/// A rule admitting only characters `allowed` accepts.
///
/// Called in the attribute — `#[garde(custom(charset(is_slug_char)))]` — so
/// the predicate is named beside the field it guards rather than hidden inside
/// a one-off rule function.
///
/// # Errors
/// The returned rule answers [`OUTSIDE_CHARSET`] when any character fails
/// `allowed`.
pub fn charset<C: ?Sized>(allowed: impl Fn(char) -> bool) -> impl Fn(&str, &C) -> garde::Result {
    move |value, _context| refuse_unless(value.chars().all(&allowed), OUTSIDE_CHARSET)
}

/// A rule admitting only the text `expected`, byte for byte.
///
/// Called in the attribute — `#[garde(custom(exactly("v1")))]` — where an
/// anchored literal `pattern` would compile a regex to compare two strings.
///
/// # Errors
/// The returned rule answers [`NOT_EXACTLY`] for any other text.
pub fn exactly<C: ?Sized>(expected: &'static str) -> impl Fn(&str, &C) -> garde::Result {
    move |value, _context| refuse_unless(value == expected, NOT_EXACTLY)
}

/// Refuses `.` and `..`, which a URL or a filesystem path resolves as steps,
/// not names.
///
/// A charset that admits `.` admits both, so a segment spliced into a path
/// declares this beside its charset; every other dotted name passes.
///
/// # Errors
/// [`RELATIVE_SEGMENT`] when the text is exactly `.` or `..`.
pub fn not_relative<C: ?Sized>(value: &str, _context: &C) -> garde::Result {
    refuse_unless(
        value != CURRENT_STEP && value != PARENT_STEP,
        RELATIVE_SEGMENT,
    )
}

/// Admits an `https://` origin whose host is a domain name: no user or
/// password, no path past `/`, no query and no fragment. A port is allowed.
///
/// An endpoint is where a client sends signed requests, so anything beyond
/// scheme, host and port is either a credential in the wrong place or a
/// path the client would silently rewrite. An IP-literal host is refused: a
/// TLS service is reached by name, and a literal is how a link-local or
/// metadata address would arrive.
///
/// # Errors
/// [`NOT_HTTPS_ORIGIN`] for anything else, including text that does not parse.
pub fn https_origin<C: ?Sized>(value: &str, _context: &C) -> garde::Result {
    let raw_ok = !value
        .bytes()
        .any(|byte| byte.is_ascii_control() || byte.is_ascii_whitespace())
        && value.strip_prefix("https://").is_some_and(|rest| {
            !rest.contains('@')
                && !rest.contains('\\')
                && rest
                    .split_once('/')
                    .is_none_or(|(_, suffix)| suffix.is_empty())
        });
    let origin = raw_ok
        && url::Url::parse(value).is_ok_and(|url| {
            url.scheme() == "https"
                && matches!(url.host(), Some(url::Host::Domain(_)))
                && url.port() != Some(0)
                && url.username().is_empty()
                && url.password().is_none()
                && url.path() == "/"
                && url.query().is_none()
                && url.fragment().is_none()
        });
    refuse_unless(origin, NOT_HTTPS_ORIGIN)
}

/// `Ok` when `holds`, otherwise a report carrying `message`.
fn refuse_unless(holds: bool, message: &'static str) -> garde::Result {
    if holds {
        Ok(())
    } else {
        Err(garde::Error::new(message))
    }
}

#[cfg(test)]
mod tests;
