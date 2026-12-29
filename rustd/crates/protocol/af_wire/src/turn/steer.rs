//! The operator's steer: the one request body a person writes to a fleet, and
//! the answer it gets. Split from `turn.rs` at the length cap.

use std::borrow::Cow;

use af_validate::{TEXT_MAX_CHARS, nul_free};
use garde::Validate;
use serde::{Deserialize, Serialize};

/// `POST /v1/workspaces/{ws}/fleets/{id}/messages` — an operator's steer.
///
/// Unknown fields are refused with 400. A field this endpoint does not read is
/// a typo, or a feature it lacks. Ignoring it would let a client believe a
/// setting took effect.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct SteerRequest<'a> {
    /// What to say to the fleet: 0 to 1,048,576 characters, with no NUL
    /// character. May be empty only when multipart files are attached or
    /// `upload_ids` is non-empty.
    ///
    /// Counted on the decoded text, which is what reaches the stream. The
    /// escaped form a client sends is not what counts against the limit.
    #[serde(borrow)]
    #[garde(length(chars, max = TEXT_MAX_CHARS), custom(nul_free))]
    pub message: Cow<'a, str>,

    /// Your retry identifier, 1 to 2,631 bytes with no NUL character (U+0000).
    ///
    /// Reuse it with the same message and sender for one run and charge. Reuse with different
    /// text or sender returns 409 `UZ-AGT-016`. Each person is one sender; workspace API keys
    /// share one sender. Omit it to create a new message on every request. Safe retries
    /// remain valid after stopping or pausing the fleet.
    //
    // A timeout does not prove an operation failed, and a server cannot tell a
    // retried POST from a second press — the bytes are identical — so only the
    // caller can say which it is. The ledger keys the turn
    // `<fleet_id>:<operation_id>` (`afd_turns::view::steer`), so a retry conflicts on
    // `UNIQUE (producer, producer_key)` and is answered from the first row.
    // Optional on purpose: a human in a terminal has no operation to name, and
    // forcing one would make every caller invent a value whose only job is to
    // be unique. NUL is refused because the ledger stores the id in a Postgres
    // `text` column, which cannot hold it: accepted, it failed the insert as a
    // 500.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    #[garde(inner(length(bytes, min = 1, max = OPERATION_ID_MAX_BYTES), custom(nul_free)))]
    pub operation_id: Option<Cow<'a, str>>,

    /// For an addressed message, wake this other active fleet in the same
    /// workspace with the recipient's successful answer. Omit for a direct send.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub reply_to_fleet_id: Option<String>,

    /// Identifiers of files already uploaded to this fleet, reused without
    /// re-uploading bytes (for example, when retrying a failed message).
    ///
    /// Every identifier must be a version 7 UUID belonging to this workspace
    /// and fleet whose upload completed. Unowned, unknown, or incomplete
    /// identifiers are refused with 400 `UZ-REQ-001`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[garde(inner(
        length(bytes, min = 36, max = 36),
        pattern(r"^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-7[0-9a-fA-F]{3}-[89aAbB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$")
    ))]
    pub upload_ids: Vec<String>,
}

/// Leading `request` JSON part for a multipart steer message.
#[cfg(feature = "openapi")]
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SteerMultipartRequest {
    /// What to say to the fleet: 0 to 1,048,576 characters, with no NUL
    /// character. May be empty only when multipart files are attached.
    #[schema(max_length = 1_048_576)]
    pub message: String,
    /// Required retry identifier: a version 7 universally unique identifier
    /// (UUID). Reuse it with the same message, files, and sender for one run
    /// and charge; reusing it with a different payload returns 409 `UZ-AGT-016`.
    #[schema(min_length = 36, max_length = 36)]
    pub operation_id: String,
    /// Optional source fleet to wake with the answer, as for a JSON message.
    pub reply_to_fleet_id: Option<String>,
}

/// Multipart `POST /v1/workspaces/{ws}/fleets/{id}/messages` body: a leading
/// `request` JSON part (with `UUIDv7` `operation_id`) followed by zero or more
/// `file` parts up to 20 MiB each.
#[cfg(feature = "openapi")]
#[derive(Debug, Deserialize, utoipa::ToSchema)]
#[serde(deny_unknown_fields)]
pub struct SteerMultipart {
    /// Leading JSON part matching `SteerMultipartRequest`.
    pub request: SteerMultipartRequest,
    /// Zero or more uploaded file parts (up to 20 MiB per file).
    #[schema(value_type = Option<Vec<String>>, format = Binary, nullable = false)]
    pub file: Option<Vec<Vec<u8>>>,
}

/// The longest client operation identity a steer may carry: what one btree
/// index row holds.
///
/// The ledger stores it as `<fleet_id>:<operation_id>` in `loops.done_turns`'
/// `UNIQUE (thread_id, producer, producer_key)`. Postgres refuses an index row
/// past 2,704 bytes; less its 8-byte tuple header, the 16-byte `thread_id`
/// UUID, the producer `steer` with its 1-byte header padded to 8 bytes, the
/// key's 4-byte varlena header and the 37-byte `<fleet_id>:` prefix, 2,631
/// remain.
///
/// The `operation_id` description spells this number out, because that
/// description is published and a constant's name means nothing to a client.
// limit: DB10
pub const OPERATION_ID_MAX_BYTES: usize = 2704 - 8 - 8 - 4 - 37 - 16;

/// Where an accepted steer went.
///
/// `started`: nothing was waiting and no run was live, so it starts a run.
/// `folded`: the fleet's live run takes it at its next safe boundary.
/// `queued`: it runs after the work ahead of it.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SteerDisposition {
    /// Starts a run of its own.
    Started,
    /// Joins the fleet's live run.
    Folded,
    /// Waits behind earlier work.
    Queued,
}

/// What a steer returns once agentsfleet accepts the request.
///
/// The response carries the id the run is found under. Filter the live turn
/// tail on `turn_id` to follow the message you just sent.
// Unknown fields are tolerated here, unlike on the request: this is a reply a
// client reads, and a field a newer daemon adds must not break an older client.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteerAccepted<'a> {
    /// Always `accepted`.
    #[serde(borrow)]
    pub status: Cow<'a, str>,
    /// The canonical turn id the steer became.
    #[serde(borrow)]
    pub turn_id: Cow<'a, str>,
    /// Whether an earlier send of the same `operation_id` already admitted this
    /// message. When `true`, `turn_id` is that send's turn, which may have
    /// run already. `false` when this call admitted it.
    pub replayed: bool,
    /// Where the message went.
    pub disposition: SteerDisposition,
    /// The run the message joined, when `disposition` is `folded`.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub folded_into_turn_id: Option<Cow<'a, str>>,
}

/// What a fleet's steer stores as its request: the words the target reads,
/// and which fleet sent them.
///
/// `message` is the sender line, a newline, then the words, composed once by
/// [`FleetSteerBody::new`]. The model, the chat and the history all read
/// `message` (`message_of`), so the target is told who asked whichever way it
/// reads the turn, and can answer with the same tool. The words are stored
/// once: a second copy would double what the target's run carries in its
/// frame.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FleetSteerBody<'a> {
    /// The sender line, a newline, then the words the sender wrote, with its
    /// secret values masked.
    #[serde(borrow)]
    pub message: Cow<'a, str>,
    /// The fleet that sent it.
    #[serde(borrow)]
    pub sender_fleet_id: Cow<'a, str>,
    /// That fleet's saved name when it sent it.
    #[serde(borrow)]
    pub sender_fleet_name: Cow<'a, str>,
    /// The turn the sender was running when it sent it.
    #[serde(borrow)]
    pub sender_turn_id: Cow<'a, str>,
    /// Up to three recent masked text fingerprints, newest first, used to detect
    /// unchanged exchanges between the same two fleets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exchange: Vec<String>,
}

impl<'a> FleetSteerBody<'a> {
    /// The body for `text`, sent by the fleet `sender_fleet_id`, saved as
    /// `sender_fleet_name`, while it ran `sender_turn_id`.
    #[must_use]
    pub fn new(
        text: &str,
        sender_fleet_id: &'a str,
        sender_fleet_name: &'a str,
        sender_turn_id: &'a str,
    ) -> Self {
        let line = sender_line(sender_fleet_name, sender_fleet_id);
        Self {
            message: Cow::Owned(format!("{line}\n{text}")),
            sender_fleet_id: Cow::Borrowed(sender_fleet_id),
            sender_fleet_name: Cow::Borrowed(sender_fleet_name),
            sender_turn_id: Cow::Borrowed(sender_turn_id),
            exchange: Vec::new(),
        }
    }
}

/// The first line of a fleet's steer: who sent it, and how to answer.
#[must_use]
pub fn sender_line(name: &str, fleet_id: &str) -> String {
    format!(
        "[from fleet {name}, fleet_id {fleet_id}; use fleet_steer to that id for answers or follow-ups only, skip acknowledgments]"
    )
}
