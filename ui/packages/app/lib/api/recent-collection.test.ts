import { afterEach, expect, it, vi } from "vitest";
import { z } from "zod";
import { RecentCollection } from "./recent-collection";

const schema = z.object({items: z.array(z.object({id: z.string(), name: z.string()})), next_cursor: z.string().nullable()});
const path = "/live/v1/workspaces/workspace/fleets";
const collections: RecentCollection<{id: string; name: string}>[] = [];
function collection() {
  const current = new RecentCollection(path, schema);
  collections.push(current);
  return current;
}
const row = (id: string) => ({id, name: `Private ${id}`});
afterEach(() => {for (const current of collections) current.dispose(); collections.length = 0; vi.unstubAllGlobals();});

it("coalesces simultaneous reads, validates pages, and deduplicates a continued walk", async () => {
  const pending = Promise.withResolvers<Response>();
  const fetcher = vi.fn().mockReturnValueOnce(pending.promise)
    .mockResolvedValueOnce(Response.json({items: [row("first"), row("next")], next_cursor: "opaque"}));
  vi.stubGlobal("fetch", fetcher);
  const current = collection();
  const first = current.load();
  expect(current.load()).toBe(first);
  expect(current.getSnapshot()).toMatchObject({loading: true, items: []});
  pending.resolve(Response.json({items: [row("first")], next_cursor: "opaque"}));
  await first;
  expect(current.getSnapshot()).toMatchObject({loading: false, more: true, items: [row("first")]});
  await current.load(true);
  expect(current.getSnapshot()).toMatchObject({loading: false, more: false, items: [row("first"), row("next")]});
  expect(fetcher.mock.calls.map(call => call[0])).toEqual([`${path}`, `${path}?starting_after=opaque`]);
  await current.load(true);
  expect(fetcher).toHaveBeenCalledTimes(2);
});

it("does not resurrect a deleted row when an older page arrives later", async () => {
  const pending = Promise.withResolvers<Response>();
  vi.stubGlobal("fetch", vi.fn().mockReturnValue(pending.promise));
  const current = collection();
  const reading = current.load(); current.remove("deleted");
  pending.resolve(Response.json({items: [row("deleted"), row("kept")], next_cursor: null}));
  await reading;
  expect(current.getSnapshot().items).toEqual([row("kept")]);
});

it("reconciles a new fleet once after a navigation refresh overlaps an older paged read", async () => {
  const secondPage = Promise.withResolvers<Response>();
  const request = (items: ReturnType<typeof row>[], next_cursor: string | null) =>
    Response.json({items, next_cursor});
  const fetcher = vi.fn()
    .mockResolvedValueOnce(request([row("first")], "next"))
    .mockResolvedValueOnce(request([row("older")], null))
    .mockResolvedValueOnce(request([row("first")], "next"))
    .mockReturnValueOnce(secondPage.promise)
    .mockResolvedValueOnce(request([row("new-fleet"), row("first")], "new-next"))
    .mockResolvedValueOnce(request([row("older")], null));
  vi.stubGlobal("fetch", fetcher);
  const current = collection();
  await current.load();
  await current.load(true);
  const refreshing = current.load();
  await vi.waitFor(() => expect(fetcher).toHaveBeenCalledTimes(4));
  current.refresh(0);
  current.refresh(0);
  expect(fetcher).toHaveBeenCalledTimes(4);
  secondPage.resolve(request([row("older")], null));
  await refreshing;
  await vi.waitFor(() => expect(current.getSnapshot().items).toEqual([row("new-fleet"), row("first"), row("older")]));
  expect(fetcher).toHaveBeenCalledTimes(6);
});

it.each([401, 403, 404, 410])("clears every private row and cursor when access ends (%s)", async status => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValueOnce(Response.json({items: [row("old")], next_cursor: "next"}))
    .mockResolvedValueOnce(Response.json({user_message: "private refusal"}, {status})));
  const current = collection(); await current.load(); await current.load(true);
  expect(current.getSnapshot()).toEqual({items: [], more: false, loading: false, error: "Fleets could not be loaded."});
});

it.each([Response.json({}, {status: 503}), Response.json({items: [{id: 4}], next_cursor: null})])("retains loaded rows after an unavailable or invalid refresh (%#)", async failure => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValueOnce(Response.json({items: [row("kept")], next_cursor: null}))
    .mockResolvedValueOnce(failure));
  const current = collection(); await current.load(); await current.load();
  expect(current.getSnapshot()).toMatchObject({items: [row("kept")], loading: false, error: "Fleets could not be loaded."});
});

it("aborts on identity disposal and ignores an upstream that completes despite abort", async () => {
  const pending = Promise.withResolvers<Response>();
  const fetcher = vi.fn().mockReturnValue(pending.promise); vi.stubGlobal("fetch", fetcher);
  const current = collection(); const listener = vi.fn(); const release = current.subscribe(listener);
  const reading = current.load(); const signal = fetcher.mock.calls[0]![1].signal as AbortSignal;
  current.dispose(); listener.mockClear();
  expect(signal.aborted).toBe(true);
  pending.resolve(Response.json({items: [row("old owner")], next_cursor: "next"}));
  await reading; release();
  expect(listener).not.toHaveBeenCalled();
  expect(current.getSnapshot()).toEqual({items: [], more: false, loading: false, error: null});
});

it("keeps separate mounted identities independent and releases snapshot listeners", async () => {
  vi.stubGlobal("fetch", vi.fn(async () => Response.json({items: [row("owner")], next_cursor: null})));
  const first = collection(); const second = collection(); const listener = vi.fn();
  const release = first.subscribe(listener); await first.load();
  expect(second.getSnapshot().items).toEqual([]);
  expect(listener).toHaveBeenCalled(); release(); listener.mockClear(); first.remove("owner");
  expect(first.getSnapshot().items).toEqual([]); expect(listener).not.toHaveBeenCalled();
});

it("reads every remaining page for a search, and stops at a failure, a loop, a cancel or its own disposal", async () => {
  const answers = new Map<string | null, () => Response>([
    [null, () => Response.json({items: [row("one")], next_cursor: "a"})],
    ["a", () => Response.json({items: [row("two")], next_cursor: "b"})],
    ["b", () => Response.json({items: [row("three")], next_cursor: null})],
  ]);
  const fetcher = vi.fn(async (url: string) => (answers.get(new URL(url, "https://app.test").searchParams.get("starting_after")) ?? (() => new Response(null, {status: 503})))());
  vi.stubGlobal("fetch", fetcher);
  const owner = new AbortController();
  const whole = collection();
  void whole.load();
  await whole.loadRest(owner.signal);
  expect(whole.getSnapshot()).toMatchObject({more: false, error: null, items: [row("one"), row("two"), row("three")]});
  expect(fetcher).toHaveBeenCalledTimes(3);

  answers.set("b", () => new Response(null, {status: 503}));
  const failed = collection();
  await failed.load();
  await failed.loadRest(owner.signal);
  expect(failed.getSnapshot()).toMatchObject({more: true, items: [row("one"), row("two")], error: "Fleets could not be loaded."});

  answers.set("b", () => Response.json({items: [row("three")], next_cursor: "a"}));
  const looped = collection();
  await looped.load();
  await looped.loadRest(owner.signal);
  expect(looped.getSnapshot()).toMatchObject({more: false, items: [row("one"), row("two"), row("three")]});

  const cancelled = collection();
  await cancelled.load();
  owner.abort();
  await cancelled.loadRest(owner.signal);
  expect(cancelled.getSnapshot()).toMatchObject({more: true, items: [row("one")]});

  const disposed = collection();
  await disposed.load();
  fetcher.mockClear();
  disposed.dispose();
  await disposed.loadRest(new AbortController().signal);
  expect(fetcher).not.toHaveBeenCalled();
});
