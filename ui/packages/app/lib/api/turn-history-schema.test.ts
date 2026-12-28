import { afterEach, expect, it, vi } from "vitest";
import { row } from "@/tests/helpers/turn-summary-fixtures";
import { listWorkspaceTurns } from "./turns";

const fetchMock = vi.fn<typeof fetch>();
vi.stubGlobal("fetch", fetchMock);
afterEach(() => fetchMock.mockReset());
const readers = [() => listWorkspaceTurns("workspace", "session")];

it.each(readers)("accepts recorded facts and future event names without losing precision", async (read) => {
  const turn = row({event_type: "future_trigger", status: "future_status", cost_nanos: "9007199254740993", created_at: "2026-10-19T00:00:00.125Z"});
  fetchMock.mockResolvedValue(Response.json({items: [turn], next_cursor: "next"}));
  const page = await read();
  expect(page.items[0]).toMatchObject({event_type: "future_trigger", status: "future_status", cost_nanos: "9007199254740993", created_at: turn.created_at});
  expect(page.next_cursor).toBe("next");
});

it("keeps the unfiltered timeline and its valid effort notices when one notice is malformed", async () => {
  const fallback = {requested: "medium", default_level: "high"};
  const items = [
    {...row({turn_id: "first"}), effort_fallback: fallback},
    {...row({turn_id: "second"}), effort_fallback: {requested: "constructor"}},
  ];
  fetchMock.mockResolvedValueOnce(Response.json({items, next_cursor: null}));
  const page = await listWorkspaceTurns("workspace", "session", {});
  expect(fetchMock).toHaveBeenCalledExactlyOnceWith(expect.stringMatching(/\/workspaces\/workspace\/turns$/), expect.anything());
  expect(page.items.map(turn => [turn.turn_id, turn.effort_fallback])).toEqual([["first", fallback], ["second", undefined]]);
});

it.each([null, {}, {items: [], next_cursor: 1}, {items: [row({created_at: "bad"})], next_cursor: null},
  {items: [{...row(), updated_at: Date.now()}], next_cursor: null},
  {items: [{...row(), tokens: "12"}], next_cursor: null}])("refuses malformed activity without turning it into an empty result", async (body) => {
  fetchMock.mockImplementation(async () => Response.json(body));
  for (const read of readers) await expect(read()).rejects.toThrow();
});

it("keeps omitted optional measurements unknown", async () => {
  fetchMock.mockResolvedValue(Response.json({items: [{turn_id: "e", fleet_id: "f", workspace_id: "w", actor: "fleet", event_type: "chat",
    status: "received", created_at: "2026-10-19T00:00:00Z", updated_at: "2026-10-19T00:00:00Z"}], next_cursor: null}));
  expect((await listWorkspaceTurns("w", "session")).items[0]).toMatchObject({tokens: null, wall_ms: null, cost_nanos: null, failure_detail: null});
});
