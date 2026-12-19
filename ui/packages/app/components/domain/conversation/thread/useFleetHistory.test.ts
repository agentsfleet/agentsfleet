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

it.each([true, false])("retains the last good cursor for retry after a cycle (immediate=%s)", async immediate => {
  const fetchPage = vi.fn();
  if (!immediate) fetchPage.mockResolvedValueOnce(Response.json({items: [], next_cursor: "page-two"}));
  fetchPage.mockResolvedValueOnce(Response.json({items: [row], next_cursor: CURSOR}))
    .mockResolvedValueOnce(Response.json({items: [row], next_cursor: null}));
  const merge = vi.fn();
  vi.stubGlobal("fetch", fetchPage);
  const initialProps: {cursor: string | null} = {cursor: null};
  const {result, rerender} = renderHook(({cursor}) => useFleetHistory(WORKSPACE, FLEET, cursor, merge, true), {initialProps});
  expect(result.current.hasEarlier).toBe(false);
  rerender({cursor: CURSOR});
  expect(result.current.hasEarlier).toBe(true);
  if (!immediate) {
    await act(() => result.current.load());
    rerender({cursor: "another-cursor"});
  }
  await act(() => result.current.load());
  expect(fetchPage.mock.calls[0]?.[0]).toBe(`/live/v1/workspaces/${WORKSPACE}/fleets/${FLEET}/messages?starting_after=before%2Bturn`);
  expect(result.current.hasEarlier).toBe(true);
  expect(result.current.failed).toBe(true);
  expect(merge).not.toHaveBeenCalledWith([expect.objectContaining(row)]);
  await act(() => result.current.load());
  expect(fetchPage.mock.calls.at(-1)?.[0]).toBe(fetchPage.mock.calls.at(-2)?.[0]);
  expect(fetchPage.mock.calls.at(-1)?.[0]).toContain(immediate ? "before%2Bturn" : "page-two");
  expect(merge).toHaveBeenCalledWith([expect.objectContaining(row)]);
  expect(result.current.failed).toBe(false);
  expect(result.current.hasEarlier).toBe(false);
  await act(() => result.current.load());
  expect(fetchPage).toHaveBeenCalledTimes(immediate ? 2 : 3);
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
