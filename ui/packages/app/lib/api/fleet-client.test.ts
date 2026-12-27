// @vitest-environment node
import { afterEach, describe, expect, it, vi } from "vitest";
import { FLEET_DETAIL, FLEET_ID, MODEL_REF, OPERATION_ID, REPOSITORY_ID, RESTRICTION_ID, SCHEDULE, TRIGGER_ID, TURN_ID, WORKSPACE, pageOf, response } from "@/tests/helpers/fleet-fixtures";
import { addRepository, allowAccess, changeFleet, createFleet, forgetPinnedMemory, listGithubBranches, listGithubRepositories, readAccess, readPinnedMemory, readRepositories, readSchedules, readTriggers, removeRepository, removeTrigger, restrictAccess, updateRepository } from "./fleet-client";

const BASE = `/live/v1/workspaces/${WORKSPACE}/fleets`;
const signal = () => new AbortController().signal;
const OTHER_FLEET = "0199a801-1000-7000-8000-0000000000ff";
type Call = {path: string; init: RequestInit};
const sent = (call: Call | undefined): unknown => typeof call?.init.body === "string" ? JSON.parse(call.init.body) : undefined;
function stub(...answers: Response[]): Call[] {
  const calls: Call[] = [];
  const queue = [...answers];
  vi.stubGlobal("fetch", vi.fn(async (path: string, init: RequestInit) => {calls.push({path, init}); return queue.shift() ?? response({}, 500);}));
  return calls;
}
const memory = (key: string, category: string, writer = FLEET_ID) => ({
  key, content: `${key} — 東京 🦉`, category, updated_at: "2026-11-24T10:00:00Z",
  visibility: writer === FLEET_ID ? "fleet" : "workspace", writer_fleet_id: writer,
});
afterEach(() => vi.unstubAllGlobals());

describe("creating a fleet from its first message", () => {
  it("posts the message, its operation and the chosen model, and answers with the fleet and its turn", async () => {
    const calls = stub(response({fleet: FLEET_DETAIL, accepted: {turn_id: TURN_ID, disposition: "queued"}, replayed: false}, 201));
    const body = {message: "Watch checkout errors", operation_id: OPERATION_ID, model_ref: MODEL_REF};
    expect(await createFleet(WORKSPACE, body, signal())).toEqual({fleetId: FLEET_ID, turnId: TURN_ID, replayed: false});
    expect(calls[0]?.path).toBe(BASE);
    expect(calls[0]?.init).toMatchObject({method: "POST", credentials: "same-origin"});
    expect(sent(calls[0])).toEqual(body);
  });
  it("reads a repeated operation as the same fleet, whatever else the fleet carries", async () => {
    stub(response({fleet: {id: FLEET_ID, unknown_field: true}, accepted: {turn_id: TURN_ID, disposition: "started"}, replayed: true}));
    expect(await createFleet(WORKSPACE, {message: "again", operation_id: OPERATION_ID}, signal())).toMatchObject({replayed: true});
  });
  it.each([
    [response({user_message: "No model is available to this workspace.", error_code: "UZ-FLEET-005"}, 409), {status: 409, code: "UZ-FLEET-005"}],
    [response({fleet: {id: "not-an-id"}, accepted: {turn_id: TURN_ID}, replayed: false}, 201), {status: 502}],
  ])("refuses a create the daemon refused or answered without a fleet", async (answer, failure) => {
    stub(answer);
    await expect(createFleet(WORKSPACE, {message: "x", operation_id: OPERATION_ID}, signal())).rejects.toMatchObject(failure);
  });

  it("routes text-only creation through directRawFetch first to avoid the proxy payload limit, and retries transient failures once", async () => {
    const api = await import("@/lib/auth/browser-api");
    const body = {message: "Large prompt", operation_id: OPERATION_ID, model_ref: MODEL_REF};
    const direct = vi.spyOn(api, "directRawFetch")
      .mockResolvedValueOnce(response({error_code: "UZ-API-001", user_message: "Too many requests."}, 429, {"Retry-After": "0"}))
      .mockResolvedValueOnce(response({fleet: FLEET_DETAIL, accepted: {turn_id: TURN_ID}, replayed: false}, 201))
      .mockResolvedValueOnce(response({fleet: {id: "not-a-uuid"}, accepted: {turn_id: TURN_ID}, replayed: false}, 201))
      .mockResolvedValueOnce(new Response("not-json", {status: 201}));
    const proxy = stub();
    try {
      expect(await createFleet(WORKSPACE, body, signal())).toEqual({fleetId: FLEET_ID, turnId: TURN_ID, replayed: false});
      expect(direct).toHaveBeenCalledTimes(2);
      expect(direct.mock.calls[0]?.[0]).toBe(BASE.slice(5));
      expect(direct.mock.calls[0]?.[1]).toMatchObject({method: "POST", body: JSON.stringify(body), redirect: "error"});
      expect(proxy).toEqual([]);
      await expect(createFleet(WORKSPACE, body, signal())).rejects.toMatchObject({status: 502});
      await expect(createFleet(WORKSPACE, body, signal())).rejects.toMatchObject({status: 502});
    } finally {direct.mockRestore();}
  });
});

describe("changing one field of a fleet", () => {
  it.each([{model_ref: MODEL_REF}, {http_egress: "public" as const}, {package_domains: true}])("sends %o with the version read", async (change) => {
    const calls = stub(response({...FLEET_DETAIL, ...change, etag: '"two"'}));
    expect((await changeFleet(WORKSPACE, FLEET_ID, '"one"', change, signal())).etag).toBe('"two"');
    expect(calls[0]?.path).toBe(`${BASE}/${FLEET_ID}`);
    expect(calls[0]?.init).toMatchObject({method: "PATCH", headers: expect.objectContaining({"If-Match": '"one"'})});
    expect(sent(calls[0])).toEqual(change);
  });
  it("leaves the field to the daemon's refusal", async () => {
    stub(response({user_message: "Only a signed-in person can open a fleet's network."}, 403));
    await expect(changeFleet(WORKSPACE, FLEET_ID, '"one"', {http_egress: "public"}, signal())).rejects.toMatchObject({status: 403});
  });
});

describe("the lists beside a fleet's chat", () => {
  it("reads its schedules, triggers, access and repositories", async () => {
    const trigger = {id: TRIGGER_ID, kind: "mention", source: "slack", channel: "C42", created_at: "2026-11-24T10:00:00Z"};
    const accessEntry = {
      restriction_id: null, namespace: "vault", resource_type: "secret", name: "sentry", label: "sentry",
      host: "sentry.io", status: "allowed", pending_gate_id: null, restricted_at: null,
    };
    const repo = {id: REPOSITORY_ID, provider: "github", repository: "org/app", base_branch: "main", created_at: "2026-11-24T10:00:00Z"};
    const calls = stub(
      response(pageOf([SCHEDULE])),
      response({items: [trigger]}),
      response({items: [accessEntry]}),
      response({items: [repo]}),
    );
    expect(await readSchedules(WORKSPACE, FLEET_ID, signal())).toEqual([SCHEDULE]);
    expect(await readTriggers(WORKSPACE, FLEET_ID, signal())).toEqual([trigger]);
    expect(await readAccess(WORKSPACE, FLEET_ID, signal())).toEqual([accessEntry]);
    expect(await readRepositories(WORKSPACE, FLEET_ID, signal())).toEqual([repo]);
    expect(calls.map(call => call.path)).toEqual([
      `${BASE}/${FLEET_ID}/schedules`,
      `${BASE}/${FLEET_ID}/triggers`,
      `${BASE}/${FLEET_ID}/access`,
      `${BASE}/${FLEET_ID}/repositories`,
    ]);
  });
  it("goes on by the cursor when a page of schedules ends early", async () => {
    const later = {...SCHEDULE, schedule_id: "later"};
    const calls = stub(response(pageOf([SCHEDULE], "a")), response(pageOf([], "b")), response(pageOf([later])));
    expect(await readSchedules(WORKSPACE, FLEET_ID, signal())).toEqual([SCHEDULE, later]);
    expect(calls.map(call => call.path)).toEqual(["", "?starting_after=a", "?starting_after=b"].map(query => `${BASE}/${FLEET_ID}/schedules${query}`));
  });
  it("requests core entries on every page and keeps only this fleet's own pins", async () => {
    const owner = signal();
    const calls = stub(
      response({items: [memory("evidence", "core"), memory("shared/+", "core", OTHER_FLEET)], total: 2, next_cursor: `2026-11-24T09:59:00Z:${OTHER_FLEET}:shared/+`}),
      response({items: [memory("note", "note"), memory("links", "core")], total: 2, next_cursor: `2026-11-24T09:58:00Z:${FLEET_ID}:links`}),
      response({items: [], total: 0, next_cursor: null}),
    );
    expect((await readPinnedMemory(WORKSPACE, FLEET_ID, owner)).map(entry => entry.key)).toEqual(["evidence", "links"]);
    const path = `${BASE}/${FLEET_ID}/memories?category=core`;
    expect(calls.map(call => call.path)).toEqual([
      path,
      `${path}&starting_after=2026-11-24T09%3A59%3A00Z%3A${OTHER_FLEET}%3Ashared%2F%2B`,
      `${path}&starting_after=2026-11-24T09%3A58%3A00Z%3A${FLEET_ID}%3Alinks`,
    ]);
    for (const call of calls) expect(call.init.signal).toBe(owner);
  });
  it("rejects a dropped page and retries the filtered list from the beginning", async () => {
    const dropped = new TypeError("connection interrupted");
    const current = memory("current", "core");
    const fetchPage = vi.fn()
      .mockResolvedValueOnce(response({items: [memory("stale", "core")], total: 1, next_cursor: `2026-11-24T09:59:00Z:${FLEET_ID}:stale`}))
      .mockRejectedValueOnce(dropped)
      .mockResolvedValueOnce(response({items: [current], total: 1, next_cursor: null}));
    vi.stubGlobal("fetch", fetchPage);
    await expect(readPinnedMemory(WORKSPACE, FLEET_ID, signal())).rejects.toMatchObject({name: "RequestFailed", status: 502, cause: dropped});
    expect(await readPinnedMemory(WORKSPACE, FLEET_ID, signal())).toEqual([current]);
    const path = `${BASE}/${FLEET_ID}/memories?category=core`;
    expect(fetchPage.mock.calls.map(([url]) => url)).toEqual([path, `${path}&starting_after=2026-11-24T09%3A59%3A00Z%3A${FLEET_ID}%3Astale`, path]);
  });
  it("refuses a memory list that repeats its cursor", async () => {
    stub(response({items: [], total: 0, next_cursor: "same"}), response({items: [], total: 0, next_cursor: "same"}));
    await expect(readPinnedMemory(WORKSPACE, FLEET_ID, signal())).rejects.toThrow("repeated page cursor");
  });
  it("restricts and restores access, removes repositories and triggers, and forgets pinned entries", async () => {
    const restriction = {id: RESTRICTION_ID, namespace: "vault", name: "sentry", created_at: "2026-11-24T10:00:00Z"};
    const calls = stub(
      response(restriction, 201),
      response(null, 204),
      response(null, 204),
      response(null, 204),
      response(null, 204),
    );
    expect(await restrictAccess(WORKSPACE, FLEET_ID, {namespace: "vault", name: "sentry"}, signal())).toEqual(restriction);
    await allowAccess(WORKSPACE, FLEET_ID, RESTRICTION_ID, signal());
    await removeRepository(WORKSPACE, FLEET_ID, REPOSITORY_ID, signal());
    await removeTrigger(WORKSPACE, FLEET_ID, TRIGGER_ID, signal());
    await forgetPinnedMemory(WORKSPACE, FLEET_ID, "links/evidence ✓", signal());
    expect(calls.map(call => [call.init.method, call.path])).toEqual([
      ["POST", `${BASE}/${FLEET_ID}/access-restrictions`],
      ["DELETE", `${BASE}/${FLEET_ID}/access-restrictions/${RESTRICTION_ID}`],
      ["DELETE", `${BASE}/${FLEET_ID}/repositories/${REPOSITORY_ID}`],
      ["DELETE", `${BASE}/${FLEET_ID}/triggers/${TRIGGER_ID}`],
      ["DELETE", `${BASE}/${FLEET_ID}/memories/${encodeURIComponent("links/evidence ✓")}`],
    ]);
  });
  it("keeps a removal the daemon refused a refusal", async () => {
    stub(response({user_message: "Only a signed-in person can remove access."}, 403));
    await expect(allowAccess(WORKSPACE, FLEET_ID, RESTRICTION_ID, signal())).rejects.toMatchObject({status: 403, message: "Only a signed-in person can remove access."});
  });

  it("adds and updates fleet repositories and lists GitHub repositories and branches", async () => {
    const repo = {id: REPOSITORY_ID, provider: "github", repository: "org/app", base_branch: "main", created_at: "2026-11-24T10:00:00Z"};
    const calls = stub(
      response(repo, 201),
      response({...repo, base_branch: "release"}),
      response({connected: true, items: [{full_name: "org/app", default_branch: "main", private: false}], next_cursor: "c2"}),
      response({connected: true, items: [], next_cursor: null}),
      response({default_branch: "main", items: [{name: "main"}, {name: "develop"}], next_cursor: "b2"}),
      response({default_branch: "main", items: [], next_cursor: null}),
    );
    expect(await addRepository(WORKSPACE, FLEET_ID, {provider: "github", repository: "org/app", base_branch: "main"}, signal())).toEqual(repo);
    expect(await updateRepository(WORKSPACE, FLEET_ID, REPOSITORY_ID, {base_branch: "release"}, signal())).toMatchObject({base_branch: "release"});
    expect(await listGithubRepositories(WORKSPACE, {query: "app", cursor: "c1"}, signal())).toMatchObject({connected: true, next_cursor: "c2"});
    expect(await listGithubRepositories(WORKSPACE, {}, signal())).toMatchObject({connected: true, items: []});
    expect(await listGithubBranches(WORKSPACE, "org", "app", "b1", signal())).toMatchObject({default_branch: "main", items: ["main", "develop"]});
    expect(await listGithubBranches(WORKSPACE, "org", "app", undefined, signal())).toMatchObject({items: []});
    expect(calls.map(call => [call.init.method ?? "GET", call.path])).toEqual([
      ["POST", `${BASE}/${FLEET_ID}/repositories`],
      ["PATCH", `${BASE}/${FLEET_ID}/repositories/${REPOSITORY_ID}`],
      ["GET", `/live/v1/tenants/me/apps/github/repositories?workspace_id=${WORKSPACE}&q=app&cursor=c1`],
      ["GET", `/live/v1/tenants/me/apps/github/repositories?workspace_id=${WORKSPACE}`],
      ["GET", `/live/v1/tenants/me/apps/github/repositories/org/app/branches?workspace_id=${WORKSPACE}&cursor=b1`],
      ["GET", `/live/v1/tenants/me/apps/github/repositories/org/app/branches?workspace_id=${WORKSPACE}`],
    ]);
  });
});

describe("direct multipart creation", () => {
  const file = new File(["hi"], "note.txt", {type: "text/plain"});
  const body = {message: "", operation_id: OPERATION_ID, files: [file]};

  it("should start a fleet from a file alone", async () => {
    const api = await import("@/lib/auth/browser-api");
    const direct = vi.spyOn(api, "directFilesFetch").mockResolvedValueOnce(response({fleet: FLEET_DETAIL, accepted: {turn_id: TURN_ID}, replayed: false}, 201));
    const proxy = stub();
    try {
      expect(await createFleet(WORKSPACE, body, signal())).toMatchObject({fleetId: FLEET_ID, turnId: TURN_ID});
      expect(direct).toHaveBeenCalledTimes(1);
      const firstCall = direct.mock.calls[0];
      if (!firstCall) throw new Error("Expected a direct file send");
      const [path, init] = firstCall;
      expect(path).toBe(BASE.slice(5));
      const form = init.body as FormData;
      expect(JSON.parse(await (form.get("request") as Blob).text())).toEqual({message: "", operation_id: OPERATION_ID});
      expect((form.get("file") as File).name).toBe(file.name);
      expect(proxy).toEqual([]);
    } finally {direct.mockRestore();}
  });

  it("never sends files through the proxy when direct access is unavailable or refused", async () => {
    const api = await import("@/lib/auth/browser-api");
    const direct = vi.spyOn(api, "directFilesFetch").mockResolvedValueOnce(null)
      .mockResolvedValueOnce(response({user_message: "Configure upload storage"}, 503, {"Retry-After": "0"}))
      .mockResolvedValueOnce(response({user_message: "Configure upload storage"}, 503, {"Retry-After": "0"}))
      .mockResolvedValueOnce(new Response("offline", {status: 503, headers: {"Retry-After": "0"}}))
      .mockResolvedValueOnce(new Response("offline", {status: 503, headers: {"Retry-After": "0"}}))
      .mockResolvedValueOnce(response({detail: "Uploaded file exceeds the 20 MiB limit", error_code: "UZ-REQ-002"}, 413));
    const proxy = stub();
    try {
      await expect(createFleet(WORKSPACE, body, signal())).rejects.toMatchObject({status: 400});
      await expect(createFleet(WORKSPACE, body, signal())).rejects.toThrow("Configure upload storage");
      await expect(createFleet(WORKSPACE, body, signal())).rejects.toThrow("HTTP 503");
      await expect(createFleet(WORKSPACE, body, signal())).rejects.toMatchObject({status: 413, message: "Uploaded file exceeds the 20 MiB limit"});
      const controller = new AbortController();
      controller.abort();
      direct.mockResolvedValueOnce(null);
      await expect(createFleet(WORKSPACE, body, controller.signal)).rejects.toMatchObject({name: "AbortError"});
      expect(proxy).toEqual([]);
    } finally {direct.mockRestore();}
  });

  it.each([
    ["429 UZ-API-001", response({error_code: "UZ-API-001", user_message: "Too many requests."}, 429, {"Retry-After": "0"})],
    ["502", new Response("bad gateway", {status: 502, headers: {"Retry-After": "0"}})],
    ["503", new Response("unavailable", {status: 503, headers: {"Retry-After": "0"}})],
    ["504", new Response("gateway timeout", {status: 504, headers: {"Retry-After": "0"}})],
  ])("retries direct multipart creation once on %s and succeeds on replay", async (_label, transient) => {
    const api = await import("@/lib/auth/browser-api");
    const direct = vi.spyOn(api, "directFilesFetch")
      .mockResolvedValueOnce(transient)
      .mockResolvedValueOnce(response({fleet: FLEET_DETAIL, accepted: {turn_id: TURN_ID}, replayed: true}, 200));
    try {
      expect(await createFleet(WORKSPACE, body, signal())).toEqual({fleetId: FLEET_ID, turnId: TURN_ID, replayed: true});
      expect(direct).toHaveBeenCalledTimes(2);
    } finally {direct.mockRestore();}
  });

  it("does not retry multipart creation when 429 carries another code or a Retry-After past the ceiling", async () => {
    const api = await import("@/lib/auth/browser-api");
    const direct = vi.spyOn(api, "directFilesFetch")
      .mockResolvedValueOnce(response({error_code: "UZ-QUOTA-001", user_message: "Quota exhausted."}, 429, {"Retry-After": "0"}))
      .mockResolvedValueOnce(response({error_code: "UZ-API-001", user_message: "Too many requests."}, 429, {"Retry-After": "120"}));
    try {
      await expect(createFleet(WORKSPACE, body, signal())).rejects.toMatchObject({status: 429, code: "UZ-QUOTA-001"});
      await expect(createFleet(WORKSPACE, body, signal())).rejects.toMatchObject({status: 429, code: "UZ-API-001"});
      expect(direct).toHaveBeenCalledTimes(2);
    } finally {direct.mockRestore();}
  });
});
