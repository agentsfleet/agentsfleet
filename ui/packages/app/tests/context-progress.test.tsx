import { afterEach, expect, it } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import { ContextProgressStatus } from "@/components/domain/usage/ContextProgressStatus";
import { CONTEXT_STATE } from "@/lib/context-progress";
import { FRAME_KIND } from "@/lib/api/turns-types";
import { applyLiveFrame, parseLiveFrame } from "@/lib/streaming/fleet-stream-frames";
import { markUnconfirmedActivity } from "@/lib/streaming/fleet-stream-context";
import { applyReplyDelta, applyReplyRecovery } from "@/lib/streaming/fleet-stream-reply-frames";
import { evt } from "./helpers/fleet-stream-fixtures";

afterEach(cleanup);
const start = {generation: 1, state: CONTEXT_STATE.summarizing};
const end = {generation: 1, state: CONTEXT_STATE.resuming};
function status(progress: unknown = start, turn = "e0") {
  const parsed = parseLiveFrame(JSON.stringify({kind: FRAME_KIND.CONTEXT_PROGRESS, turn_id: turn, ...Object(progress)}));
  if (!parsed) throw new Error("Expected JSON status frame");
  return parsed;
}

it.each([
  [CONTEXT_STATE.summarizing, "Compacting context · This can take a few minutes"],
  [CONTEXT_STATE.resuming, "Context compacted · Continuing…"],
  [CONTEXT_STATE.interrupted, "Context compaction interrupted."],
])("announces %s through an accessible live status", (state, label) => {
  render(<ContextProgressStatus value={{...start, state}} />);
  expect(screen.getByRole("status").textContent).toContain(label);
  expect(screen.getByRole("status").getAttribute("aria-live")).toBe("polite");
  expect(screen.getByText(label).getAttribute("data-chat-loading")).toBe(String(state === CONTEXT_STATE.summarizing));
});

it.each([null, {}, {...start, notes: "private summary"}, {...start, generation: 0}, {...start, state: "complete"}])(
  "withholds malformed or content-bearing status metadata (%#)", value => {
    const {container} = render(<ContextProgressStatus value={value} />);
    expect(container.textContent).toBe("");
  },
);

it("updates only the running fleet row with monotonic progress and ignores duplicate/older notices", () => {
  const before = [evt(), evt({id: "other"})];
  const started = applyLiveFrame(before, status());
  expect(started[0]?.contextProgress).toEqual(start);
  expect(started[1]).toBe(before[1]);
  expect(applyLiveFrame(started, status())).toBe(started);
  const completed = applyLiveFrame(started, status(end));
  expect(completed[0]?.contextProgress).toEqual(end);
  expect(applyLiveFrame(completed, status())).toBe(completed);
  const again = applyLiveFrame(completed, status({...start, generation: 2}));
  expect(again[0]?.contextProgress?.generation).toBe(2);
  expect(applyLiveFrame(again, status(end))).toBe(again);
});

it("withholds unknown, terminal and malformed fleet progress without creating history", () => {
  const before = [evt(), evt({id: "done", status: "processed"})];
  for (const frame of [status(start, "missing"), status(start, "done"), status({...start, generation: 0}), status({...start, state: "bad"})]) {
    expect(applyLiveFrame(before, frame)).toBe(before);
  }
  expect(applyLiveFrame([], status())).toEqual([]);
});

it("shows compaction after the runner has received a provisionally queued turn", () => {
  const waiting = markUnconfirmedActivity([evt({observedStart: "queued"})]);
  const [active] = applyLiveFrame(waiting, status());
  expect(active).toMatchObject({observedStart: "received", awaitingActivity: undefined, contextProgress: start});
  const queued = [evt({status: "queued"})];
  expect(applyLiveFrame(queued, status())).toBe(queued);
});

it("hides status on reply/gap/recovery while retaining its duplicate ordering frontier", () => {
  const started = applyLiveFrame([evt()], status(end));
  const hidden = markUnconfirmedActivity(started);
  expect(hidden[0]?.contextProgressHidden).toBe(true);
  expect(markUnconfirmedActivity(hidden)).toBe(hidden);
  expect(applyLiveFrame(hidden, status())).toBe(hidden);
  const next = applyLiveFrame(hidden, status({...start, generation: 2}));
  expect(next[0]?.contextProgressHidden).toBeUndefined();
  const reply = applyReplyDelta(next, "e0", {answer: "Visible answer", reasoning: "", thinking: false});
  expect(reply[0]).toMatchObject({reply: "Visible answer", contextProgressHidden: true});
  expect(applyReplyRecovery(reply, "e0", false)[0]?.contextProgress).toBeUndefined();
});
