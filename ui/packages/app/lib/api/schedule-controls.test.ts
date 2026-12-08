import {afterEach, expect, it, vi} from "vitest";
import {changeSchedule, deleteSchedule, readSchedule} from "./schedule-controls";
import {SCHEDULE, WORKSPACE} from "@/tests/helpers/fleet-fixtures";

const current = {...SCHEDULE, source: "fleet" as const, etag: '"revision-2"'};
const signal = () => new AbortController().signal;
afterEach(() => vi.unstubAllGlobals());

it("pauses a schedule the fleet added with its current ETag and its own fields only", async () => {
  const fetcher = vi.fn().mockResolvedValueOnce(Response.json(current)).mockResolvedValueOnce(Response.json({...SCHEDULE, status: "paused"}));
  vi.stubGlobal("fetch", fetcher);
  const selected = await readSchedule(WORKSPACE, SCHEDULE, signal());
  await changeSchedule(WORKSPACE, selected, {status: "paused"}, signal());
  const [url, request] = fetcher.mock.calls[1]!;
  expect(url).toContain(`/workspaces/${WORKSPACE}/fleets/${SCHEDULE.fleet_id}/schedules/${SCHEDULE.schedule_id}`);
  expect(request.headers["If-Match"]).toBe(current.etag);
  expect(JSON.parse(request.body)).toEqual({status: "paused"});
  expect(request.credentials).toBe("same-origin");
});

it("edits an independent schedule using the direct fields", async () => {
  const fetcher = vi.fn().mockResolvedValue(Response.json(SCHEDULE));
  vi.stubGlobal("fetch", fetcher);
  await changeSchedule(WORKSPACE, {...current, source: "api"}, {cron: "0 9 * * *", timezone: "UTC"}, signal());
  expect(JSON.parse(fetcher.mock.calls[0]![1].body)).toEqual({cron: "0 9 * * *", timezone: "UTC"});
});

it("refuses a detail that names a trigger source, which no schedule has any more", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json({...current, source: "trigger", override: {message: "old"}})));
  await expect(readSchedule(WORKSPACE, SCHEDULE, signal())).rejects.toMatchObject({status: 502});
});

it.each(["fleet_id", "schedule_id"])("refuses a detail read for a different %s", async key => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(Response.json({...current, [key]: "another"})));
  await expect(readSchedule(WORKSPACE, SCHEDULE, signal())).rejects.toThrow(/could not be confirmed/);
});

it("keeps a stale edit refused instead of retrying it against new intent", async () => {
  const fetcher = vi.fn().mockResolvedValue(Response.json({user_message: "Schedule changed"}, {status: 412}));
  vi.stubGlobal("fetch", fetcher);
  await expect(changeSchedule(WORKSPACE, current, {status: "paused"}, signal())).rejects.toMatchObject({status: 412});
  expect(fetcher).toHaveBeenCalledOnce();
});

it("deletes a schedule and returns null on 204", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValueOnce(new Response(null, {status: 204})));
  expect(await deleteSchedule(WORKSPACE, SCHEDULE, signal())).toBeNull();
});
