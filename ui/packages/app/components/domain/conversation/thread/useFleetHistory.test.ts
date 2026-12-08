import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { useFleetHistory } from "./useFleetHistory";

const WORKSPACE = "workspace";
const FLEET = "fleet";
const CURSOR = "before+turn";
const row = {
  turn_id: "old", workspace_id: WORKSPACE, fleet_id: FLEET, actor: "steer:operator",
  event_type: "chat", status: "processed", created_at: "2026-12-07T00:00:00Z", updated_at: "2026-12-07T00:00:00Z",
  response_text: "The original reply", tool_calls: {calls: []},
};

afterEach(() => {cleanup(); vi.unstubAllGlobals();});

it("merges the earlier replies and receipts, then stops on a repeated cursor", async () => {
  const fetchPage = vi.fn(async (_url: string) => Response.json({items: [row], next_cursor: CURSOR}));
  const merge = vi.fn();
  vi.stubGlobal("fetch", fetchPage);
  const {result} = renderHook(() => useFleetHistory(WORKSPACE, FLEET, CURSOR, merge, true));
  expect(result.current.hasEarlier).toBe(true);
  await act(() => result.current.load());
  expect(fetchPage.mock.calls[0]?.[0]).toBe(`/live/v1/workspaces/${WORKSPACE}/fleets/${FLEET}/messages?starting_after=before%2Bturn`);
  expect(merge).toHaveBeenCalledWith([expect.objectContaining(row)]);
  expect(result.current.hasEarlier).toBe(false);
  await act(() => result.current.load());
  expect(fetchPage).toHaveBeenCalledTimes(1);
});

it("ignores a page from another fleet and can retry the same cursor", async () => {
  const fetchPage = vi.fn()
    .mockResolvedValueOnce(Response.json({items: [{...row, fleet_id: "elsewhere"}], next_cursor: null}))
    .mockResolvedValueOnce(Response.json({items: [row], next_cursor: null}));
  const merge = vi.fn();
  vi.stubGlobal("fetch", fetchPage);
  const {result} = renderHook(() => useFleetHistory(WORKSPACE, FLEET, CURSOR, merge, true));
  await act(() => result.current.load());
  expect(merge).not.toHaveBeenCalled();
  expect(result.current.failed).toBe(true);
  await act(() => result.current.load());
  expect(fetchPage.mock.calls[1]?.[0]).toBe(fetchPage.mock.calls[0]?.[0]);
  expect(result.current.failed).toBe(false);
});

it("cancels an in-flight read when the viewer loses access", async () => {
  const response = Promise.withResolvers<Response>();
  const fetchPage = vi.fn((_url: string, _opts: RequestInit) => response.promise);
  const merge = vi.fn();
  vi.stubGlobal("fetch", fetchPage);
  const {result, rerender} = renderHook((canRead: boolean) => useFleetHistory(WORKSPACE, FLEET, CURSOR, merge, canRead), {initialProps: true});
  const loading = result.current.load();
  rerender(false);
  expect(fetchPage.mock.calls[0]?.[1].signal?.aborted).toBe(true);
  response.resolve(Response.json({items: [row], next_cursor: null}));
  await act(() => loading);
  await act(() => result.current.load());
  expect(result.current.hasEarlier).toBe(false);
  expect(result.current.failed).toBe(false);
  expect(merge).not.toHaveBeenCalled();
  expect(fetchPage).toHaveBeenCalledTimes(1);
});
