// @vitest-environment node
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ClerkRequestError } from "./e2e/acceptance/fixtures/clerk-request";
import { diagnoseApiError } from "./e2e/acceptance/fixtures/preflight";
import { FIXTURE_KEY } from "./e2e/acceptance/fixtures/constants";
import { mintFixtures, provisionFixture } from "./e2e/acceptance/global-setup";

const regular = { key: FIXTURE_KEY.regular, clerkUserId: "user_example", email: "user@example.org", password: "unused" };
const admin = { ...regular, key: FIXTURE_KEY.admin };
const operator = { ...regular, key: FIXTURE_KEY.operator };

function fixtureResponse(url: string): Response {
  if (url.endsWith("/identity-events/clerk")) return Response.json({ created: false, workspace_id: "workspace_example" });
  if (url.includes("/users/")) return Response.json({ public_metadata: { tenant_id: "tenant", scopes: ["workspace:admin"] } });
  if (url.endsWith("/sessions")) return Response.json({ id: "session_example" });
  if (url.endsWith("/tokens")) return Response.json({ jwt: "fixture_token" });
  return Response.json({});
}

beforeEach(() => {
  vi.stubEnv("NEXT_PUBLIC_API_URL", "https://example.org");
  vi.stubEnv("CLERK_WEBHOOK_SECRET", "fixture");
  vi.stubEnv("CLERK_SECRET_KEY", "fixture");
});

afterEach(() => {
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
});

it("omits the session ID and response when Clerk refuses to refresh the session", () => {
  const refused = new ClerkRequestError("POST", "/sessions/session_example/tokens", 403, "private response");
  expect(diagnoseApiError(refused, "global setup")).toMatchObject({
    name: "ReleasePreflightError", message: "[release-preflight] global setup failed: Clerk returned HTTP 403",
  });
});

it("hides the lookup email and Clerk response when provisioning fails", async () => {
  vi.stubGlobal("fetch", async () => new Response("private provisioning response", { status: 403 }));
  await expect(provisionFixture(regular)).rejects.toMatchObject({
    name: "Error", message: "Fixture setup failed: regular Clerk provisioning (HTTP 403)",
  });
});

it("keeps the minted session when setup succeeds", async () => {
  const http = vi.fn(async (url: string) => fixtureResponse(url));
  vi.stubGlobal("fetch", http);
  await expect(mintFixtures([regular])).resolves.toEqual([{ ...regular, sessionId: "session_example", sessionJwt: "fixture_token" }]);
  expect(http.mock.calls.some(([url]) => url.endsWith("/revoke"))).toBe(false);
});

it("reports each failed bootstrap without private details and revokes the successful fixture", async () => {
  const http = vi.fn(async (url: string) => fixtureResponse(url))
    .mockRejectedValueOnce(new TypeError(regular.email, { cause: { code: "ENOTFOUND" } }))
    .mockResolvedValueOnce(new Response("private response", { status: 503 }));
  vi.stubGlobal("fetch", http);
  await expect(mintFixtures([regular, admin, operator])).rejects.toMatchObject({
    name: "Error", message: "Fixture setup failed: regular tenant bootstrap (ENOTFOUND), admin tenant bootstrap (HTTP 503)",
  });
  expect(http.mock.calls.filter(([url]) => url.endsWith("/session_example/revoke"))).toHaveLength(1);
});

it("names the fixture whose revocation failed and hides unknown codes", async () => {
  vi.stubGlobal("fetch", vi.fn(async (url: string) =>
    url.endsWith("/revoke") ? new Response("private cleanup error", { status: 403 }) : fixtureResponse(url),
  ).mockRejectedValueOnce({ code: regular.email }));
  await expect(mintFixtures([regular, admin])).rejects.toMatchObject({
    name: "Error", message: "Fixture setup failed: regular tenant bootstrap, admin session revocation failed",
  });
});

it("reports a failed token mint and failed revocation without echoing Clerk paths or bodies", async () => {
  vi.stubGlobal("fetch", async (url: string) => {
    if (url.endsWith("/tokens")) return new Response("private token error", { status: 403 });
    if (url.endsWith("/revoke")) return new Response("private cleanup error", { status: 500 });
    return fixtureResponse(url);
  });
  await expect(mintFixtures([admin])).rejects.toMatchObject({
    name: "Error", message: "Fixture setup failed: admin session mint (HTTP 403), admin session revocation failed",
  });
});

it.each(["ENOTFOUND", "EAI_AGAIN", "ECONNREFUSED", "ECONNRESET", "ETIMEDOUT"])(
  "recognizes %s wrapped by Clerk during metadata setup", async code => {
    vi.stubGlobal("fetch", async (url: string) => {
      if (url.endsWith("/metadata")) throw new TypeError(regular.email, { cause: { code } });
      return fixtureResponse(url);
    });
    await expect(mintFixtures([regular])).rejects.toMatchObject({
      name: "Error", message: `Fixture setup failed: regular Clerk metadata (${code})`,
    });
  },
);
