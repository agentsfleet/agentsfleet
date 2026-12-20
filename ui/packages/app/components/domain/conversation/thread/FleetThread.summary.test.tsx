import type { FleetTurn } from "@/lib/streaming/fleet-stream-row";
import { shell } from "@/tests/helpers/thread-test-runtime";
import { evt } from "@/tests/helpers/fleet-stream-fixtures";
import { afterEach, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import * as work from "../summary/WorkContextSections";
import { CONNECTION_STATUS, convertTurn } from "../stream/useFleetTurnStream";
import { FleetThread } from "./FleetThread";

const FLUSHES = 100;
const SOURCES = {repositories: ["agentsfleet/agentsfleet"], access: "write" as const};
const stream = {durableTasksSeq: 0, connectionStatus: CONNECTION_STATUS.LIVE, convertTurn,
  appendOptimistic: vi.fn(), reconcileOptimistic: vi.fn(), discardOptimistic: vi.fn(), retryConnection: vi.fn(), reconcileRows: vi.fn()};

afterEach(() => {cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals(); shell.listApprovals.mockReset();});

it("keeps expanded Summary sources stable through 100 text flushes and shows new uploads and previews", async () => {
  const paint = vi.spyOn(work, "WorkSources");
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json({items: [], next_cursor: null})));
  const sources = Array.from({length: 8}, (_, i) => ({url: `https://docs.example.test/${i}`, title: `Source ${i}`}));
  const upload = {id: "brief", name: "brief.md", size_bytes: 10, media_type: "text/plain"};
  const running: FleetTurn = {...evt({role: "user", actor: `steer:${shell.user}`}), uploads: [upload],
    tools: [{name: "web_fetch", sources, startedAtMs: 1, ms: 1, status: "succeeded", done: true}]};
  const workTurns = [running];
  shell.stream.mockReturnValue({...stream, turns: workTurns, workTurns});
  const view = render(thread());
  const section = within(await screen.findByRole("region", {name: "Sources"}));
  fireEvent.click(section.getByRole("button", {name: "View all 8 sources"}));
  expect(section.getByText("1 attached file")).toBeTruthy();
  paint.mockClear();
  for (let count = 1; count <= FLUSHES; count += 1) {
    shell.stream.mockReturnValue({...stream, turns: [{...running, reply: `Reply update ${count}`}], workTurns});
    view.rerender(thread());
  }
  expect(paint).toHaveBeenCalledTimes(0);
  expect(section.getByRole("link", {name: "Source 7"})).toBeTruthy();
  const href = "https://preview.example.test/launch";
  const updated: FleetTurn[] = [{...running, uploads: [upload, {...upload, id: "other", name: null}],
    reply: `[Launch preview](${href})`, tools: [...(running.tools ?? []), {name: "run_command", args: {cmd: "bun run preview"},
      outputHead: href, outputTail: "Process running with session ID 12", startedAtMs: 2, ms: 1, status: "succeeded", done: true}]}];
  shell.stream.mockReturnValue({...stream, turns: updated, workTurns: updated});
  view.rerender(thread());
  expect(section.getByText("2 attached files")).toBeTruthy();
  expect(section.getByText("Unnamed file")).toBeTruthy();
  expect(within(screen.getByRole("region", {name: "Output"})).getByRole("link", {name: "Launch preview"}).getAttribute("href")).toBe(href);
});

it.each([["server", "server"], [null, "recovered"]])("loads history using the page cursor %s or the recovered cursor", async (cursor, expected) => {
  const request = vi.fn(async () => Response.json({items: [], next_cursor: null}));
  vi.stubGlobal("fetch", request);
  const reconcileRows = vi.fn();
  shell.stream.mockReturnValue({...stream, turns: [], workTurns: [], recoveredCursor: "recovered", reconcileRows});
  render(thread(cursor));
  fireEvent.click(await screen.findByRole("button", {name: "Load earlier messages"}));
  await waitFor(() => expect(reconcileRows).toHaveBeenCalledWith([]));
  expect(request).toHaveBeenCalledWith(`/live/v1/workspaces/ws_flush/fleets/fleet_flush/messages?starting_after=${expected}`, expect.anything());
});

it("keeps the last confirmed plan during an outage and points to the reconnect action", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json({items: [], next_cursor: null})));
  const turn = evt({role: "user", actor: `steer:${shell.user}`, awaitingActivity: true, tools: [
    {name: "update_plan", args: {plan: [{step: "Verify the restored workspace", status: "in_progress"}]},
      startedAtMs: 1, ms: 1, status: "succeeded", done: true},
  ]});
  const turns = [turn];
  shell.stream.mockReturnValue({...stream, connectionStatus: CONNECTION_STATUS.OFFLINE, turns, workTurns: turns});
  const view = render(thread());
  const step = within(await screen.findByRole("region", {name: "Progress"}));
  expect(step.getByText("Last confirmed progress")).toBeTruthy();
  expect(step.getByText("Verify the restored workspace")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", {name: "Review connection"}));
  expect(document.activeElement).toBe(screen.getByRole("button", {name: "Reconnect"}));

  shell.stream.mockReturnValue({...stream, turns, workTurns: turns});
  view.rerender(thread());
  expect(step.getByText("Last confirmed progress")).toBeTruthy();
  expect(screen.queryByRole("button", {name: "Review connection"})).toBeNull();
});

it.each([false, true])("shows a stopped run in Progress with plan=%s", async planned => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json({items: [], next_cursor: null})));
  const turn = evt({role: "user", actor: `steer:${shell.user}`, status: "cancelled",
    tools: planned ? [{name: "update_plan", args: {plan: [{step: "Verify the workspace", status: "in_progress"}]},
      startedAtMs: 1, ms: 1, status: "succeeded", done: true}] : undefined});
  const turns = [turn];
  shell.stream.mockReturnValue({...stream, turns, workTurns: turns});
  render(thread());
  const progress = within(await screen.findByRole("region", {name: "Progress"}));
  expect(progress.getByText("Run stopped")).toBeTruthy();
  expect(screen.queryByRole("region", {name: "Result"})).toBeNull();
});

it("holds a saved reply out of Result while its fleet needs approval", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json({items: [], next_cursor: null})));
  shell.listApprovals.mockResolvedValue({ok: false, status: 503, error: "Unavailable"});
  const turn = evt({role: "user", actor: `steer:${shell.user}`, status: "processed", reply: "Waiting for approval to use the workspace secret."});
  const turns = [turn];
  shell.stream.mockReturnValue({...stream, turns, workTurns: turns});

  const view = render(thread(null, 1));
  expect(await screen.findByRole("region", {name: "Needs a response"})).toBeTruthy();
  const unavailable = await screen.findByText("Request details unavailable.");
  expect(screen.queryByRole("region", {name: "Result"})).toBeNull();

  shell.listApprovals.mockResolvedValue({ok: true, data: {items: []}});
  fireEvent.click(unavailable);
  fireEvent.click(screen.getByRole("button", {name: "Try again"}));
  expect(within(await screen.findByRole("region", {name: "Result"})).getByText("Reply ready for review")).toBeTruthy();
  expect(screen.queryByRole("region", {name: "Needs a response"})).toBeNull();

  const refresh = Promise.withResolvers();
  shell.listApprovals.mockReturnValue(refresh.promise);
  shell.stream.mockReturnValue({...stream, turns, workTurns: turns, approvalsSeq: 1});
  view.rerender(thread(null, 1));
  expect(await screen.findByRole("region", {name: "Needs a response"})).toBeTruthy();
  expect(screen.queryByRole("region", {name: "Result"})).toBeNull();
  refresh.resolve({ok: true, data: {items: []}});
  expect(await screen.findByRole("region", {name: "Result"})).toBeTruthy();
});

it("holds Result when the current approval is ahead of the pending count", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json({items: [], next_cursor: null})));
  const gate = {gate_id: "release", workspace_id: "ws_flush", fleet_id: "fleet_flush", status: "pending",
    gate_type: "destructive_action", proposed_action: "Publish the release image", tool_name: "registry", action_name: "publish",
    blast_radius: "Release registry"};
  shell.listApprovals.mockResolvedValue({ok: true, data: {items: [], next_cursor: null}});
  const turn = evt({role: "user", actor: `steer:${shell.user}`, status: "processed", reply: "The image is ready for approval."});
  const turns = [turn];
  shell.stream.mockReturnValue({...stream, turns, workTurns: turns});
  const view = render(thread(null, 0));
  expect(await screen.findByRole("region", {name: "Result"})).toBeTruthy();

  shell.listApprovals.mockResolvedValue({ok: true, data: {items: [gate], next_cursor: null}});
  shell.stream.mockReturnValue({...stream, turns, workTurns: turns, approvalsSeq: 1});
  view.rerender(thread(null, 0));
  const approval = within(await screen.findByRole("region", {name: "Needs your approval"}));
  expect(approval.getByText(gate.proposed_action)).toBeTruthy();
  expect(screen.queryByRole("region", {name: "Result"})).toBeNull();
  const pending = within(screen.getByRole("region", {name: "Needs a response"}));
  expect(pending.getByRole("link", {name: "Review in chat"}).getAttribute("href")).toBe("#fleet-approvals");
});

function thread(historyCursor?: string | null, pendingApprovals?: number) {
  return <FleetThread workspaceId="ws_flush" fleetId="fleet_flush" senderLabel="Reviewer"
    initial={[]} historyCursor={historyCursor} viewer={shell.user} senderNames={[]} sources={SOURCES}
    approvals={pendingApprovals === undefined ? undefined : {count: pendingApprovals, href: "#fleet-approvals"}} />;
}
