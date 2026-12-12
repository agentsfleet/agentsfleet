import { describe, test, expect } from "bun:test";
import {
  requireAuth,
  unboundTarget,
  guardCommand,
  AUTH_FAIL_MESSAGE,
  UNBOUND_FAIL_MESSAGE,
} from "../src/program/auth-guard.ts";

const OIDC_TOKEN = "eyJhbGciOiJSUzI1NiJ9.eyJzdWIiOiJ1c2VyX2d1YXJkIn0.guard_sig";

describe("requireAuth", () => {
  test("token present returns ok", () => {
    const result = requireAuth({ token: "header.payload.sig", apiKey: null });
    expect(result.ok).toBe(true);
  });

  test("API key present returns ok", () => {
    const result = requireAuth({ token: null, apiKey: "sk-test-123" });
    expect(result.ok).toBe(true);
  });

  test("both present returns ok", () => {
    const result = requireAuth({ token: "tok", apiKey: "key" });
    expect(result.ok).toBe(true);
  });

  test("neither present returns fail", () => {
    const result = requireAuth({ token: null, apiKey: null });
    expect(result.ok).toBe(false);
  });

  test("empty strings treated as falsy", () => {
    const result = requireAuth({ token: "", apiKey: "" });
    expect(result.ok).toBe(false);
  });

  test("AUTH_FAIL_MESSAGE contains login instruction", () => {
    expect(AUTH_FAIL_MESSAGE).toContain("agentsfleet login");
  });
});

// The one case that would otherwise be a guess: no stored deployment AND no
// named target, so the ladder falls to the production default and reaches it
// in silence.
describe("unboundTarget", () => {
  test("test_unbound_credential_refused_when_target_is_inferred", () => {
    const refusal = unboundTarget({
      token: OIDC_TOKEN,
      apiKey: null,
      apiUrl: "https://api.agentsfleet.net",
      storedApiUrl: null,
      targetIsExplicit: false,
    });
    expect(refusal).not.toBeNull();
    expect(refusal).toContain("--api");
    expect(refusal).toContain("AGENTSFLEET_API_URL");
    expect(refusal).toContain("agentsfleet login");
  });

  test("a named target always wins — the operator said where to go", () => {
    expect(
      unboundTarget({
        token: OIDC_TOKEN,
        apiKey: null,
        apiUrl: "https://api.agentsfleet.net",
        storedApiUrl: null,
        targetIsExplicit: true,
      }),
    ).toBeNull();
  });

  test("a stored deployment IS what the ladder resolved, so it cannot disagree", () => {
    expect(
      unboundTarget({
        token: OIDC_TOKEN,
        apiKey: null,
        apiUrl: "https://api-dev.agentsfleet.net",
        storedApiUrl: "https://api-dev.agentsfleet.net",
        targetIsExplicit: false,
      }),
    ).toBeNull();
  });

  test("env API key is the credential in play, so the stored one is not judged", () => {
    expect(
      unboundTarget({
        token: OIDC_TOKEN,
        apiKey: "ak_service_key",
        apiUrl: "https://api.agentsfleet.net",
        storedApiUrl: null,
        targetIsExplicit: false,
      }),
    ).toBeNull();
  });

  test("no credential at all is not this guard's business", () => {
    expect(
      unboundTarget({
        token: null,
        apiKey: null,
        apiUrl: "https://api.agentsfleet.net",
        storedApiUrl: null,
        targetIsExplicit: false,
      }),
    ).toBeNull();
  });
});

// The composed policy — each refusal is a stable contract (errorCode +
// errorCode + message), pinned here rather than left to incidental
// coverage through command suites.
describe("guardCommand", () => {
  const API_URL = "https://api.agentsfleet.net";

  test("an exempt root passes with no credential at all", () => {
    expect(
      guardCommand("login", { token: null, apiKey: null, apiUrl: API_URL }),
    ).toBeNull();
  });

  test("no credential refuses with the AUTH_REQUIRED contract", () => {
    expect(
      guardCommand("list", { token: null, apiKey: null, apiUrl: API_URL }),
    ).toEqual({
      errorCode: "AUTH_REQUIRED",
      message: AUTH_FAIL_MESSAGE,
    });
  });

  test("a deployment-exempt root passes authed even when unbound", () => {
    expect(
      guardCommand("doctor", {
        token: OIDC_TOKEN,
        apiKey: null,
        apiUrl: API_URL,
        storedApiUrl: null,
        targetIsExplicit: false,
      }),
    ).toBeNull();
  });

  test("an unbound stored credential at an inferred target refuses with the DEPLOYMENT_UNKNOWN contract", () => {
    expect(
      guardCommand("list", {
        token: OIDC_TOKEN,
        apiKey: null,
        apiUrl: API_URL,
        storedApiUrl: null,
        targetIsExplicit: false,
      }),
    ).toEqual({
      errorCode: "DEPLOYMENT_UNKNOWN",
      message: UNBOUND_FAIL_MESSAGE,
    });
  });

  test("a bound credential passes: the stored deployment is the target", () => {
    expect(
      guardCommand("list", {
        token: OIDC_TOKEN,
        apiKey: null,
        apiUrl: API_URL,
        storedApiUrl: API_URL,
        targetIsExplicit: false,
      }),
    ).toBeNull();
  });
});
