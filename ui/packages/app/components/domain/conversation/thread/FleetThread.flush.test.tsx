import React, { Profiler } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { summary } from "@/tests/helpers/task-reads";

import type { FleetTurn } from "@/lib/streaming/fleet-stream-row";
import { OUTCOME } from "@/lib/turns/turn-summary";
import { AGENTSFLEET_TURN_STATUS } from "@/lib/streaming/fleet-stream-row";
import * as activity from "@/lib/turns/fleet-activity";
import * as messageRenderers from "../../activity/messages/fleetMessageRenderers";
import { __resetPendingSendsForTests } from "@/lib/streaming/pending-sends";
import { postSteer } from "@/lib/api/fleet-steer";

// The thread shell under a streamed reply, through the real runtime: every
// flush hands the thread a new turn array, and the counters below say who
// rendered because of it.
const shell = vi.hoisted(() => ({
  user: "user_flush",
  viewportRenders: 0,
  composerCommits: 0,
  adapters: [] as unknown[],
  stream: vi.fn(),
  listApprovals: vi.fn(),
  answerApproval: vi.fn(),
}));

vi.mock("next/navigation", () => ({
  useRouter: () => ({ refresh: vi.fn() }),
  usePathname: () => "/w/ws_flush/fleets/fleet_flush",
}));
vi.mock("@/lib/auth/client", () => ({
  useCurrentUser: () => ({ isLoaded: true, isSignedIn: true, userId: shell.user, emailAddress: null, hasImage: false }),
}));
vi.mock("@/lib/api/fleet-steer", () => ({ postSteer: vi.fn() }));
vi.mock("@/lib/actions/fleet-approvals", () => ({listApprovalsAction: shell.listApprovals, answerApprovalAction: shell.answerApproval}));
vi.mock("@/app/(dashboard)/w/[workspaceId]/fleets/actions", () => ({}));

// The runtime is handed its adapter once per thread render.
vi.mock("@assistant-ui/react", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@assistant-ui/react")>();
  return {
    ...actual,
    useExternalStoreRuntime: (adapter: Parameters<typeof actual.useExternalStoreRuntime>[0]) => {
      shell.adapters.push(adapter);
      return actual.useExternalStoreRuntime(adapter);
    },
  };
});

// The viewport is memoised; a memo with the same props gate in front of it
// counts exactly the renders that get through to it, one commit each.
vi.mock("@/components/domain/conversation/thread/FleetThreadViewport", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/components/domain/conversation/thread/FleetThreadViewport")>();
  const Counted = React.memo(function Counted(props: React.ComponentProps<typeof actual.FleetThreadViewport>) {
    React.useLayoutEffect(() => {
      shell.viewportRenders += 1;
    });
    return <actual.FleetThreadViewport {...props} />;
  });
  return { ...actual, FleetThreadViewport: Counted };
});

// A commit anywhere in the composer's subtree — its own subscriptions or its
// parent's render — reaches this profiler.
vi.mock("@/components/domain/conversation/composer/SteerComposer", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/components/domain/conversation/composer/SteerComposer")>();
  return {
    ...actual,
    SteerComposer: (props: React.ComponentProps<typeof actual.SteerComposer>) => (
      <Profiler id="composer" onRender={() => { shell.composerCommits += 1; }}>
        <actual.SteerComposer {...props} />
      </Profiler>
    ),
  };
});

vi.mock("@/components/domain/conversation/stream/useFleetTurnStream", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/components/domain/conversation/stream/useFleetTurnStream")>();
  return { ...actual, useFleetTurnStream: shell.stream };
});

import { FleetThread } from "./FleetThread";
import { CONNECTION_STATUS, convertTurn } from "../stream/useFleetTurnStream";
import { ANNOUNCEMENT_HOLD_MS, SETTLED_REPLY_STATUS, SPOKEN_REPLY_MAX_CHARS, spokenSummary } from "../../activity/replies/FleetReplyAnnouncements";

const FLUSHES = 100;
const TURN_ID = "evt_flush";
const STEER_ACTOR = `steer:${shell.user}`;
const FINAL_WORD = "done.";
const SENDER = "reviewer";
const AGAIN_ID = "evt_flush_again";

// Stable across flushes, as the registry's callbacks are.
const STABLE = {
  durableTasksSeq: 0,
  connectionStatus: CONNECTION_STATUS.LIVE,
  isRunning: false,
  appendOptimistic: vi.fn(),
  reconcileOptimistic: vi.fn(),
  discardOptimistic: vi.fn(),
  retryConnection: vi.fn(),
  convertTurn,
};

function turn(reply: string, status: FleetTurn["status"]): FleetTurn {
  return {
    id: TURN_ID,
    role: "user",
    actor: STEER_ACTOR,
    text: "Review the change",
    reply,
    outcome: OUTCOME.COMPLETED,
    failureLabel: null,
    failureDetail: null,
    createdAt: new Date(0),
    status,
  };
}

function thread(lists?: React.ReactNode) {
  return <FleetThread workspaceId="ws_flush" fleetId="fleet_flush" senderLabel={SENDER} initial={[]} viewer={shell.user} senderNames={[]} lists={lists} sources={{repositories: ["agentsfleet/agentsfleet"], access: "write"}} />;
}

function flush(view: ReturnType<typeof render>, turn: FleetTurn) {
  shell.stream.mockReturnValue({ ...STABLE, turns: [turn] });
  view.rerender(thread());
}

function streamedWords(count: number): string {
  return Array.from({ length: count }, (_, word) => `word${word}`).join(" ");
}

beforeEach(() => {
  __resetPendingSendsForTests();
  shell.viewportRenders = 0;
  shell.composerCommits = 0;
  shell.adapters.length = 0;
});

afterEach(cleanup);

it("uses the chat composer for the question and restores its draft after a refusal", async () => {
  const gate = {gate_id: "question", action_id: "ask", workspace_id: "ws_flush", fleet_id: "fleet_flush",
    status: "pending", gate_type: "question", proposed_action: "Which color should the sample notebooks be?",
    tool_name: "ask_user", action_name: "ask", blast_radius: ""};
  shell.stream.mockReturnValue({...STABLE, turns: [], workTurns: []});
  shell.listApprovals.mockResolvedValueOnce({ok: true, data: {items: [gate], next_cursor: null}})
    .mockResolvedValue({ok: true, data: {items: [], next_cursor: null}});
  shell.answerApproval.mockResolvedValueOnce({ok: false, status: 409, error: "Try again."}).mockResolvedValueOnce({ok: true, data: {
    kind: "resolved", data: {gate_id: gate.gate_id, action_id: gate.action_id, outcome: "answered", resolved_at: "2026-12-07T10:00:00Z", resolved_by: "you"},
  }});
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json({items: [], next_cursor: null})));
  try {
    render(<FleetThread workspaceId="ws_flush" fleetId="fleet_flush" senderLabel={SENDER}
      initial={[]} viewer={shell.user} senderNames={[]} approvals={{count: 1, href: "#fleet-approvals"}} />);
    const input = await screen.findByRole("textbox", {name: "Reply to the fleet’s question…"});
    expect(screen.getByRole("region", {name: "Question for you"}).textContent).toContain(gate.proposed_action);
    expect(screen.queryByLabelText("Reason (optional)")).toBeNull();
    fireEvent.change(input, {target: {value: "Blue"}});
    fireEvent.click(screen.getByRole("button", {name: "Send"}));
    await waitFor(() => expect(input).toHaveProperty("value", "Blue"));
    expect(await screen.findByRole("alert")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", {name: "Send"}));
    await waitFor(() => expect(screen.queryByRole("region", {name: "Question for you"})).toBeNull());
    expect(shell.answerApproval.mock.calls).toEqual([["ws_flush", "question", "Blue"], ["ws_flush", "question", "Blue"]]);
    expect(postSteer).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox", {name: /^Message your fleet/})).toHaveProperty("value", "");
  } finally {vi.unstubAllGlobals();}
});

it("retries an earlier failed request without spending a pending question or replacing its draft", async () => {
  const gate = {gate_id: "question", workspace_id: "ws_flush", fleet_id: "fleet_flush", status: "pending",
    gate_type: "question", proposed_action: "Keep the colon?", tool_name: "ask_user", action_name: "ask", blast_radius: ""};
  const failed = {...turn("Partial answer", AGENTSFLEET_TURN_STATUS.AGENT_ERROR), outcome: OUTCOME.FAILED,
    custom: {requestJson: JSON.stringify({message: "Review the change"})}};
  shell.stream.mockReturnValue({...STABLE, turns: [failed], workTurns: []});
  shell.listApprovals.mockResolvedValue({ok: true, data: {items: [gate], next_cursor: null}});
  vi.mocked(postSteer).mockResolvedValueOnce({ok: false, status: 409, error: "Run is unavailable."});
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json({items: [], next_cursor: null})));
  try {
    render(<FleetThread workspaceId="ws_flush" fleetId="fleet_flush" senderLabel={SENDER} initial={[]} viewer={shell.user}
      senderNames={[]} approvals={{count: 1, href: "#fleet-approvals"}} />);
    const input = await screen.findByRole("textbox", {name: "Reply to the fleet’s question…"});
    fireEvent.change(input, {target: {value: "Keep it"}});
    fireEvent.click(screen.getByRole("button", {name: "Try again"}));
    await waitFor(() => expect(postSteer).toHaveBeenCalledWith("ws_flush", "fleet_flush", "Review the change",
      expect.any(String), expect.any(AbortSignal)));
    expect(await screen.findByRole("list", {name: "Unsent messages"})).toBeTruthy();
    expect(shell.answerApproval).not.toHaveBeenCalled();
    expect(input).toHaveProperty("value", "Keep it");
    expect(screen.getByText("Partial answer")).toBeTruthy();
  } finally {vi.unstubAllGlobals();}
});

it("clears confirmed work and cancels its reads when the fleet stream revokes access", async () => {
  const pending = Promise.withResolvers<Response>();
  const network = vi.fn<typeof fetch>().mockResolvedValueOnce(Response.json({items: [summary()], next_cursor: null})).mockReturnValueOnce(pending.promise);
  vi.stubGlobal("fetch", network);
  try {
    const turns = [{...turn("Last confirmed answer", AGENTSFLEET_TURN_STATUS.PROCESSED), tools: [{name: "file_write", args: {path: "src/repair.ts"}, startedAtMs: 0, ms: 1, done: true, status: "succeeded" as const}]}];
    shell.stream.mockReturnValue({...STABLE, turns, workTurns: turns});
    const view = render(thread());
    const draft = screen.getByRole("textbox", {name: /^Message your fleet/});
    fireEvent.change(draft, {target: {value: "Keep the existing redirect checks."}});
    expect(await screen.findByText("PR #123 repair")).toBeTruthy();
    expect(screen.getByText("Last confirmed answer")).toBeTruthy();
    fireEvent.click(screen.getByRole("region", {name: "Sources"}).querySelector("summary")!);
    expect(screen.getByRole("link", {name: "Open agentsfleet/agentsfleet on GitHub"}).getAttribute("href")).toBe("https://github.com/agentsfleet/agentsfleet");
    expect(within(screen.getByRole("region", {name: "Changes"})).getByText("src/repair.ts")).toBeTruthy();
    const requestSignal = network.mock.calls[0]?.[1]?.signal;
    const detailSignal = network.mock.calls[1]?.[1]?.signal;
    expect(detailSignal?.aborted).toBe(false);
    expect(requestSignal?.aborted).toBe(false);
    shell.stream.mockReturnValue({...STABLE, connectionStatus: CONNECTION_STATUS.REVOKED, turns});
    view.rerender(thread());
    expect(screen.queryByRole("region", {name: "Current work"})).toBeNull();
    expect(screen.queryByText("PR #123 repair")).toBeNull();
    expect(screen.queryByRole("region", {name: "Sources"})).toBeNull();
    expect(screen.queryByRole("region", {name: "Changes"})).toBeNull();
    expect(screen.queryByText("agentsfleet/agentsfleet")).toBeNull();
    expect(requestSignal?.aborted).toBe(true);
    expect(detailSignal?.aborted).toBe(true);
    expect(network).toHaveBeenCalledTimes(2);
    expect(draft).toHaveProperty("value", "Keep the existing redirect checks.");
  } finally {vi.unstubAllGlobals();}
});

it("shows the fleet's lists beside its current work, and its approved repositories as sources", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json({items: [], next_cursor: null})));
  try {
    shell.stream.mockReturnValue({...STABLE, turns: []});
    render(thread(<p>Wakes on, Can access, Remembers</p>));
    const summary = screen.getByRole("complementary", {name: "Summary"});
    await waitFor(() => expect(screen.getByRole("region", {name: "Current work"})).toBeTruthy());
    expect(summary.textContent).toContain("Wakes on, Can access, Remembers");
    expect(screen.getByRole("region", {name: "Sources"}).textContent).toContain("agentsfleet/agentsfleet");
  } finally {vi.unstubAllGlobals();}
});

it("does not decode runtime bodies as receipts and tolerates a recorded turn with no payload", () => {
  const decode = vi.spyOn(activity, "readFleetActivity");
  try {
    shell.stream.mockReturnValue({...STABLE, turns: [turn("Streaming", AGENTSFLEET_TURN_STATUS.RECEIVED)]});
    const view = render(thread());
    expect(decode).not.toHaveBeenCalled();
    flush(view, {...turn("", AGENTSFLEET_TURN_STATUS.RECORDED), role: "system"});
    expect(screen.getByRole("log")).toBeTruthy();
  } finally {decode.mockRestore();}
});

it("does not rerun message renderers when surrounding thread controls change", () => {
  const paint = vi.spyOn(messageRenderers, "renderFleetMessage");
  try {
    const first = turn("First answer", AGENTSFLEET_TURN_STATUS.PROCESSED);
    shell.stream.mockReturnValue({...STABLE, turns: [first]});
    const view = render(<FleetThread workspaceId="ws_flush" fleetId="fleet_flush" senderLabel={SENDER} initial={[]} viewer={shell.user} senderNames={[]} modelLabel="First model" />);
    paint.mockClear();
    view.rerender(<FleetThread workspaceId="ws_flush" fleetId="fleet_flush" senderLabel={SENDER} initial={[]} viewer={shell.user} senderNames={[]} modelLabel="Second model" />);
    expect(screen.getByText("First answer")).toBeTruthy();
    expect(paint).not.toHaveBeenCalled();
  } finally {paint.mockRestore();}
});

describe("a streamed reply and the thread around it", () => {
  it("test_flush_leaves_the_shell_alone: 100 text flushes render neither the viewport nor the composer", () => {
    shell.stream.mockReturnValue({ ...STABLE, turns: [turn("", AGENTSFLEET_TURN_STATUS.RECEIVED)] });
    const view = render(thread());
    expect(shell.viewportRenders).toBeGreaterThan(0);
    expect(shell.composerCommits).toBeGreaterThan(0);
    shell.viewportRenders = 0;
    shell.composerCommits = 0;

    for (let count = 1; count <= FLUSHES; count += 1) {
      flush(view, turn(streamedWords(count), AGENTSFLEET_TURN_STATUS.RECEIVED));
    }

    expect(screen.getByText(new RegExp(`word${FLUSHES - 1}$`))).toBeTruthy();
    expect(shell.viewportRenders).toBe(0);
    expect(shell.composerCommits).toBe(0);
  });

  it("keeps the viewport, composer and settled answers steady while twenty fleet replies stream", async () => {
    const send = vi.mocked(postSteer);
    send.mockClear();
    send.mockImplementation(async () => ({ok: true, data: {status: "accepted",
      turn_id: `fleet-turn-${send.mock.calls.length}`, replayed: false, disposition: "started", folded_into_turn_id: null}}));
    const settled: FleetTurn[] = [];
    shell.stream.mockReturnValue({...STABLE, turns: settled});
    const mounted = render(thread());
    const show = (turns: readonly FleetTurn[]) => {
      shell.stream.mockReturnValue({...STABLE, turns});
      mounted.rerender(thread());
    };

    for (let count = 1; count <= 20; count += 1) {
      const text = `Fleet request ${count}`;
      const composer = screen.getByRole("textbox", {name: /^Message your fleet/});
      fireEvent.change(composer, {target: {value: text}});
      await act(async () => {fireEvent.click(screen.getByRole("button", {name: "Send"}));});
      expect(send.mock.calls.at(-1)?.[2]).toBe(text);

      const running = {...turn("", AGENTSFLEET_TURN_STATUS.RECEIVED),
        id: `fleet-turn-${count}`, text, createdAt: new Date(count)};
      show([...settled, running]);
      const beforeFlush = {viewport: shell.viewportRenders, composer: shell.composerCommits};
      for (const suffix of ["first", "final"]) {
        const reply = `Fleet reply ${count} ${suffix}`;
        show([...settled, {...running, reply}]);
        expect(screen.getByText(reply)).toBeTruthy();
      }
      expect(shell.viewportRenders).toBe(beforeFlush.viewport);
      expect(shell.composerCommits).toBe(beforeFlush.composer);
      settled.push({...running, reply: `Fleet reply ${count} final`, status: AGENTSFLEET_TURN_STATUS.PROCESSED});
      show([...settled]);
    }

    expect(send).toHaveBeenCalledTimes(20);
    expect(screen.getAllByText(/^Fleet reply \d+ final$/)).toHaveLength(20);
    send.mockReset();
  });

  it("test_backfill_walk_notifies_once: the transcript announces a settled reply once, and never while it streams", () => {
    shell.stream.mockReturnValue({ ...STABLE, turns: [turn("", AGENTSFLEET_TURN_STATUS.RECEIVED)] });
    const view = render(thread());
    const status = screen.getByTestId(SETTLED_REPLY_STATUS);
    // Every distinct text the polite status held, read after each flush.
    const announced: string[] = [];
    const listen = () => {
      const text = status.textContent ?? "";
      if (text !== announced.at(-1)) announced.push(text);
    };
    listen();

    // The log is not a live region, so the growing answer is never read out.
    expect(screen.getByRole("log").getAttribute("aria-live")).toBe("off");
    for (let count = 1; count <= FLUSHES; count += 1) {
      flush(view, turn(streamedWords(count), AGENTSFLEET_TURN_STATUS.RECEIVED));
      listen();
    }
    const answer = `${streamedWords(FLUSHES)} ${FINAL_WORD}`;
    flush(view, turn(answer, AGENTSFLEET_TURN_STATUS.PROCESSED));
    listen();
    // A settled reply whose text is corrected afterwards is not read out again.
    flush(view, turn(`${answer} ${FINAL_WORD}`, AGENTSFLEET_TURN_STATUS.PROCESSED));
    listen();

    // Read as a bounded summary: the row holds the whole answer.
    expect(announced).toEqual(["", `${SENDER}: ${spokenSummary(answer)}`]);
    expect(spokenSummary(answer).length).toBeLessThanOrEqual(SPOKEN_REPLY_MAX_CHARS + 1);
  });

  it("announces a second reply that settles with the same words as the first", () => {
    const again = (status: FleetTurn["status"]): FleetTurn => ({ ...turn(FINAL_WORD, status), id: AGAIN_ID });
    const first = turn(FINAL_WORD, AGENTSFLEET_TURN_STATUS.PROCESSED);
    shell.stream.mockReturnValue({ ...STABLE, turns: [turn(FINAL_WORD, AGENTSFLEET_TURN_STATUS.RECEIVED)] });
    const view = render(thread());
    flush(view, first);
    const status = screen.getByTestId(SETTLED_REPLY_STATUS);
    const firstWords = status.firstElementChild;
    expect(firstWords?.textContent).toBe(`${SENDER}: ${FINAL_WORD}`);

    shell.stream.mockReturnValue({ ...STABLE, turns: [first, again(AGENTSFLEET_TURN_STATUS.RECEIVED)] });
    view.rerender(thread());
    shell.stream.mockReturnValue({ ...STABLE, turns: [first, again(AGENTSFLEET_TURN_STATUS.PROCESSED)] });
    view.rerender(thread());
    // The same words in a new text node: a screen reader hears them again.
    expect(status.firstElementChild?.textContent).toBe(`${SENDER}: ${FINAL_WORD}`);
    expect(status.firstElementChild).not.toBe(firstWords);
  });

  it("clears the status once the announcement has had time to be read", () => {
    vi.useFakeTimers();
    shell.stream.mockReturnValue({ ...STABLE, turns: [turn(FINAL_WORD, AGENTSFLEET_TURN_STATUS.RECEIVED)] });
    const view = render(thread());
    flush(view, turn(FINAL_WORD, AGENTSFLEET_TURN_STATUS.PROCESSED));
    const status = screen.getByTestId(SETTLED_REPLY_STATUS);
    expect(status.textContent).toBe(`${SENDER}: ${FINAL_WORD}`);
    act(() => {
      vi.advanceTimersByTime(ANNOUNCEMENT_HOLD_MS);
    });
    expect(status.textContent).toBe("");
  });

  it("keeps the runtime's adapter across a render that changed no message", () => {
    const turns = [turn(FINAL_WORD, AGENTSFLEET_TURN_STATUS.PROCESSED)];
    shell.stream.mockReturnValue({ ...STABLE, turns });
    const view = render(thread());
    shell.stream.mockReturnValue({ ...STABLE, connectionStatus: CONNECTION_STATUS.RECONNECTING, turns });
    view.rerender(thread());
    expect(shell.adapters.length).toBeGreaterThan(1);
    expect(new Set(shell.adapters).size).toBe(1);
  });

  it("does not announce a reply that was already settled when the transcript opened", () => {
    shell.stream.mockReturnValue({ ...STABLE, turns: [turn(FINAL_WORD, AGENTSFLEET_TURN_STATUS.PROCESSED)] });
    render(thread());
    expect(screen.getByTestId(SETTLED_REPLY_STATUS).textContent).toBe("");
  });
});
