//! Conservative subset of completed inline Markdown links and images. Code,
//! quotes, HTML and incomplete destinations never participate in selection.
use af_wire::artifact;
use af_wire::memory::INDEXED_TEXT_MAX_BYTES;
use std::fmt::Write as _;
use std::{borrow::Cow, collections::HashSet};

/// `answer` with a line after it for each file in `too_long`, so the person
/// knows why that link leads nowhere.
pub(super) fn with_undelivered(answer: &str, too_long: &[Cow<'_, str>]) -> String {
    let mut told = answer.to_owned();
    for path in too_long {
        let name = path.rsplit('/').next().unwrap_or(path);
        let bytes = path.len();
        let _written = write!(
            told,
            "\n\nThe file \"{name}\" was not delivered: its path is {bytes} bytes long, and \
             at most {INDEXED_TEXT_MAX_BYTES} can be kept. Give it a shorter path and ask again."
        );
    }
    told
}

pub(super) fn references(answer: &str) -> Vec<Cow<'_, str>> {
    let mut paths = Vec::new();
    let mut seen = HashSet::new();
    let mut fence = None;
    let mut code = 0;
    for line in answer.lines() {
        let trimmed = line.trim_start();
        if let Some((marker, count)) = fence {
            if trimmed.chars().take_while(|c| *c == marker).count() >= count
                && trimmed.trim_matches(marker).trim().is_empty()
            {
                fence = None;
            }
            continue;
        }
        if trimmed.starts_with("~~~") || trimmed.starts_with("```") {
            if let Some(marker) = trimmed.chars().next() {
                fence = Some((marker, trimmed.chars().take_while(|c| *c == marker).count()));
            }
            continue;
        }
        if line.starts_with("    ") || line.starts_with('\t') || trimmed.starts_with(['>', '<']) {
            continue;
        }
        let mut line_rest = line;
        while !line_rest.is_empty() {
            let (part, ticks) = line_rest.split_at(line_rest.find('`').unwrap_or(line_rest.len()));
            if code == 0 {
                let mut rest = part;
                while let Some((before, tail)) = rest.split_once("](") {
                    rest = tail;
                    let Some((prefix, _)) = before.rsplit_once('[') else {
                        continue;
                    };
                    if prefix.ends_with('\\') {
                        continue;
                    }
                    if !tail
                        .trim_start()
                        .trim_start_matches('<')
                        .starts_with("/workspace/")
                    {
                        continue;
                    }
                    let Some((dest, next)) = destination(tail) else {
                        break;
                    };
                    rest = next;
                    let decoded = if dest.contains("%20") {
                        Cow::Owned(dest.replace("%20", " "))
                    } else {
                        Cow::Borrowed(dest)
                    };
                    if artifact::relative(&decoded).is_some() && seen.insert(decoded.clone()) {
                        paths.push(decoded);
                    }
                }
            }
            line_rest = ticks.trim_start_matches('`');
            let count = ticks.len() - line_rest.len();
            if count > 0 {
                if code == 0 {
                    code = count;
                } else if code == count {
                    code = 0;
                }
            }
        }
    }
    paths
}

// A closing parenthesis inside a filename must never select a shorter file.
fn destination(tail: &str) -> Option<(&str, &str)> {
    let tail = tail.trim_start();
    if let Some(quoted) = tail.strip_prefix('<') {
        let (path, end) = quoted.split_once('>')?;
        return Some((path, end.trim_start().strip_prefix(')')?));
    }
    let mut depth = 0_usize;
    for (index, byte) in tail.bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' if depth == 0 => return Some((tail[..index].trim_end(), &tail[index + 1..])),
            b')' => depth -= 1,
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::references;

    #[test]
    fn artifact_links_ignore_external_escaped_and_unfinished_examples() {
        let answer = r"missing](/workspace/missing)
\[escaped](/workspace/escaped)
[external](https://example.org/file)
[valid](/workspace/valid)
~~~md
[example](/workspace/example)";
        assert_eq!(references(answer), ["/workspace/valid"]);
    }

    #[test]
    fn artifact_filenames_with_parentheses_are_never_truncated() {
        let answer =
            "[a](/workspace/report(1).csv) [b](</workspace/a (2).csv>) [bad](/workspace/report(1)";
        assert_eq!(
            references(answer),
            ["/workspace/report(1).csv", "/workspace/a (2).csv"]
        );
    }

    #[test]
    fn artifact_references_keep_first_occurrence_order_past_one_byte() {
        let paths: Vec<_> = (0..300)
            .map(|n| format!("/workspace/file-{n}.md"))
            .collect();
        let links: Vec<_> = paths.iter().map(|path| format!("[file]({path})")).collect();
        let reply = links.join(" ");
        assert_eq!(references(&format!("{reply} {reply}")), paths);
    }

    #[test]
    fn only_complete_inline_destinations_are_selected_once() {
        let reply = "``[example](/workspace/code) ` example``\n`[example](/workspace/code)`\n> [quoted](/workspace/quoted)\n~~~\n[code](/workspace/code)\n~~~\n![image](/workspace/screenshot.png) [a](/workspace/my%20notes.md) [again](</workspace/my notes.md>) [partial](/workspace/no";
        assert_eq!(
            references(reply),
            ["/workspace/screenshot.png", "/workspace/my notes.md"]
        );
    }
}
