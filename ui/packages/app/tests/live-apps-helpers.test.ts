// @vitest-environment node
import { afterEach, describe, expect, it, vi } from "vitest";
import { z } from "zod";
import {
  extractJiraCommentText,
  FORGED_WEBHOOK_CASES,
  JiraCommentBodySchema,
  parseJsonSafe,
  SIGNATURE_INVALID,
  SIGNATURE_UNCONFIGURED,
  sortedEvents,
  turnMarker,
  wakeForSource,
} from "./e2e/acceptance/fixtures/live-apps";
import { callJira, callLinear, callZoho, optionalVariable, requiredVariables } from "./e2e/acceptance/fixtures/live-services";
import { PRIME_FLEET, primeFleet, proofs } from "./e2e/acceptance/fixtures/prime-fleets";

describe("live-apps acceptance helpers", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("declares all five connector wakes and nine proofs in envoy.json", () => {
    const fixture = primeFleet(PRIME_FLEET.liveConnectors);
    expect(proofs(fixture, 9)(7)).toContain("Pushover");
    expect(proofs(fixture, 9)(8)).toContain("Forged Slack, GitHub, Linear, Jira, and Zoho");
    expect(sortedEvents(wakeForSource(fixture, "app_event", "github").events)).toEqual(["issue_comment", "pull_request"]);
    expect(wakeForSource(fixture, "mention", "slack").source).toBe("slack");
    expect(sortedEvents(wakeForSource(fixture, "app_event", "linear").events)).toEqual(["Comment", "Issue"]);
    expect(sortedEvents(wakeForSource(fixture, "app_event", "jira").events)).toEqual(["comment_created", "issue_created"]);
    expect(sortedEvents(wakeForSource(fixture, "app_event", "zoho").events)).toEqual(["Ticket_Add", "Ticket_Thread_Add"]);
    expect(sortedEvents(null)).toEqual([]);
    expect(() => wakeForSource(fixture, "app_event", "unknown")).toThrow("wakes on no app_event for source unknown");
  });

  it("formats turn markers, parses Jira comment bodies, and pins all five forged-webhook routes", () => {
    expect(turnMarker("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e9f")).toBe("<!-- agentsfleet:turn:01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e9f -->");
    expect(parseJsonSafe('{"ok":true}')).toEqual({ok: true});
    expect(parseJsonSafe("not-json")).toBeNull();
    expect(extractJiraCommentText(JiraCommentBodySchema.parse("plain reply"))).toBe("plain reply");
    expect(extractJiraCommentText(JiraCommentBodySchema.parse({
      content: [{content: [{text: "hello "}, {text: "world"}]}],
    }))).toBe("hello world");
    expect(FORGED_WEBHOOK_CASES.map((entry) => [entry.provider, entry.path])).toEqual([
      ["slack", "/v1/apps/slack/events"],
      ["github", "/v1/apps/github/events"],
      ["linear", "/v1/apps/linear/events"],
      ["jira", "/v1/apps/jira/events"],
      ["zoho", "/v1/apps/zoho/events"],
    ]);
    for (const probe of FORGED_WEBHOOK_CASES) {
      const req = probe.buildRequest(1_767_225_600);
      expect(req.body.length).toBeGreaterThan(0);
      expect(probe.allowedErrorCodes).toContain(SIGNATURE_INVALID);
      if (probe.provider === "linear" || probe.provider === "jira" || probe.provider === "zoho") {
        expect(probe.allowedErrorCodes).toContain(SIGNATURE_UNCONFIGURED);
      }
    }
  });

  it("fails closed on absent required env vars and handles unset, blank, and padded optional env vars", () => {
    expect(() => requiredVariables(["ACCEPTANCE_LINEAR_API_KEY_MISSING_TEST", "ACCEPTANCE_JIRA_API_TOKEN_MISSING_TEST"]))
      .toThrow(/^ACCEPTANCE_LINEAR_API_KEY_MISSING_TEST, ACCEPTANCE_JIRA_API_TOKEN_MISSING_TEST are not set;/u);
    const key = "ACCEPTANCE_ZOHO_API_BASE_OPTIONAL_TEST";
    const prior = process.env[key];
    try {
      delete process.env[key];
      expect(optionalVariable(key, "https://desk.zoho.com")).toBe("https://desk.zoho.com");
      process.env[key] = "   ";
      expect(optionalVariable(key, "https://desk.zoho.com")).toBe("https://desk.zoho.com");
      process.env[key] = "  https://desk.zoho.eu  ";
      expect(optionalVariable(key, "https://desk.zoho.com")).toBe("https://desk.zoho.eu");
    } finally {
      if (prior === undefined) delete process.env[key];
      else process.env[key] = prior;
    }
  });

  it("validates Linear GraphQL calls, sends auth/timeout, and redacts keys on error", async () => {
    const fetchMock = vi.spyOn(globalThis, "fetch");
    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({data: {ok: true}}), {status: 200}));
    await expect(callLinear("lin-secret", "query { viewer { id } }", {}, z.object({ok: z.boolean()}))).resolves.toEqual({ok: true});
    const [url, init] = fetchMock.mock.calls[0] ?? [];
    expect(url).toBe("https://api.linear.app/graphql");
    expect(new Headers(init?.headers).get("Authorization")).toBe("lin-secret");
    expect(init?.signal).toBeInstanceOf(AbortSignal);

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({errors: [{message: "Unauthorized"}]}), {status: 200}));
    const gqlErr = await captureError(callLinear("lin-secret", "query { viewer { id } }", {}, z.object({})));
    expect(gqlErr.message).toBe("Linear GraphQL error: Unauthorized");
    expect(gqlErr.message).not.toContain("lin-secret");

    fetchMock.mockResolvedValueOnce(new Response("down", {status: 503}));
    const httpErr = await captureError(callLinear("lin-secret", "query { viewer { id } }", {}, z.object({})));
    expect(httpErr.message).toBe("Linear answered 503");
    expect(httpErr.message).not.toContain("lin-secret");
  });

  it("validates Jira and Zoho REST 200, 204, schema, and error paths without leaking secrets", async () => {
    const fetchMock = vi.spyOn(globalThis, "fetch");
    const jira = {siteUrl: "https://acme.atlassian.net/", email: "bot@acme.test", apiToken: "jira-secret"};
    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({id: "1", key: "OPS-1"}), {status: 200}));
    await expect(callJira(jira, "POST", "/issue", z.object({id: z.string(), key: z.string()}), {})).resolves.toEqual({id: "1", key: "OPS-1"});
    expect(fetchMock.mock.calls[0]?.[0]).toBe("https://acme.atlassian.net/rest/api/3/issue");
    expect(fetchMock.mock.calls[0]?.[1]?.signal).toBeInstanceOf(AbortSignal);

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({wrong: true}), {status: 200}));
    const jiraSchemaErr = await captureError(callJira(jira, "GET", "/issue/OPS-1", z.object({key: z.string()})));
    expect(jiraSchemaErr).toBeInstanceOf(z.ZodError);
    if (jiraSchemaErr instanceof z.ZodError) expect(jiraSchemaErr.issues[0]?.path).toEqual(["key"]);

    fetchMock.mockResolvedValueOnce(new Response(null, {status: 204}));
    await expect(callJira(jira, "DELETE", "/issue/OPS-1", z.null())).resolves.toBeNull();

    fetchMock.mockResolvedValueOnce(new Response("nope", {status: 403}));
    const jiraErr = await captureError(callJira(jira, "GET", "/issue/OPS-1", z.unknown()));
    expect(jiraErr.message).toBe("Jira answered 403 to GET /issue/OPS-1");
    expect(jiraErr.message).not.toContain("jira-secret");

    const zoho = {apiBase: "https://desk.zoho.com/", accessToken: "zoho-secret", orgId: "42"};
    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({id: "9001"}), {status: 200}));
    await expect(callZoho(zoho, "POST", "/tickets", z.object({id: z.string()}), {})).resolves.toEqual({id: "9001"});
    const [zohoUrl, zohoInit] = fetchMock.mock.calls[4] ?? [];
    expect(zohoUrl).toBe("https://desk.zoho.com/api/v1/tickets");
    expect(new Headers(zohoInit?.headers).get("orgId")).toBe("42");
    expect(new Headers(zohoInit?.headers).get("Authorization")).toBe("Zoho-oauthtoken zoho-secret");

    fetchMock.mockResolvedValueOnce(new Response(JSON.stringify({bad: true}), {status: 200}));
    const zohoSchemaErr = await captureError(callZoho(zoho, "GET", "/tickets/9001", z.object({id: z.string()})));
    expect(zohoSchemaErr).toBeInstanceOf(z.ZodError);
    if (zohoSchemaErr instanceof z.ZodError) expect(zohoSchemaErr.issues[0]?.path).toEqual(["id"]);

    fetchMock.mockResolvedValueOnce(new Response(null, {status: 204}));
    await expect(callZoho(zoho, "GET", "/tickets/1/comments", z.null())).resolves.toBeNull();

    fetchMock.mockResolvedValueOnce(new Response("bad", {status: 502}));
    const zohoErr = await captureError(callZoho(zoho, "POST", "/tickets", z.unknown(), {}));
    expect(zohoErr.message).toBe("Zoho Desk answered 502 to POST /tickets");
    expect(zohoErr.message).not.toContain("zoho-secret");
  });
});

async function captureError(promise: Promise<unknown>): Promise<Error> {
  try {
    await promise;
  } catch (err: unknown) {
    if (err instanceof Error) return err;
    throw new Error(`expected Error rejection, received ${String(err)}`);
  }
  throw new Error("expected promise to reject");
}
