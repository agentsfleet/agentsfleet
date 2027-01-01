import {act, cleanup, fireEvent, render, screen, waitFor} from "@testing-library/react";
import {afterEach, beforeEach, expect, it, vi} from "vitest";
import {TooltipProvider} from "@agentsfleet/design-system";
import {__resetPendingSendsForTests, getPendingSends} from "@/lib/streaming/pending-sends";
import {sendMarks} from "@/lib/streaming/send-marks";
import {sendsOut} from "@/lib/streaming/sends-out";
import {FakeEventSource} from "@/tests/helpers/fake-event-source";
import {sourceAt} from "@/tests/helpers/fleet-stream-registry-fixtures";
import {getSnapshot, streamWrapper as StreamOwner} from "@/tests/helpers/fleet-streams";
import {COMPOSER_NAME, RESEND_LABEL, SEND_LABEL} from "@/tests/fleet-thread/steer-copy";
import {FleetThread} from "../thread/FleetThread";

vi.mock("next/navigation", () => ({useRouter: () => ({refresh: vi.fn()}), usePathname: () => "/w/ws/fleets/chat"}));
vi.mock("@/lib/auth/client", () => ({useCurrentUser: () => ({isLoaded: true, userId: "operator"})}));

const SCOPE = {workspaceId: "ws", fleetId: "chat", subject: "operator"};
const MESSAGE = "Check the build";
const requests = vi.fn<typeof fetch>();
const chat = <StreamOwner><TooltipProvider>
  <FleetThread workspaceId={SCOPE.workspaceId} fleetId={SCOPE.fleetId} viewer={SCOPE.subject}
    senderLabel="build-check" senderNames={[]} initial={[]} />
</TooltipProvider></StreamOwner>;

beforeEach(() => {
  FakeEventSource.install();
  vi.stubGlobal("fetch", (url: string, init: RequestInit) => url.endsWith("/durable_tasks")
    ? Promise.resolve(Response.json({items: [], next_cursor: null})) : requests(url, init));
});

afterEach(async () => {
  await act(async () => cleanup());
  FakeEventSource.uninstall();
  vi.unstubAllGlobals();
  requests.mockReset();
  __resetPendingSendsForTests();
  sendMarks.reset();
});

async function submit(text: string) {
  fireEvent.change(screen.getByRole("textbox", {name: COMPOSER_NAME}), {target: {value: text}});
  await act(async () => {fireEvent.click(screen.getByRole("button", {name: SEND_LABEL}));});
}

it("keeps the draft in a revoked tab and delivers it after reopening with access", async () => {
  requests.mockResolvedValueOnce(Response.json({status: "accepted", turn_id: "first", replayed: false}, {status: 202}));
  const view = render(chat);
  act(() => sourceAt(0).revokeAccess());
  await submit(MESSAGE);
  expect(requests).not.toHaveBeenCalled();
  expect(screen.getByRole("textbox", {name: COMPOSER_NAME})).toHaveProperty("value", MESSAGE);
  expect(sendsOut.ids().size).toBe(0);
  expect(getPendingSends(SCOPE)).toMatchObject([{text: MESSAGE, state: "refused"}]);
  const id = getPendingSends(SCOPE)[0]?.operationId;
  await act(async () => {fireEvent.click(screen.getByRole("button", {name: RESEND_LABEL}));});
  expect(requests).not.toHaveBeenCalled();
  view.rerender(<StreamOwner>{null}</StreamOwner>);
  view.rerender(chat);
  act(() => sourceAt(1).heartbeat());
  expect(screen.getByRole("textbox", {name: COMPOSER_NAME})).toHaveProperty("value", MESSAGE);
  fireEvent.click(screen.getByRole("button", {name: RESEND_LABEL}));
  await waitFor(() => expect(getSnapshot(SCOPE.fleetId).turns).toMatchObject([{id: "first", text: MESSAGE}]));
  expect(requests).toHaveBeenCalledExactlyOnceWith("/live/v1/workspaces/ws/fleets/chat/messages",
    expect.objectContaining({method: "POST", body: JSON.stringify({message: MESSAGE, operation_id: id})}));
  expect(getPendingSends(SCOPE)).toEqual([]);
});

it.each([false, true])("stops a queued send revoked before the previous receipt arrives (reopened %s)", async reopened => {
  const first = Promise.withResolvers<Response>();
  requests.mockReturnValueOnce(first.promise);
  const view = render(chat);
  await submit("Check the tests");
  await submit(MESSAGE);
  expect(sendsOut.ids().size).toBe(2);
  act(() => sourceAt(0).revokeAccess());
  if (reopened) {
    view.unmount();
    render(chat);
    act(() => sourceAt(1).heartbeat());
  }
  await act(async () => first.resolve(Response.json({status: "accepted", turn_id: "first", replayed: false}, {status: 202})));
  expect(requests).toHaveBeenCalledTimes(1);
  expect(sendsOut.ids().size).toBe(0);
  expect(getPendingSends(SCOPE)).toMatchObject([{text: MESSAGE, state: "refused"}]);
  expect(screen.getByRole("list", {name: "Unsent messages"}).textContent).toContain(MESSAGE);
  expect(getSnapshot(SCOPE.fleetId).turns).toEqual([]);
});

it("stops an addressed send when access ends during recipient lookup", async () => {
  const lookup = Promise.withResolvers<Response>();
  requests.mockReturnValueOnce(lookup.promise);
  render(chat);
  const text = `@reviewer ${MESSAGE}`;
  await submit(text);
  expect(requests.mock.calls[0]?.[0]).toBe("/live/v1/workspaces/ws/fleets?name=reviewer");
  act(() => sourceAt(0).revokeAccess());
  const stamp = "2026-11-19T00:00:00Z";
  const recipient = {id: "0199a801-1000-7000-8000-0000000000a0", name: "reviewer", status: "active",
    description: null, created_at: stamp, updated_at: stamp, events_processed: "0", budget_used_nanos: "0"};
  await act(async () => lookup.resolve(Response.json({items: [recipient], total: null, next_cursor: null})));
  expect(requests).toHaveBeenCalledTimes(1);
  expect(sendsOut.ids().size).toBe(0);
  expect(getPendingSends(SCOPE)).toMatchObject([{text, state: "refused"}]);
  expect(screen.getByRole("textbox", {name: COMPOSER_NAME})).toHaveProperty("value", text);
});

it("keeps a lost receipt unconfirmed when access ends before a retry can leave", async () => {
  const earlier = Promise.withResolvers<Response>();
  requests.mockRejectedValueOnce(new TypeError("offline")).mockReturnValueOnce(earlier.promise);
  const view = render(chat);
  await submit(MESSAGE);
  const [pending] = getPendingSends(SCOPE);
  expect(pending).toMatchObject({text: MESSAGE, state: "unknown", operationId: expect.any(String)});
  await submit("Another message");
  const retry = () => act(async () => {fireEvent.click(screen.getByRole("button", {name: RESEND_LABEL}));});
  await retry();
  expect(sendsOut.ids().size).toBe(2);
  act(() => sourceAt(0).revokeAccess());
  await act(async () => earlier.resolve(Response.json({status: "accepted", turn_id: "other", replayed: false}, {status: 202})));
  expect(getPendingSends(SCOPE)).toMatchObject([{operationId: pending?.operationId, text: MESSAGE, state: "unknown"}]);
  await retry();
  expect(getPendingSends(SCOPE)).toMatchObject([{operationId: pending?.operationId, text: MESSAGE, state: "unknown"}]);
  expect(requests).toHaveBeenCalledTimes(2);
  expect(sendsOut.ids().size).toBe(0);
  view.rerender(<StreamOwner>{null}</StreamOwner>);
  view.rerender(chat);
  act(() => sourceAt(1).heartbeat());
  requests.mockResolvedValueOnce(Response.json({status: "accepted", turn_id: "original", replayed: true}, {status: 202}));
  await retry();
  expect(requests).toHaveBeenNthCalledWith(3, "/live/v1/workspaces/ws/fleets/chat/messages",
    expect.objectContaining({method: "POST", body: JSON.stringify({message: MESSAGE, operation_id: pending?.operationId})}));
  expect(getPendingSends(SCOPE)).toEqual([]);
});
