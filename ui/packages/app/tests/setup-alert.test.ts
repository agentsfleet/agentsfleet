// @vitest-environment node
import { afterEach, describe, expect, it, vi } from "vitest";
import { z } from "zod";
import { EVENTS } from "../lib/analytics/events";
import { clientWithGroups, loadDeferredModule, loadModule, loadReadyModule } from "./helpers/posthog";

vi.mock("posthog-js/dist/extension-bundles", () => ({ AnalyticsExtensions: {autocapture: class {}} }));

const Report = z.object({batch: z.tuple([z.looseObject({uuid: z.uuidv7()})])});

function parseReport(init?: RequestInit) {
  if (typeof init?.body !== "string") throw new Error("Expected JSON setup report");
  return Report.parse(JSON.parse(init.body));
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

describe("PostHog signup handoff", () => {
  async function setup() {
    const client = {...clientWithGroups(), has_opted_out_capturing: vi.fn().mockReturnValue(false)};
    const {mod} = await loadReadyModule({client, pathname: "/"});
    const network = vi.fn<typeof fetch>();
    vi.stubGlobal("fetch", network);
    const {setupAlert} = await import("../lib/analytics/setup-alert");
    const alert = setupAlert("user_opening", 90_000);
    const send = () => alert(new AbortController().signal);
    mod.identifyAnalyticsUser({id: "user_opening"});
    return {mod, network, client, send};
  }

  it("skips a report when the deployment has no analytics key", async () => {
    const {mod} = await loadModule();
    await mod.initAnalytics();
    const network = vi.fn<typeof fetch>();
    vi.stubGlobal("fetch", network);
    const {setupAlert} = await import("../lib/analytics/setup-alert");
    expect(await setupAlert("user_opening", 90_000)(new AbortController().signal)).toBe("stop");
    expect(network).not.toHaveBeenCalled();
  });

  it("waits for identity and consent when the client is still loading", async () => {
    vi.stubGlobal("requestIdleCallback", (ready: () => void) => ready());
    const {mod, finishImport} = await loadDeferredModule({pathname: "/"});
    const network = vi.fn<typeof fetch>().mockResolvedValue(new Response(null, {status: 503}));
    vi.stubGlobal("fetch", network);
    const {setupAlert} = await import("../lib/analytics/setup-alert");
    const send = setupAlert("user_opening", 90_000);
    const signal = new AbortController().signal;
    mod.identifyAnalyticsUser({id: "user_opening"});
    expect(await send(signal)).toBe(0);
    expect(network).not.toHaveBeenCalled();
    await finishImport();
    expect(await send(signal)).toBe(0);
    expect(network).toHaveBeenCalledTimes(1);
  });

  it("honors an HTTP date, ignores a malformed delay and retries a broken receipt stream", async () => {
    const {network, send} = await setup();
    const now = Date.parse("2026-12-29T00:00:00Z");
    const clock = vi.spyOn(Date, "now").mockReturnValue(now);
    try {
      const later = new Date(now + 65_000).toUTCString();
      const reset = new TypeError("connection reset");
      const interrupted = new Response(new ReadableStream({start(controller) {
        controller.error(reset);
      }}));
      network.mockResolvedValueOnce(new Response(null, {status: 503, headers: {"Retry-After": later}}))
        .mockResolvedValueOnce(new Response(null, {status: 429, headers: {"Retry-After": "later"}}))
        .mockResolvedValueOnce(interrupted);
      expect(await send()).toBe(65_000);
      expect(await send()).toBe(0);
      await expect(send()).rejects.toBe(reset);
    } finally {
      clock.mockRestore();
    }
  });

  it("sends the wait and signed-in identity, keeps email on the person and reuses both IDs on retry", async () => {
    const {mod, network, client, send} = await setup();
    const person = {id: "user_opening", email: "setup@example.test"};
    mod.identifyAnalyticsUser(person);
    mod.identifyAnalyticsUser(person);
    expect(client.setPersonProperties).toHaveBeenCalledExactlyOnceWith({email: person.email});
    const offline = new TypeError("offline");
    network.mockRejectedValueOnce(offline);
    await expect(send()).rejects.toBe(offline);
    const request = network.mock.calls[0];
    if (!request) throw new Error("Missing setup report");
    const [path, init] = request;
    expect(path).toBe("https://us.i.posthog.com/i/v1/analytics/events");
    expect(init).toMatchObject({redirect: "error", credentials: "omit", referrerPolicy: "no-referrer"});
    const headers = new Headers(init?.headers);
    expect(headers.get("PostHog-Attempt")).toBe("1");
    expect(headers.get("PostHog-Request-Id")).toBeTruthy();
    const body = parseReport(init);
    const uuid = body.batch[0].uuid;
    expect(body.batch).toEqual([{uuid, timestamp: expect.any(String), event: EVENTS.workspace_setup_stalled,
      distinct_id: person.id, properties: {wait_ms: 90_000}}]);
    expect(JSON.stringify(init)).not.toContain(person.email);
    network.mockResolvedValueOnce(Response.json({results: {[uuid]: {result: "retry"}}}));
    expect(await send()).toBe(0);
    network.mockResolvedValueOnce(Response.json({results: {[uuid]: {result: "ok"}}}));
    expect(await send()).toBe("accepted");
    const retry = network.mock.calls.at(-1)?.[1];
    expect(retry?.body).toBe(init?.body);
    expect(new Headers(retry?.headers).get("PostHog-Request-Id")).toBe(headers.get("PostHog-Request-Id"));
    expect(new Headers(retry?.headers).get("PostHog-Attempt")).toBe("3");
    expect(client.capture).not.toHaveBeenCalled();
  });

  it("requires the receipt for this event, handles quota and respects the provider's retry delay", async () => {
    const {network, send} = await setup();
    network.mockResolvedValueOnce(new Response(""))
      .mockResolvedValueOnce(Response.json({results: {other: {result: "ok"}}}))
      .mockResolvedValueOnce(Response.json({status: 1}))
      .mockResolvedValueOnce(new Response(null, {status: 402}))
      .mockResolvedValueOnce(new Response(null, {status: 429, headers: {"Retry-After": "75"}}))
      .mockResolvedValueOnce(new Response(null, {status: 503}));
    for (const expected of ["stop", "stop", "stop", "stop", 75_000, 0]) expect(await send()).toBe(expected);
  });

  it("withholds the email promise without a contact, on a dropped event, or after identity changes", async () => {
    const {mod, network, client, send} = await setup();
    const receipt = (result: string, details?: string) => network.mockImplementationOnce((_url, init) => {
      const body = parseReport(init);
      return Promise.resolve(Response.json({results: {[body.batch[0].uuid]: {result, details}}}));
    });
    receipt("ok");
    expect(await send()).toBe("stop");
    mod.identifyAnalyticsUser({id: "user_opening", email: "ready@example.test"});
    for (const result of ["drop", "warning", "ok"]) {
      receipt(result, "person_processing_disabled");
      expect(await send()).toBe("stop");
    }
    receipt("ok");
    const removed = send();
    mod.identifyAnalyticsUser({id: "user_opening", email: null});
    expect(await removed).toBe("stop");
    expect(client.setPersonProperties).toHaveBeenCalledTimes(1);
    mod.identifyAnalyticsUser({id: "user_opening", email: "new@example.test"});
    receipt("ok");
    const response = send();
    mod.resetAnalyticsIdentity();
    expect(await response).toBe("stop");
  });

  it("keeps the workspace check running when this browser cannot name the report", async () => {
    vi.doMock("uuid", () => ({v7: () => { throw new Error("missing secure random generator"); }}));
    try {
      const {network, send} = await setup();
      expect(await send()).toBe("stop");
      expect(network).not.toHaveBeenCalled();
    } finally {
      vi.doUnmock("uuid");
    }
  });

  it("drops attempts after opt-out, account switches or sign-out", async () => {
    const {mod, network, client, send} = await setup();
    client.has_opted_out_capturing.mockReturnValueOnce(true);
    expect(await send()).toBe("stop");
    mod.identifyAnalyticsUser({id: "somebody_else"});
    expect(await send()).toBe("stop");
    mod.resetAnalyticsIdentity();
    expect(await send()).toBe("stop");
    expect(network).not.toHaveBeenCalled();
  });
});
