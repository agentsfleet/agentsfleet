import type { AppendMessage } from "@assistant-ui/react";
import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { __resetPendingSendsForTests } from "@/lib/streaming/pending-sends";
import { sendMarks } from "@/lib/streaming/send-marks";
import { useMessageDelivery } from "./useFleetMessageDelivery";
import { useFleetPendingSends } from "./useFleetPendingSends";

const WORKSPACE = "0199a801-1000-7000-8000-000000000001";
const CHIEF = {id: "0199a801-1000-7000-8000-0000000000a0", name: "chief-of-staff"};
const LEADS = {id: "0199a801-1000-7000-8000-0000000000b0", name: "lead-gatherer"};
const CHIEF_TURN = "0199a801-1000-7000-8000-0000000000e0";
const LEADS_TURN = "0199a801-1000-7000-8000-0000000000e1";
const FLEETS = `/live/v1/workspaces/${WORKSPACE}/fleets`;
const STAMP = "2026-11-19T00:00:00Z";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  sendMarks.reset();
  __resetPendingSendsForTests();
});

it("keeps the open chat’s receipt when a previous chat’s send is acknowledged later", async () => {
  const previousPosted = Promise.withResolvers<void>();
  const previousReply = Promise.withResolvers<Response>();
  const fetch = vi.fn(async (url: string) => {
    if (url === `${FLEETS}?name=${LEADS.name}`) return list(LEADS);
    if (url === `${FLEETS}?name=${CHIEF.name}`) return list(CHIEF);
    if (url === `${FLEETS}/${LEADS.id}/messages`) {
      previousPosted.resolve();
      return previousReply.promise;
    }
    if (url === `${FLEETS}/${CHIEF.id}/messages`) return accepted(CHIEF_TURN);
    throw new Error(`Unexpected request: ${url}`);
  });
  vi.stubGlobal("fetch", fetch);
  const stream = {appendOptimistic: vi.fn(() => "optimistic-row"), reconcileOptimistic: vi.fn(), discardOptimistic: vi.fn()};
  const hook = renderHook(({id, name}) => {
    const {writers} = useFleetPendingSends({subject: "user_address", workspaceId: WORKSPACE, fleetId: id});
    return useMessageDelivery({workspaceId: WORKSPACE, fleetId: id, fleetName: name, writers, ...stream});
  }, {initialProps: CHIEF});
  const earlier = hook.result.current.onNew(message("@lead-gatherer Please send your status"));
  await act(() => previousPosted.promise);
  hook.rerender(LEADS);
  await act(() => hook.result.current.onNew(message("@chief-of-staff The leads are ready")));
  const receipt = {fleetId: CHIEF.id, fleetName: CHIEF.name, turnId: CHIEF_TURN};
  expect(hook.result.current.forwarded).toEqual(receipt);
  await act(async () => {
    previousReply.resolve(accepted(LEADS_TURN));
    await earlier;
  });
  expect(stream.discardOptimistic).toHaveBeenCalledTimes(2);
  expect(hook.result.current.forwarded).toEqual(receipt);
});

function list(fleet: {id: string; name: string}): Response {
  const item = {...fleet, description: null, status: "active", created_at: STAMP, updated_at: STAMP, events_processed: "0", budget_used_nanos: "0"};
  return Response.json({items: [item], total: null, next_cursor: null});
}

function accepted(turnId: string): Response {
  return Response.json({status: "accepted", turn_id: turnId, replayed: false}, {status: 202});
}

function message(text: string): AppendMessage {
  return {role: "user", content: [{type: "text", text}], createdAt: new Date(0), metadata: {custom: {}}, parentId: null, sourceId: null, runConfig: undefined};
}
