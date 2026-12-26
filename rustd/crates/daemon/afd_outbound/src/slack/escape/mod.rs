//! What the poster sends as a message's text: the fleet's words, shown as
//! written.
//!
//! Slack reads `<!channel>`, `<!here>` and `<@U…>` in a message's text as
//! notifications, and `<url|label>` as a link whose label hides its target.
//! Every text this crate posts is model output, and the model reads the thread
//! it answers, so whoever writes in that thread could steer it into paging the
//! channel or dressing one link as another. [`SlackPoster::post`] escapes every
//! text here, the answer and each interim line alike, so no caller can forget
//! it and none escapes twice.
//!
//! [`SlackPoster::post`]: super::SlackPoster

/// Each character Slack reads as markup, and the entity that shows it as
/// itself. Slack documents exactly these three as the text to escape.
const SLACK_ENTITIES: [(char, &str); 3] = [('&', "&amp;"), ('<', "&lt;"), ('>', "&gt;")];

/// The most characters a message's `text` may carry; Slack documents 40,000.
// limit: CN07
const TEXT_MAX_CHARS: usize = 40_000;

/// `text` with every character Slack reads as markup replaced by its entity,
/// so no post notifies anyone or renders as a link it did not spell out.
///
/// Splits across consecutive Slack messages when escaped text passes
/// [`TEXT_MAX_CHARS`], cutting only between whole entities so no content is
/// lost and no `&lt;` is split in half.
pub(super) fn literal_parts(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut used = 0;
    for c in text.chars() {
        let needed = width(c);
        if used + needed > TEXT_MAX_CHARS && !current.is_empty() {
            parts.push(std::mem::take(&mut current));
            used = 0;
        }
        used += needed;
        match entity(c) {
            Some(entity) => current.push_str(entity),
            None => current.push(c),
        }
    }
    if parts.is_empty() || !current.is_empty() {
        parts.push(current);
    }
    parts
}

/// The entity Slack shows `c` as itself through, when `c` is markup.
fn entity(c: char) -> Option<&'static str> {
    SLACK_ENTITIES
        .iter()
        .find(|(markup, _)| *markup == c)
        .map(|(_, entity)| *entity)
}

/// How many UTF-16 code units `c` takes once escaped (Slack counts UTF-16
/// code units, where astral characters count as 2 and ASCII entities count by
/// their length).
fn width(c: char) -> usize {
    entity(c).map_or_else(|| c.len_utf16(), str::len)
}

#[cfg(test)]
mod tests;
