//! Which one fleet a mention reaches, or which one notice it earns.
//!
//! Pure function of candidate fleets and mention text (Perplexity-style):
//! - Named fleet (first word matching fleet name, case-insensitive, optional `:` / `,`)
//!   routes directly to that fleet (or `Archived` / `Ambiguous`).
//! - Unaddressed mention: sole runnable fleet -> `Sole`; multiple runnable fleets -> `Choose`;
//!   none runnable -> `Unconfigured`.

use super::Subscriber;

/// What trails an addressed name and is not part of it: `incident: why?`.
const NAME_TERMINATORS: [char; 2] = [':', ','];

/// Where a mention goes.
#[derive(Debug, PartialEq, Eq)]
pub enum Route<'s, 'm> {
    /// The fleet named by the mention, and the remaining message text.
    Addressed {
        /// The fleet named.
        fleet: &'s Subscriber,
        /// What the person asked it.
        message: &'m str,
    },
    /// The sole runnable candidate, for an unaddressed mention.
    Sole {
        /// The fleet.
        fleet: &'s Subscriber,
        /// The whole message.
        message: &'m str,
    },
    /// No runnable fleet is available to answer.
    Unconfigured,
    /// No model runs; one fixed text answers in the thread.
    Notice(Notice<'s>),
}

/// Why a mention earns a notice rather than a run.
#[derive(Debug, PartialEq, Eq)]
pub enum Notice<'s> {
    /// The first word names two fleets whose names differ only in case.
    Ambiguous {
        /// The fleets it could mean.
        fleets: Vec<&'s Subscriber>,
    },
    /// Several runnable fleets could answer an unaddressed mention.
    Choose {
        /// The fleets a person can address.
        fleets: Vec<&'s Subscriber>,
    },
    /// The mention named a fleet that cannot run now: it was archived.
    Archived {
        /// The fleet named.
        fleet: &'s Subscriber,
    },
}

impl Route<'_, '_> {
    /// How this verdict is spelled in the admitted event's body and the log.
    #[must_use]
    pub const fn verdict(&self) -> &'static str {
        match self {
            Self::Addressed { .. } => "addressed",
            Self::Sole { .. } => "sole",
            Self::Unconfigured => "channel_not_configured",
            Self::Notice(notice) => notice.kind(),
        }
    }
}

impl Notice<'_> {
    /// The kind's stored spelling, for the operator event and the notice key.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Ambiguous { .. } => "ambiguous",
            Self::Choose { .. } => "choose",
            Self::Archived { .. } => "archived",
        }
    }
}

/// Routes one mention whose leading bot mention the caller already removed.
#[must_use]
pub fn route<'s, 'm>(subscribers: &'s [Subscriber], text: &'m str) -> Route<'s, 'm> {
    let text = text.trim_start();
    let (word, rest) = text
        .split_once(char::is_whitespace)
        .map_or((text, ""), |(word, rest)| (word, rest.trim_start()));
    let name = word.trim_end_matches(NAME_TERMINATORS);

    let named: Vec<&Subscriber> = subscribers
        .iter()
        .filter(|subscriber| !name.is_empty() && subscriber.name.eq_ignore_ascii_case(name))
        .collect();
    match named.as_slice() {
        [fleet] if fleet.runnable => Route::Addressed {
            fleet,
            message: rest,
        },
        [fleet] => Route::Notice(Notice::Archived { fleet }),
        [] => unaddressed(subscribers, text),
        [..] => Route::Notice(Notice::Ambiguous { fleets: named }),
    }
}

fn unaddressed<'s, 'm>(subscribers: &'s [Subscriber], text: &'m str) -> Route<'s, 'm> {
    let runnable: Vec<&Subscriber> = subscribers
        .iter()
        .filter(|subscriber| subscriber.runnable)
        .collect();
    match runnable.as_slice() {
        [] => Route::Unconfigured,
        [fleet] => Route::Sole {
            fleet,
            message: text,
        },
        [..] => Route::Notice(Notice::Choose { fleets: runnable }),
    }
}

#[cfg(test)]
#[path = "route_tests.rs"]
mod tests;
