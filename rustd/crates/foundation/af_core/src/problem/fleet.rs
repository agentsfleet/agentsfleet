//! What a client is told about the fleet plane — a runner's refusals, and a
//! fleet's own.
//!
//! The statuses on the `UZ-RUN-*` rows are part of the runner wire: the stock
//! runner classifies a refusal by BOTH status and code, and several entries
//! carry a note saying so where a plausible-looking change would break it.

use super::Problem;
use crate::error_code;

/// This family's entries, in `REGISTRY` order.
pub(super) const FLEET: &[Problem] = &[
    Problem {
        code: error_code::RUN_INVALID_RUNNER_TOKEN,
        status: 401,
        title: "Invalid runner token",
        hint: "The Bearer runner_token is missing, malformed, or not recognized. Re-register the runner.",
        user_message: None,
    },
    Problem {
        code: error_code::RUN_STALE_FENCING_TOKEN,
        // 409, and the word is exact: two runners each hold a run they
        // believe is live, and the fence is what settles which one is. Not a
        // 403 — nothing about the credential is wrong — and not a 410, because
        // the resource is very much still there, owned by somebody else.
        status: 409,
        title: "Stale fencing token",
        hint: "The run was reassigned to a newer holder, or the token is not the run's own. This request is refused; the current holder's work wins.",
        // Not dashboard-facing: this rides the runner-to-control-plane wire.
        user_message: None,
    },
    Problem {
        code: error_code::RUN_NOT_FOUND,
        status: 404,
        title: "Run not found",
        hint: "No active run matches this run_id for the presenting runner; it may have expired, been reassigned, or never existed.",
        user_message: None,
    },
    Problem {
        code: error_code::RUN_ADMIN_STATE_BLOCKED,
        status: 401,
        title: "Runner admin state blocks access",
        hint: "This runner is revoked or deleted and cannot call the runner plane. Re-enroll the host to mint a fresh runner token.",
        user_message: None,
    },
    Problem {
        code: error_code::RUN_ADMIN_PAUSED,
        status: 503,
        title: "Runner paused by an operator",
        hint: "This runner is cordoned or draining. It keeps running and reconnecting, takes no new work, and resumes after `agentsfleet platform runners uncordon` or `undrain`.",
        user_message: None,
    },
    Problem {
        code: error_code::RUN_LOST,
        status: 409,
        title: "Run lost",
        hint: "The run moved to another runner before renewal. The former runner must stop its child.",
        user_message: None,
    },
    Problem {
        code: error_code::RUN_RENEWAL_NO_CREDITS,
        // 402, and load-bearing: the stock runner classifies a renew refusal
        // by status AND code, and stops the run on this pair.
        status: 402,
        title: "Run renewal blocked: no credits",
        hint: "The tenant balance cannot cover the run's next slice or its task's goal check. The run stops cleanly. Add credit before it starts again.",
        user_message: None,
    },
    Problem {
        code: error_code::RUNNER_NOT_FOUND,
        status: 404,
        title: "Runner not found",
        hint: "No runner matches this runner_id. Verify the platform admin minted the runner before mutating it.",
        user_message: Some(
            "We couldn't find that runner. It may have been removed — refresh the list.",
        ),
    },
    Problem {
        code: error_code::RUNNER_MUST_REVOKE_FIRST,
        status: 409,
        title: "Active runner must be revoked before deletion",
        hint: "Revoke the runner first with `PATCH /v1/admin/runners/{runner_id}` body `{\"action\": \"revoke\"}`, then retry DELETE.",
        user_message: Some("This runner is still live. Revoke it first, then delete it."),
    },
    Problem {
        code: error_code::RUN_SELFTEST_REFUSED,
        status: 409,
        title: "Self-test refused: runner is revoked",
        hint: "A revoked runner never heartbeats again, so it cannot pick the request up. Enroll a replacement runner and test that one instead.",
        user_message: Some(
            "This runner is revoked, so it can't run a self-test. Enroll a new runner to test one.",
        ),
    },
    Problem {
        code: error_code::MESSAGE_NO_CHANNEL,
        status: 409,
        title: "Event has no thread to message",
        hint: "The event came from an API steer, a webhook or a schedule, so no thread is waiting. Say it in the run's answer instead.",
        user_message: None,
    },
    Problem {
        code: error_code::RUN_FRAME_TOO_LARGE,
        status: 413,
        title: "Run too large to send",
        hint: "The run's message, instructions and history pass the runner's 32 MiB frame. Shorten the message or start a new conversation.",
        user_message: Some(
            "This message is too large for a run to carry. Shorten it or start a new conversation, then try again.",
        ),
    },
    Problem {
        code: error_code::RUN_STREAM_SUPERSEDED,
        status: 409,
        title: "Runner stream superseded",
        hint: "A newer connection owns this runner. Stop this process and check for another process using its token.",
        user_message: None,
    },
    Problem {
        code: error_code::RUN_CANCELLED,
        status: 409,
        title: "Run cancelled",
        hint: "The fleet was archived. Stop this run and report its final result.",
        user_message: None,
    },
    Problem {
        code: error_code::RUN_PROTOCOL_UNSUPPORTED,
        status: 400,
        title: "Runner protocol unsupported",
        hint: "Check the runner logs for an invalid stream message or a refused TLS key exchange. Deploy the daemon and runners together.",
        user_message: None,
    },
    Problem {
        code: error_code::RUN_STREAM_DISCONNECTED,
        status: 503,
        title: "Runner stream disconnected",
        hint: "The runner reconnects on its own. If this repeats, check that it can reach AGENTSFLEET_RUNNER_STREAM_URL over UDP or TCP.",
        user_message: None,
    },
    Problem {
        code: error_code::RUNNER_TENANT_MANAGED,
        status: 409,
        title: "Tenant-managed runner",
        hint: "A tenant runner's token is rotated by its tenant through `PATCH /v1/tenants/me/runners/{runner_id}`. Revoke the runner instead if it must stop.",
        user_message: None,
    },
    Problem {
        code: error_code::RUNNER_PLACEMENT_REFUSED,
        status: 500,
        title: "Runner placement refused",
        hint: "Issue refused work the assignment should have filtered for this runner. Report it: the placement filter has a hole.",
        user_message: None,
    },
    super::checkpoint::INCOMPATIBLE,
    super::checkpoint::CONFLICT,
    super::checkpoint::UNAVAILABLE,
    super::checkpoint::LIMIT,
    super::checkpoint::UNCONFIGURED,
    Problem {
        code: error_code::RUNNER_HOST_REGISTERED,
        status: 409,
        title: "Host already registered",
        hint: "Its owner already registered a runner for this host_id; the Location header names it. Rotate its token with a `PATCH` of that runner carrying `{\"action\":\"rotate\"}`, or revoke and delete it before registering the host again.",
        user_message: None,
    },
    Problem {
        code: error_code::AGENTSFLEET_CREDENTIAL_MISSING,
        // 424: the fleet's own request is well-formed; what is missing is a
        // credential it depends on, which is the distinction this status
        // exists to make.
        status: 424,
        title: "Fleet credential missing",
        hint: "A required credential is not in the vault. Add it with: `agentsfleet secrets create <NAME>`",
        // Not dashboard-facing: this is a CLI and API-key surface, and on the
        // run path it is logged rather than rendered at all.
        user_message: None,
    },
    Problem {
        code: error_code::AGENTSFLEET_NAME_EXISTS,
        status: 409,
        title: "Fleet name already exists",
        hint: "A Fleet with this name already exists. Find its id with `agentsfleet fleet list`, choose another name or run `agentsfleet fleet delete <fleet_id>`, then create again.",
        // No dashboard sentence: an explicit name is a command-line and
        // API-key surface, because the dashboard's create names nothing and
        // takes the id-derived name instead of ever seeing this.
        user_message: None,
    },
    Problem {
        code: error_code::AGENTSFLEET_INVALID_CONFIG,
        status: 400,
        title: "Invalid fleet config",
        hint: "The configuration is malformed. Check the field the log line names beside the request id, then try again.",
        user_message: Some("That fleet's configuration isn't valid. Check it, then try again."),
    },
    Problem {
        code: error_code::AGENTSFLEET_NOT_FOUND,
        // 404, because collapsing "no such fleet" and "another workspace's
        // fleet" into one status is what keeps the endpoint from being an
        // oracle for which identifiers are real.
        status: 404,
        title: "Fleet not found",
        hint: "Fleet not found. Verify the fleet_id and that it has not been deleted.",
        user_message: Some(
            "We couldn't find that Fleet. It may have been deleted, or the identifier doesn't match one in this workspace.",
        ),
    },
    Problem {
        code: error_code::AGENTSFLEET_NOT_ACTIVE,
        status: 409,
        title: "Fleet is not active",
        hint: "This fleet was archived and refuses new work. Check it with `agentsfleet fleet show <fleet>`.",
        user_message: Some("This Fleet isn't active, so it can't take new work."),
    },
    Problem {
        code: error_code::TURN_NOT_FOUND,
        status: 404,
        title: "Event not found",
        hint: "This fleet has no event with that identifier in this workspace. An event in another workspace answers the same.",
        user_message: Some(
            "We couldn't find that event. It may have aged out, or the identifier doesn't match one on this Fleet.",
        ),
    },
    Problem {
        code: error_code::TOOL_CALL_NOT_FOUND,
        status: 404,
        title: "Tool call not found",
        hint: "No full output was kept for that call on this event. Use the call_id the thread shows, as {fence}:{n}. A call in another workspace answers the same.",
        user_message: Some(
            "The full output of this call wasn't kept. The thread still shows its first and last lines.",
        ),
    },
    Problem {
        code: error_code::AGENTSFLEET_ARCHIVED,
        status: 409,
        title: "Fleet is archived",
        hint: "This fleet is archived, and archive is terminal: no status or name change applies. Delete it with `agentsfleet fleet delete <fleet_id>`, or set up a new fleet.",
        user_message: Some(
            "This Fleet is archived and can't change. Delete it, or set up a new Fleet.",
        ),
    },
    Problem {
        code: error_code::TURN_FINISHED,
        status: 409,
        title: "Turn already finished",
        hint: "This turn finished before Stop reached it, so its answer or failure stands. `current_state` names its status. Read the turn for its answer.",
        user_message: Some("This turn already finished. Its answer is in the conversation."),
    },
    Problem {
        code: error_code::AGENTSFLEET_OPERATION_CONFLICT,
        status: 409,
        title: "Operation already used",
        hint: "This operation_id was already sent with a different message, or by another sender (a workspace's API keys count as one). Retry exactly what you first sent, or send a new message under a new operation_id.",
        user_message: Some(
            "This message conflicts with one already sent. Send it again as a new message.",
        ),
    },
    Problem {
        code: error_code::FLEET_ACCESS_NAME_NOT_FOUND,
        status: 404,
        title: "Requested access not in workspace",
        hint: "Store the secret in the workspace vault or connect the app, then ask again with its exact name.",
        // Not dashboard-facing: a run's `request_access` tool reads it.
        user_message: None,
    },
    Problem {
        code: error_code::FLEET_PROVIDER_NOT_CONNECTED,
        status: 409,
        title: "Provider not connected",
        hint: "Connect the provider in organization Apps & tools (/settings/apps), then ask again.",
        // Not dashboard-facing: a run's access and trigger tools read it.
        user_message: None,
    },
    Problem {
        code: error_code::FLEET_TRIGGER_EXISTS,
        status: 409,
        title: "Trigger already exists",
        hint: "The fleet already holds a trigger of this kind on this source. Remove it first, or keep it.",
        // Not dashboard-facing: a run's `trigger_add` tool reads it.
        user_message: None,
    },
    Problem {
        code: error_code::FLEET_TRIGGER_SECRET_NOT_FOUND,
        status: 404,
        title: "Trigger signing secret not in workspace",
        hint: "Store the webhook's signing secret in the workspace vault under the named key, then add the trigger again.",
        // Not dashboard-facing: a run's `trigger_add` tool reads it.
        user_message: None,
    },
    Problem {
        code: error_code::UPLOAD_STORAGE_UNAVAILABLE,
        status: 503,
        title: "Upload storage unavailable",
        hint: "File storage is not configured or could not be reached. Configure `[checkpoint.storage]` or retry once storage recovers.",
        user_message: Some(
            "File uploads aren't available right now. Check that storage is configured, or try again in a moment.",
        ),
    },
    Problem {
        code: error_code::FLEET_SYSTEM_WORKSPACE,
        status: 403,
        title: "System workspace cannot run fleets",
        hint: "No fleet runs in the system workspace. Create the fleet in a tenant workspace instead.",
        user_message: Some(
            "This workspace holds deployment keys only and cannot run fleets. Switch to another workspace to create a fleet.",
        ),
    },
    Problem {
        code: error_code::FLEET_REPOSITORY_CONFLICT,
        status: 409,
        title: "Repository conflict",
        hint: "Two checkout repositories on the same fleet share a folder basename. Remove one or choose repositories with distinct names.",
        user_message: Some(
            "Two selected repositories share the same folder name. Choose repositories with distinct names.",
        ),
    },
    Problem {
        code: error_code::FLEET_STEER_SELF,
        status: 409,
        title: "Fleet cannot steer itself",
        hint: "A fleet's steer goes to another fleet. Answer in this run, or pick another fleet's `fleet_id` from `fleet_activity`.",
        user_message: None,
    },
    Problem {
        code: error_code::MEM_AGENTSFLEET_NOT_FOUND,
        status: 404,
        title: "Fleet not found for memory op",
        hint: "The fleet_id does not exist or is not in this workspace. Verify both.",
        // Not dashboard-facing: the code serves the runner's memory push. The
        // operator surface answers it too, and the sentence an integrator
        // reads is the right one for both.
        user_message: None,
    },
    Problem {
        code: error_code::MEM_UNAVAILABLE,
        // 503, and it is the status that carries the degrade-gracefully
        // promise: the fleet keeps running on ephemeral workspace memory while
        // this surface is down, so a client backs off rather than failing.
        status: 503,
        title: "Saved memory unavailable",
        hint: "The memory backend is unreachable; the fleet falls back to ephemeral workspace memory. Check database connectivity and `[memory.hybrid]` settings.",
        user_message: None,
    },
    Problem {
        code: error_code::MEM_ENTRY_NOT_FOUND,
        status: 404,
        title: "Memory entry not found",
        hint: "No entry with that key exists for this fleet. List the fleet's memories to confirm the exact key.",
        // The one memory code a person meets: forgetting is an operator's
        // action taken from the dashboard, so the mistyped key needs a sentence
        // written for whoever typed it.
        user_message: Some(
            "That memory entry is already gone — the fleet isn't holding anything under that key.",
        ),
    },
];
