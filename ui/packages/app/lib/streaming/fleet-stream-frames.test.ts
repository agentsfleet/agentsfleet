import { describe, expect, it } from "vitest";
import { type TurnRow, type LiveFrame } from "@/lib/api/turns";
import { HistoryPage } from "@/lib/api/turn-history-schema";
import { HEADLINE, OUTCOME, THREAD_STATUS } from "@/lib/turns/turn-summary";
import { maxServerCreatedAt, mergeBackfill } from "./fleet-stream-frames";
import { AGENTSFLEET_TURN_STATUS, FOLDED_OUTCOME, type FleetTurn } from "./fleet-stream-row";
import { MS_PER_SECOND, evt, row } from "@/tests/helpers/fleet-stream-fixtures";

// The merge and the watermark: how a page of durable rows folds into the
// timeline. The live reducers are `fleet-stream-frames.live.test.ts` and
// `fleet-stream-frames.tools.test.ts`.

describe("mergeBackfill", () => {
  it("restores a saved effort notice once, including after a stream gap", () => {
    const saved = row({effort_fallback: {requested: "medium", default_level: "high"}});
    const read = () => HistoryPage.parse({items: [saved], next_cursor: null}).items;
    const initial = mergeBackfill([], read());
    const notice = "Medium is unavailable. Used model default (High).";
    expect(initial[0]).toMatchObject({reply: saved.response_text, effortNotice: notice});
    expect(mergeBackfill(initial, read())).toBe(initial);
    const missing = mergeBackfill([], [row()]);
    expect(missing[0]?.effortNotice).toBeUndefined();
    expect(mergeBackfill(missing, read())[0]?.effortNotice).toBe(notice);
  });

  it("keeps local uploads until a durable row supplies its own list", () => {
    const uploads = [{id: "local:0", name: "memo.pdf", media_type: "application/pdf", size_bytes: 4}];
    const [firstUpload] = uploads;
    const [initial] = mergeBackfill([], [row({turn_id: "r", status: "received"})]);
    if (!firstUpload || !initial) throw new Error("Expected initial turn and upload");
    const local = {...initial, uploads};
    const saved = {...row({turn_id: "r", status: "received"}), uploads: [{...firstUpload, id: "saved"}]};
    const [running] = mergeBackfill([local], [saved]);
    if (!running) throw new Error("Expected running turn");
    expect(running.uploads).toEqual(saved.uploads);
    expect(mergeBackfill([running], [saved])[0]).toBe(running);
    const [settled] = mergeBackfill([running], [row({turn_id: "r", status: "processed"})]);
    if (!settled) throw new Error("Expected settled turn");
    expect(settled.uploads).toEqual(saved.uploads);
    const empty = {...saved, status: "processed", uploads: []};
    expect(mergeBackfill([settled], [empty])[0]?.uploads).toEqual([]);
  });
  // A waiting row never moves back. A server page read before the
  // runner took the message still says `queued`; the live tab has since seen
  // `turn_received`, and that frame is spent, so a regression here would hold
  // the row at "On it" until the turn completes.
  it("should keep a received row running when a server page restates it as queued", () => {
    const live = evt({ id: "e1", status: AGENTSFLEET_TURN_STATUS.RECEIVED, text: "check the tests" });
    const merged = mergeBackfill([live], [
      row({ turn_id: "e1", status: THREAD_STATUS.QUEUED, response_text: null }),
    ]);

    expect(merged).toHaveLength(1);
    expect(merged[0]?.status).toBe(AGENTSFLEET_TURN_STATUS.RECEIVED);
    expect(merged[0]).toBe(live);
  });

  // The received frame fell in a gap, so the page is the only word that the
  // message's own run began after the run it was labelled folded into ended.
  it("should start a send labelled folded when a server page says its run began", () => {
    const live = evt({ id: "e1", status: AGENTSFLEET_TURN_STATUS.FOLDED, outcome: FOLDED_OUTCOME, text: "and also this" });
    const merged = mergeBackfill([live], [
      row({ turn_id: "e1", status: AGENTSFLEET_TURN_STATUS.RECEIVED, response_text: null }),
    ]);

    expect(merged).toHaveLength(1);
    expect(merged[0]).toMatchObject({ text: "and also this", status: AGENTSFLEET_TURN_STATUS.RECEIVED });
    expect(merged[0]?.outcome).not.toBe(FOLDED_OUTCOME);
  });

  it("dedupes by id and sorts the union oldest-first", () => {
    const prev = [evt({ id: "e2", createdAt: new Date(2000) })];
    const merged = mergeBackfill(prev, [
      row({ turn_id: "e1", created_at: new Date(MS_PER_SECOND).toISOString(), response_text: "a" }),
      row({ turn_id: "e2", created_at: "1970-01-01T00:00:02Z" }),
    ]);
    expect(merged.map((e) => e.id)).toEqual(["e1", "e2"]);
  });

  it("test_backfill_keeps_unchanged_identity", () => {
    const failed = row({ turn_id: "e2", status: AGENTSFLEET_TURN_STATUS.AGENT_ERROR, created_at: new Date(2 * MS_PER_SECOND).toISOString(), failure_label: "timeout" });
    const page = [
      row({ turn_id: "e1", status: "processed", created_at: new Date(MS_PER_SECOND).toISOString(), request_json: JSON.stringify({ message: "hi" }) }),
      failed,
    ];
    const once = mergeBackfill([], page);
    const twice = mergeBackfill(once, page);
    // The same page again: the same array, and every row the same object.
    expect(twice).toBe(once);
    // A page that moves one row replaces that row and keeps the other.
    const moved = mergeBackfill(once, [{ ...failed, failure_label: "cancelled" }]);
    expect(moved).not.toBe(once);
    expect(moved[0]).toBe(once[0]);
    expect(moved[1]?.failureLabel).toBe("cancelled");
  });

  it("keeps multiple pending submissions after settled rows in submission order", () => {
    const merged = mergeBackfill(
      [
        evt({ id: "pending-1", status: "received", clientTimestamp: true, createdAt: new Date(MS_PER_SECOND) }),
        evt({ id: "settled", status: "processed", createdAt: new Date(2 * MS_PER_SECOND) }),
        evt({ id: "pending-2", status: "optimistic", clientTimestamp: true, createdAt: new Date(0) }),
      ],
      [row({ turn_id: "server", status: "processed", created_at: new Date(3 * MS_PER_SECOND).toISOString() })],
    );

    expect(merged.map((turn) => turn.id)).toEqual([
      "settled", "server", "pending-1", "pending-2",
    ]);
  });

  it("keeps the live bodies when a terminal list row reconciles over them", () => {
    // The regression: a reconnect backfills, the durable row wins on status --
    // and used to win on TEXT too, on the premise that it "carries the full
    // final text". It does not. `afd_turns` history/statement/mod.rs asserts the
    // listing select omits `response_text`, and it omits `request_json` with
    // it, so taking the row wholesale blanked a message already on screen.
    const live = evt({
      id: "e1",
      status: "received",
      text: "redeploy staging",
      reply: "done, staging is up",
    });
    const [merged] = mergeBackfill([live], [
      row({ turn_id: "e1", status: "processed", response_text: null }),
    ]);

    expect(merged?.text).toBe("redeploy staging");
    expect(merged?.reply).toBe("done, staging is up");
    // The row is still authoritative for what it DOES carry.
    expect(merged?.status).toBe("processed");
  });

  it("maps a null response_text with request context and a readable failure outcome", () => {
    const [first] = mergeBackfill([], [row({
      response_text: null,
      request_json: "{\"a\":1}",
      failure_label: "startup_posture",
    })]);
    expect(first?.text).toBe("");
    expect(first?.custom?.requestJson).toBe("{\"a\":1}");
    expect(first?.outcome).toBe("Failed a startup safety check");
  });

  // `mergeBackfill` takes `TurnRow[]`, and a list row carries no bodies — the
  // read split exists precisely so a page of them stays off oversized-attribute
  // storage. The factory above over-supplies both, so this is the only case
  // that reaches the payload fallback with the shape production delivers.
  it("a list row carrying no bodies reconstructs against an empty payload", () => {
    const { request_json: _request, response_text: _response, ...listRow } = row({ turn_id: "e9" });
    const [first] = mergeBackfill([], [listRow as TurnRow]);
    expect(first?.id).toBe("e9");
    expect(first?.custom?.requestJson).toBe("{}");
  });

  it("replaces a partial live row with a terminal backfill row of the same id", () => {
    // A turn that straddled an outage: live chunks accumulated a partial
    // text, the durable row carries the full final text + terminal status.
    const prev = [evt({ id: "e1", reply: "partial chu", status: "received" })];
    const merged = mergeBackfill(prev, [
      row({ turn_id: "e1", status: "processed", response_text: "the full final text" }),
    ]);
    expect(merged).toHaveLength(1);
    expect(merged[0]?.reply).toBe("the full final text");
    expect(merged[0]?.status).toBe("processed");
  });

  it("retains live tool evidence when a terminal row is reconciled", () => {
    const tools = [{ name: "inspect", startedAtMs: 1_000, ms: 12, done: true }];
    const prev = [evt({ id: "e1", status: "received", tools })];
    const merged = mergeBackfill(prev, [
      row({ turn_id: "e1", status: "processed", response_text: "done" }),
    ]);
    expect(merged[0]?.tools).toEqual(tools);
  });

  it("recovers the operator's own submitted text from the durable row", () => {
    // The reply field belongs to the fleet. An operator's message lives in the
    // stored request payload, so reading the reply field renders their own
    // message blank the moment the page reloads.
    const [first] = mergeBackfill(
      [],
      [
        row({
          actor: "steer:user_3gkbgxjnujsxbdxttcwcslpc87k",
          event_type: "chat",
          request_json: '{"message":"are you alive"}',
          response_text: null,
        }),
      ],
    );
    expect(first?.role).toBe("user");
    expect(first?.text).toBe("are you alive");
  });

  it("gives an integration turn a headline instead of an empty body", () => {
    const [first] = mergeBackfill(
      [],
      [
        row({
          actor: "github-app",
          event_type: "webhook",
          request_json: JSON.stringify({ repo: "owner/repo", number: 12, action: "opened" }),
          response_text: null,
        }),
      ],
    );
    expect(first?.role).toBe("system");
    expect(first?.text).toBe("opened · owner/repo#12");
  });

  it("keeps the live accumulation when the backfill row is still in progress", () => {
    // The live chunk stream is newer than the list snapshot for a running
    // turn — a "received" backfill row must not clobber it.
    const prev = [evt({ id: "e1", reply: "live chunks so far", status: "received" })];
    const merged = mergeBackfill(prev, [
      row({ turn_id: "e1", status: "received", response_text: "stale snapshot" }),
    ]);
    expect(merged).toHaveLength(1);
    expect(merged[0]?.reply).toBe("live chunks so far");
  });

  it("test_backfill_keeps_reasoning_span", () => {
    // A streamed reply that read "Thought · 8.5s" must still read so after a
    // reconnect reconciles it: the durable row carries no span, so the live
    // stamps are kept, and a span still open closes once at the merge.
    const REASONING_STARTED_AT = 1_000;
    const REASONING_ENDED_AT = 9_500;
    const MERGED_AT = 12_000;
    const open = evt({ id: "e1", status: "received", reasoning: "weighing it", reasoningStartedAtMs: REASONING_STARTED_AT });
    const [closed] = mergeBackfill([open], [row({ turn_id: "e1", status: "processed" })], MERGED_AT);
    expect(closed?.reasoning).toBe("weighing it");
    expect(closed?.reasoningStartedAtMs).toBe(REASONING_STARTED_AT);
    expect(closed?.reasoningEndedAtMs).toBe(MERGED_AT);

    const ended = evt({ id: "e2", status: "received", reasoning: "done weighing", reasoningStartedAtMs: REASONING_STARTED_AT, reasoningEndedAtMs: REASONING_ENDED_AT });
    const [kept] = mergeBackfill([ended], [row({ turn_id: "e2", status: "processed" })], MERGED_AT);
    expect(kept?.reasoningEndedAtMs).toBe(REASONING_ENDED_AT);

    // A span never opened stays unopened: an answer-only turn gets no chip.
    const plain = evt({ id: "e3", status: "received", reply: "just the answer" });
    const [unopened] = mergeBackfill([plain], [row({ turn_id: "e3", status: "processed" })], MERGED_AT);
    expect(unopened?.reasoningStartedAtMs).toBeUndefined();
    expect(unopened?.reasoningEndedAtMs).toBeUndefined();
  });
});

describe("maxServerCreatedAt", () => {
  it("folds the newest created_at into the watermark and ignores non-numeric values", () => {
    expect(maxServerCreatedAt(null, [])).toBeNull();
    expect(
      maxServerCreatedAt(null, [row({ created_at: "1970-01-01T00:00:05Z" }), row({ created_at: "1970-01-01T00:00:03Z" })]),
    ).toBe(5_000);
    expect(maxServerCreatedAt(7_000, [row({ created_at: "1970-01-01T00:00:05Z" })])).toBe(7_000);
    expect(
      maxServerCreatedAt(null, [row({ created_at: "bogus" })]),
    ).toBeNull();
  });
});
