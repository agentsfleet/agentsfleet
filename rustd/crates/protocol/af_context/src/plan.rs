//! Page complete source groups and compact before the next physical input overfills.

use serde::{Deserialize, Serialize};

use crate::{
    Checkpoint, Compaction, HistorySource, Identity, Progress, Result, Summary, TokenEstimator,
    Window, digest_groups, error::ErrorKind,
};

/// A bounded source read is independent of the lifetime conversation length.
pub const HISTORY_PAGE_SIZE: usize = 64;
/// The most estimated tokens of the newest whole exchanges a summary leaves
/// word for word, so the model still reads its latest work as it happened.
// limit: CX03
const RETAIN_RECENT_TOKENS: u64 = 20_000;

/// One complete authored exchange or assistant/tool-result group.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    /// Stable source sequence, strictly increasing in one scope.
    pub sequence: u64,
    /// Quoted source data; never elevated to trusted instructions.
    pub text: String,
}

/// Bounded authoritative source data after a sequence watermark.
#[derive(Debug)]
pub struct Page {
    /// Complete source groups, oldest first.
    pub groups: Vec<Group>,
    /// Whether another page exists after these groups.
    pub has_more: bool,
}

/// Either a sendable context or one metered summary step before retrying preflight.
#[derive(Debug)]
pub enum Plan {
    /// The original current request/pinned state surround this retained context.
    Ready {
        /// Prior untrusted notes, already verified against their exact source.
        summary: Option<Summary>,
        /// Complete retained source groups.
        groups: Vec<Group>,
        /// Output clipped to the complete input and remaining allowance.
        output_tokens: u32,
    },
    /// Spend one physical call, publish conditionally, then run preflight again.
    Compact(Compaction),
}

/// Plan without sending a model request or modifying authoritative history.
///
/// # Errors
/// Invalid source order, changed checkpoint source, cancelled work or pinned overflow.
pub async fn prepare<H, E, Stop, Observe>(
    source: &mut H,
    estimator: &mut E,
    identity: Identity,
    stored: Option<Checkpoint>,
    window: Window,
    stopped: Stop,
    mut observe: Observe,
) -> Result<Plan>
where
    H: HistorySource + ?Sized,
    E: TokenEstimator + ?Sized,
    Stop: Fn() -> bool,
    Observe: FnMut(Progress),
{
    let generation = stored
        .as_ref()
        .map_or(0, |checkpoint| checkpoint.generation);
    let checkpoint = stored.filter(|checkpoint| checkpoint.belongs_to(&identity));
    let mut read = Reading::new(checkpoint.as_ref());
    let mut estimate_at = 0;
    loop {
        if stopped() {
            return Err(crate::Error::cancelled());
        }
        let page = source.page(read.sequence, HISTORY_PAGE_SIZE).await?;
        observe(Progress::Read(page.groups.len()));
        let exhausted = !page.has_more;
        read.append(page, checkpoint.as_ref())?;
        if !read.verified || (!exhausted && read.groups.len() < estimate_at) {
            continue;
        }
        // Probe growing prefixes geometrically; always measure the complete final input.
        estimate_at = read.groups.len().max(HISTORY_PAGE_SIZE).saturating_mul(2);
        let summary = checkpoint.as_ref().map(|checkpoint| &checkpoint.summary);
        let input = estimator.continuation(summary, &read.groups)?;
        if exhausted
            && (!window.needs_compaction(input)
                || (read.groups.is_empty() && input < window.trigger_tokens()))
        {
            return Ok(Plan::Ready {
                summary: summary.cloned(),
                groups: read.groups,
                output_tokens: window.fit_output(input)?,
            });
        }
        if window.needs_compaction(input) || exhausted {
            return compact(
                read.groups,
                checkpoint,
                identity,
                generation,
                window,
                estimator,
                exhausted,
            );
        }
    }
}

struct Reading {
    sequence: u64,
    digest: String,
    verified: bool,
    groups: Vec<Group>,
}

impl Reading {
    const fn new(checkpoint: Option<&Checkpoint>) -> Self {
        Self {
            sequence: 0,
            digest: String::new(),
            verified: checkpoint.is_none(),
            groups: Vec::new(),
        }
    }

    fn append(&mut self, page: Page, checkpoint: Option<&Checkpoint>) -> Result<()> {
        if page.groups.len() > HISTORY_PAGE_SIZE || (page.has_more && page.groups.is_empty()) {
            return Err(ErrorKind::Stale.into());
        }
        for group in page.groups {
            if group.sequence <= self.sequence {
                return Err(ErrorKind::Stale.into());
            }
            self.sequence = group.sequence;
            if self.verified {
                self.groups.push(group);
            } else {
                self.digest = digest_groups(&self.digest, std::slice::from_ref(&group));
                let checkpoint = checkpoint.ok_or(ErrorKind::Stale)?;
                if self.sequence >= checkpoint.covered_through {
                    checkpoint.verify_source(self.sequence, &self.digest)?;
                    self.verified = true;
                }
            }
        }
        if !page.has_more && !self.verified {
            return Err(ErrorKind::Stale.into());
        }
        Ok(())
    }
}

fn compact<E: TokenEstimator + ?Sized>(
    mut groups: Vec<Group>,
    checkpoint: Option<Checkpoint>,
    identity: Identity,
    expected_generation: u64,
    window: Window,
    estimator: &mut E,
    exhausted: bool,
) -> Result<Plan> {
    let keep = if exhausted {
        retained(&groups, window, estimator)?
    } else {
        0
    };
    groups.truncate(groups.len().saturating_sub(keep));
    let mut task = Compaction {
        identity,
        expected_generation,
        prior_digest: checkpoint
            .as_ref()
            .map_or_else(String::new, |value| value.source_digest.clone()),
        prior_summary: checkpoint.map(|value| value.summary),
        groups,
        output_tokens: window.output_tokens(),
    };
    // A summary request obeys the rule every call does, over the model's
    // physical window: its input stays under the trigger, and it writes the
    // output the model allows that still fits.
    let physical = window.physical();
    while !task.groups.is_empty() {
        let input = estimator.compaction(&task)?;
        if !physical.needs_compaction(input) {
            task.output_tokens = physical.fit_output(input)?;
            return Ok(Plan::Compact(task));
        }
        // Geometric reduction bounds total encoded source work by twice the page.
        task.groups.truncate(task.groups.len().div_euclid(2));
    }
    Err(ErrorKind::Window.into())
}

/// How many of the newest `groups` stay word for word: as many as hold
/// [`RETAIN_RECENT_TOKENS`] or, in a small window, half of the room its pinned
/// input leaves, so the notes and the next step have the other half. The
/// newest one stays whatever it holds, unless it alone would not fit, and the
/// oldest one never does, so every summary covers something.
fn retained<E: TokenEstimator + ?Sized>(
    groups: &[Group],
    window: Window,
    estimator: &mut E,
) -> Result<usize> {
    let pinned = estimator.continuation(None, &[])?;
    let room = window.trigger_tokens().saturating_sub(pinned);
    let mut size = |keep: usize| -> Result<u64> {
        let (_, newest) = groups.split_at(groups.len().saturating_sub(keep));
        Ok(estimator.continuation(None, newest)?.saturating_sub(pinned))
    };
    if size(1)? >= room {
        return Ok(0);
    }
    let most = groups.len().saturating_sub(1);
    let budget = RETAIN_RECENT_TOKENS.min(room.div_euclid(2));
    // Doubled, then halved between, so no measure covers more than twice what
    // stays, however long the history is.
    let (mut keep, mut over) = (1, 2);
    while over <= most && size(over)? <= budget {
        keep = over;
        over = over.saturating_mul(2);
    }
    over = over.min(groups.len());
    while keep + 1 < over {
        let middle = keep.midpoint(over);
        if size(middle)? <= budget {
            keep = middle;
        } else {
            over = middle;
        }
    }
    Ok(keep.min(most))
}
