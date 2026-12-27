import React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { TooltipProvider } from "@agentsfleet/design-system";
import { WorkApprovals } from "@/components/domain/conversation/summary/WorkContextSections";
import { type TurnDetail, type LiveFrame } from "@/lib/api/turns";
import { FRAME_KIND } from "@/lib/api/turns-types";
import type { FleetRunSummary } from "@/lib/turns/run-summary";
import { __resetRegistryForTests, reconcileServerRows, streamWrapper as StreamOwner } from "@/tests/helpers/fleet-streams";
import { FakeEventSource } from "@/tests/helpers/fake-event-source";
import { METRICS_UNAVAILABLE } from "./console-copy";

const { refreshMock } = vi.hoisted(() => ({
  refreshMock: vi.fn(),
}));

vi.mock("next/navigation", () => ({
  useRouter: () => ({ refresh: refreshMock }),
}));
// The thread is a sibling view over the same stream and plays no part in the
// strip; the strip's own subscription is what these tests drive.
vi.mock("@/components/domain/conversation/thread/FleetThreadDynamic", async () => {
  const {WorkApprovals} = await import("@/components/domain/conversation/summary/WorkContextSections");
  return {default: ({approvals}: {approvals?: {count: number; href: string}}) => <WorkApprovals approvals={approvals} />};
});

import { ChatView } from "./ChatView";
import { useFleetRunSummary } from "@/components/domain/conversation/chrome/useFleetRunSummary";
import FleetStatusLine from "./FleetStatusLine";

const STATUS_ACTIVE = "active";
const STATUS_INSTALLING = "installing";
const STATUS_ARCHIVED = "archived";
const WORKSPACE_ID = "ws_1";
const FLEET_ID = "agt_1";
const APPROVALS_HREF = "/w/ws_1/fleets/agt_1#fleet-approvals";
const SEED_AT = 1_700_000_000_000;
const INITIAL_TOKENS = 1500;
const COMPLETED_TOKENS = 1200;
const RERENDERED_TOKENS = 900;

function turn(over: Partial<TurnDetail> = {}): TurnDetail {
  return {
    turn_id: "evt_seed",
    fleet_id: FLEET_ID,
    workspace_id: WORKSPACE_ID,
    actor: "cron:*",
    event_type: "cron",
    status: "processed",
    request_json: "{}",
    response_text: "done",
    tool_calls: null,
    tokens: INITIAL_TOKENS,
    wall_ms: 12_000,
    failure_label: null,
    failure_detail: null,
    resumes_turn_id: null,
    cost_nanos: "40000000",
    created_at: new Date(SEED_AT).toISOString(),
    updated_at: new Date(SEED_AT).toISOString(),
    ...over,
  };
}

function summary(over: Partial<FleetRunSummary> = {}): FleetRunSummary {
  return {
    status: STATUS_ACTIVE,
    latest: {
      status: "processed",
      failure_label: null,
      failure_detail: null,
      created_at: new Date(SEED_AT).toISOString(),
      tokens: INITIAL_TOKENS,
      wall_ms: 12_000,
      cost_nanos: "40000000",
    },
    latestAvailable: true,
    pendingApprovals: 0,
    ...over,
  };
}

/** The daemon's closing bracket: the whole row plus the two fleet facts. */
function completion(over: Partial<Extract<LiveFrame, { kind: "turn_complete" }>> = {}): LiveFrame {
  return {
    kind: FRAME_KIND.TURN_COMPLETE,
    ...turn({ turn_id: "evt_live", tokens: COMPLETED_TOKENS, created_at: new Date(SEED_AT + 60_000).toISOString() }),
    fleet_status: STATUS_ACTIVE,
    pending_approvals: 0,
    ...over,
  };
}

// The provider stands in for a real ancestor rather than decorating the test:
// the status line reads its latest outcome as a relative `Time`, and a relative
// `Time` renders a tooltip. `app/(dashboard)/layout.tsx` mounts the app's one
// `TooltipProvider` above every page in the segment, and `layout.test.tsx`
// asserts both halves of that contract — one provider, and a relative `Time`
// that THROWS without it. Rendering `ChatView` on its own steps outside the
// layout, so the ancestor has to be supplied here; the alternative, making
// `Time` provide its own, would give each cell a private delay and break the
// coordination the single provider exists for.
function view(initialSummary: FleetRunSummary, initial: TurnDetail[] = [turn()], Content = SummaryProbe) {
  return React.createElement(
    StreamOwner,
    null,
    React.createElement(TooltipProvider, null, React.createElement(Content, {
      workspaceId: WORKSPACE_ID,
      fleetId: FLEET_ID,
      senderLabel: "Agent Finch",
      initial,
      initialSummary,
      approvalsHref: APPROVALS_HREF,
      viewer: null,
      senderNames: [],
    })),
  );
}

function emit(frame: LiveFrame) {
  act(() => {
    FakeEventSource.instances[0]!.emit(frame);
  });
}

// Nothing the strip does may reach the network: the one connection is the
// fake EventSource, and any fetch — a Server Action, a proxy read — is a
// regression of the round-trip discipline this surface is graded on.
const fetchSpy = vi.fn(() => Promise.reject(new Error("no read is allowed here")));

beforeEach(() => {
  refreshMock.mockReset();
  fetchSpy.mockClear();
  vi.stubGlobal("fetch", fetchSpy);
  FakeEventSource.install();
  __resetRegistryForTests();
});
afterEach(() => {
  cleanup();
  __resetRegistryForTests();
  FakeEventSource.uninstall();
  vi.unstubAllGlobals();
});

describe("useFleetRunSummary — facts from the shared stream", () => {
  it("reads the new run figures when the completion frame arrives, with no read", async () => {
    render(view(summary()));
    expect(screen.getByText("1500")).toBeTruthy();

    emit({
      kind: FRAME_KIND.TURN_RECEIVED,
      turn_id: "evt_live",
      actor: "cron:*",
      event_type: "cron",
      created_at: new Date(SEED_AT + 60_000).toISOString(),
    });
    emit(completion({ pending_approvals: 1 }));

    expect(await screen.findByText("1200")).toBeTruthy();
    expect(screen.getByRole("link", { name: "Open fleet with 1 pending approval" })).toBeTruthy();
    // Same status as the server rendered: the server tree is left alone.
    expect(refreshMock).not.toHaveBeenCalled();
    // One connection, and nothing else on the wire — no Server Action, no fetch.
    expect(FakeEventSource.instances).toHaveLength(1);
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("a revisit whose cached status the server has overtaken does not refresh", async () => {
    const first = render(view(summary({status: STATUS_INSTALLING})));
    emit({kind: FRAME_KIND.TURN_RECEIVED, turn_id: "evt_live", actor: "cron:*"});
    emit(completion({fleet_status: STATUS_ACTIVE}));
    expect(await screen.findByText(STATUS_ACTIVE)).toBeTruthy();
    expect(refreshMock).toHaveBeenCalledOnce();
    first.unmount(); refreshMock.mockReset();
    render(view(summary({status: STATUS_ARCHIVED})));
    await act(async () => {});
    expect(screen.getByText("Archived")).toBeTruthy();
    expect(refreshMock).not.toHaveBeenCalled();
  });

  it("a gate frame moves the pending count and touches nothing else", async () => {
    render(view(summary()));
    expect(screen.queryByRole("link", { name: /approval/i })).toBeNull();

    emit({ kind: FRAME_KIND.GATE_OPENED, gate_id: "g1", turn_id: "evt_seed", pending_approvals: 2 });
    expect(await screen.findByRole("link", { name: "Open fleet with 2 pending approvals" })).toBeTruthy();
    expect(screen.getByText("1500")).toBeTruthy();

    emit({
      kind: FRAME_KIND.GATE_RESOLVED,
      gate_id: "g1",
      turn_id: "evt_seed",
      status: "approved",
      resolved_by: "human:x",
      pending_approvals: 0,
    });
    await act(async () => {});
    expect(screen.queryByRole("link", { name: /approval/i })).toBeNull();
    expect(refreshMock).not.toHaveBeenCalled();
  });

  it("only a status change refreshes the server-rendered controls, once", async () => {
    render(view(summary()));

    emit({ kind: FRAME_KIND.TURN_RECEIVED, turn_id: "evt_live", actor: "cron:*" });
    emit(completion({ fleet_status: STATUS_ARCHIVED }));

    // The header's lifecycle controls render from the fleet status on the
    // server, so a run that archived the fleet re-runs that tree exactly once;
    // the strip itself shows the daemon's word at once.
    expect(await screen.findByText("Archived")).toBeTruthy();
    expect(refreshMock).toHaveBeenCalledTimes(1);

    // A second completion with the same status is not a second refresh.
    emit(completion({ turn_id: "evt_next", fleet_status: STATUS_ARCHIVED }));
    await act(async () => {});
    expect(refreshMock).toHaveBeenCalledTimes(1);
  });

  it("a server render resets the facts to its own — a kill from the header is not shadowed by an older frame", async () => {
    const { rerender } = render(view(summary()));
    emit({ kind: FRAME_KIND.TURN_RECEIVED, turn_id: "evt_live", actor: "cron:*" });
    emit(completion());
    expect(await screen.findByText("1200")).toBeTruthy();

    // Fleet actions refreshed the page: the server says archived, and the
    // figures it rendered are newer than the frame's.
    rerender(view(summary({ status: "archived", latest: { ...summary().latest!, tokens: RERENDERED_TOKENS } })));
    await act(async () => {});
    expect(screen.getByText("Archived")).toBeTruthy();
    // No refresh: the server tree is what just rendered.
    expect(refreshMock).not.toHaveBeenCalled();
  });

  it("clears the unavailable notice when the stream delivers a row", async () => {
    render(view(summary({ latest: null, latestAvailable: false }), [], ChatView));
    expect(screen.getByText(METRICS_UNAVAILABLE)).toBeTruthy();

    emit({ kind: FRAME_KIND.TURN_RECEIVED, turn_id: "evt_live", actor: "cron:*" });
    emit(completion());
    await waitFor(() => expect(screen.queryByText(METRICS_UNAVAILABLE)).toBeNull());
  });

  it("reconciles the latest run on a reconnect backfill", async () => {
    render(view(summary()));
    act(() => {
      reconcileServerRows(FLEET_ID, [turn({ turn_id: "evt_missed", tokens: COMPLETED_TOKENS, created_at: new Date(SEED_AT + 1).toISOString() })]);
    });
    expect(await screen.findByText("1200")).toBeTruthy();
  });

  it("an operator's message still in flight is not the fleet's latest run", async () => {
    render(view(summary()));
    // The registry's own optimistic row: the composer's vocabulary, never a
    // server status — the strip keeps showing the newest server row.
    const { appendOptimistic } = await import("@/tests/helpers/fleet-streams");
    act(() => {
      appendOptimistic(FLEET_ID, "deploy it", "steer:me");
    });
    await act(async () => {});
    expect(screen.getByText("1500")).toBeTruthy();
  });
});

function SummaryProbe(props: Parameters<typeof ChatView>[0]) {
  const result = useFleetRunSummary(props.workspaceId, props.fleetId, props.initial, props.initialSummary);
  return <>
    {result.latestAvailable ? <>
      <span>{result.status === STATUS_ARCHIVED ? "Archived" : result.status}</span>
      <span>{result.latest?.tokens}</span>
    </> : <FleetStatusLine status={result.status} />}
    <WorkApprovals approvals={{count: result.pendingApprovals, href: props.approvalsHref}} />
  </>;
}

it("names the chat with a level-2 heading ahead of the thread, active or archived", () => {
  // The page's h1 is the fleet's name and a reply's tool activity is an h3:
  // without this heading the outline skips a level (axe `heading-order`).
  for (const status of [STATUS_ACTIVE, STATUS_ARCHIVED]) {
    const {container, unmount} = render(view(summary({status}), [turn()], ChatView));
    const heading = screen.getByRole("heading", {level: 2, name: "Conversation"});
    expect(container.querySelector("h2, h3")).toBe(heading);
    unmount();
  }
});

it("keeps ordinary chat free of the metrics strip and reveals approvals when attention is needed", () => {
  render(view(summary(), [turn()], ChatView));
  expect(screen.queryByLabelText("Fleet summary")).toBeNull();
  emit(completion({pending_approvals: 2}));
  expect(screen.getByRole("heading", {name: "Needs your approval 2"})).toBeTruthy();
  expect(screen.getByRole("link", {name: "Open fleet with 2 pending approvals"}).getAttribute("href")).toBe(APPROVALS_HREF);
  emit(completion({pending_approvals: 0}));
  expect(screen.queryByRole("link", {name: /approvals/})).toBeNull();
  expect(fetchSpy).not.toHaveBeenCalled();
});

it("opens zero live streams for an archived fleet while keeping history reconciliation working", async () => {
  render(view(summary({ status: STATUS_ARCHIVED }), [turn()], SummaryProbe));
  expect(FakeEventSource.instances).toHaveLength(0);
  expect(screen.getByText("Archived")).toBeTruthy();
  expect(screen.getByText(String(INITIAL_TOKENS))).toBeTruthy();

  act(() => {
    reconcileServerRows(FLEET_ID, [
      turn({ turn_id: "evt_earlier", tokens: COMPLETED_TOKENS, created_at: new Date(SEED_AT + 1).toISOString() }),
    ]);
  });
  expect(await screen.findByText(String(COMPLETED_TOKENS))).toBeTruthy();
  expect(FakeEventSource.instances).toHaveLength(0);
  expect(fetchSpy).not.toHaveBeenCalled();
});
