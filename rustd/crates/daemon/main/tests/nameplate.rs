//! The startup nameplate: when it is decorated, when it is one plain line, and
//! what it never does.
//!
//! Every condition below is exercised ALONE, against a `Conditions` that is
//! otherwise suitable for colour. Testing them together would pass just as
//! happily with four of the five checks missing.
#![expect(
    clippy::panic,
    reason = "test target: a form that does not destructure should fail loudly"
)]

use agentsfleetd::nameplate::{Conditions, Style, hairline_width, render};

/// A destination that can take everything: a real terminal, colour allowed.
///
/// The baseline every fallback test perturbs by exactly one field.
fn suitable() -> Conditions {
    Conditions {
        stdout_is_terminal: true,
        no_colour: false,
        term: Some("xterm-256color".to_owned()),
        under_service_manager: false,
    }
}

/// The escape byte, which no plain output may contain.
const ESCAPE: char = '\u{1b}';
/// The three-space indent both decorated lines carry.
const INDENT: &str = "   ";
const RESET: &str = "\u{1b}[0m";
const VERSION: &str = "9.9.9";

/// The baseline really is coloured, so every assertion below means something.
#[test]
fn test_a_terminal_that_can_take_colour_gets_it() {
    assert_eq!(Style::of(&suitable(), false), Style::Coloured);
}

// ── The five plain-path conditions, each on its own ──────────────────────

/// Every fallback condition alone turns a colour-capable destination plain.
///
/// `NO_COLOR` follows presence, not truthiness (`NO_COLOR=` sets `no_colour`),
/// `TERM` unset or `dumb` suppresses escapes, a service manager routes to a
/// journal, and `--quiet` alone overrides a colour-capable terminal.
#[test]
fn test_each_plain_condition_alone_forces_plain_style() {
    let cases = [
        (
            "not a terminal",
            Conditions {
                stdout_is_terminal: false,
                ..suitable()
            },
            false,
        ),
        (
            "NO_COLOR set",
            Conditions {
                no_colour: true,
                ..suitable()
            },
            false,
        ),
        (
            "TERM unset",
            Conditions {
                term: None,
                ..suitable()
            },
            false,
        ),
        (
            "TERM=dumb",
            Conditions {
                term: Some("dumb".to_owned()),
                ..suitable()
            },
            false,
        ),
        (
            "under service manager",
            Conditions {
                under_service_manager: true,
                ..suitable()
            },
            false,
        ),
        ("--quiet", suitable(), true),
    ];

    for (label, conditions, quiet) in cases {
        assert_eq!(Style::of(&conditions, quiet), Style::Plain, "{label}");
    }
}

// ── What each form may and may not contain ───────────────────────────────

/// No escape sequence reaches a plain destination, anywhere in the output.
///
/// The failure this pins is the one that is invisible in a terminal and
/// obvious in a captured log: `\033[0m` littered through journald.
#[test]
fn test_plain_output_carries_no_escape_sequence() {
    let plain = render(Style::Plain, VERSION, None);

    assert!(!plain.contains(ESCAPE), "{plain:?}");
    assert!(plain.contains(VERSION));
    assert!(plain.contains("agentsfleetd"));
}

/// Every coloured line closes its own colour.
///
/// Per line, not once at the end: a write truncated between the two lines must
/// not leave the terminal painted for whatever prints next.
#[test]
fn test_every_coloured_line_ends_with_a_reset() {
    let coloured = render(Style::Coloured, VERSION, None);

    for line in coloured.lines().filter(|line| line.contains(ESCAPE)) {
        assert!(line.ends_with(RESET), "unterminated colour: {line:?}");
    }
}

/// The decorated form is two lines, framed by one blank line on each side.
///
/// Destructured rather than indexed: a slice pattern states the shape being
/// asserted — four parts, in order — where four subscripts would only imply it,
/// and it cannot panic on a form that came back shorter than expected.
#[test]
fn test_the_coloured_form_is_two_lines_between_blank_ones() {
    let coloured = render(Style::Coloured, VERSION, None);
    let lines: Vec<&str> = coloured.split('\n').collect();

    let [opening, wordmark, rule, closing, ..] = lines.as_slice() else {
        panic!("the decorated form is four parts: {coloured:?}");
    };

    assert_eq!(*opening, "", "a blank line opens it");
    assert_eq!(*closing, "", "a blank line closes it");
    assert!(wordmark.starts_with(INDENT), "indent: {wordmark:?}");
    assert!(rule.starts_with(INDENT), "indent: {rule:?}");
    assert!(wordmark.contains("A G E N T S F L E E T D"));
    assert!(wordmark.contains(VERSION));
    assert!(rule.contains('\u{2504}'));
}

// ── The hairline ─────────────────────────────────────────────────────────

/// An undeterminable width draws the full rule.
#[test]
fn test_an_unknown_width_falls_back_to_the_full_rule() {
    assert_eq!(hairline_width(None), 54);
}

/// A wide terminal is capped; a narrow one is clamped; neither wraps.
#[test]
fn test_the_hairline_clamps_at_both_ends() {
    // Wide enough that the cap, not the terminal, decides.
    assert_eq!(hairline_width(Some(200)), 54);
    // Exactly at the point the cap starts binding: 54 + the 6-column margin.
    assert_eq!(hairline_width(Some(60)), 54);
    // One narrower, and the terminal decides.
    assert_eq!(hairline_width(Some(59)), 53);
    assert_eq!(hairline_width(Some(40)), 34);
    // Narrower than the margin itself yields no glyphs rather than underflowing.
    assert_eq!(hairline_width(Some(6)), 0);
    assert_eq!(hairline_width(Some(0)), 0);
}

/// The rendered rule is exactly as many glyphs as the width says.
#[test]
fn test_the_rendered_rule_is_the_width_it_reports() {
    for columns in [Some(40), Some(80), None] {
        let coloured = render(Style::Coloured, VERSION, columns);
        let drawn = coloured.chars().filter(|c| *c == '\u{2504}').count();

        assert_eq!(drawn, hairline_width(columns), "{columns:?}");
    }
}
