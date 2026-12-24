import { describe, expect, it } from "vitest";
import { buildSignInUrl, CLERK_DEV_BROWSER_JWT_PARAM, SIGN_IN_PATH, signInPath } from "./sign-in-redirect";

describe("buildSignInUrl", () => {
  const ORIGIN = "https://app-dev.agentsfleet.net";

  it("points at the embedded sign-in page on the request origin", () => {
    const url = new URL(buildSignInUrl(`${ORIGIN}/w/ws_1/fleets`, "/w/ws_1/fleets"));
    expect(url.origin).toBe(ORIGIN);
    expect(url.pathname).toBe(SIGN_IN_PATH);
  });

  it("carries the intended destination on redirect_url so a deep-link survives sign-in", () => {
    const url = new URL(buildSignInUrl(`${ORIGIN}/w/ws_1/fleets`, "/w/ws_1/fleets"));
    // Read via URL API (not the raw string) so the assertion is encoding-agnostic.
    expect(url.searchParams.get("redirect_url")).toBe("/w/ws_1/fleets");
  });

  it("passes an already-encoded query string through verbatim (no decode, no double-encode)", () => {
    // `request.nextUrl.search` arrives percent-encoded; the setter must store it
    // as-is so `<SignIn>` gets back the exact string it can navigate to.
    const encoded = "/w/ws_1/fleets?tab=events&q=a%20b";
    const url = new URL(buildSignInUrl(`${ORIGIN}/w/ws_1/fleets`, encoded));
    expect(url.searchParams.get("redirect_url")).toBe(encoded);
  });

  it("handles the dashboard root as a destination", () => {
    const url = new URL(buildSignInUrl(`${ORIGIN}/`, "/"));
    expect(url.pathname).toBe(SIGN_IN_PATH);
    expect(url.searchParams.get("redirect_url")).toBe("/");
  });

  // Open-redirect guard: a completed sign-in must never be steerable off-origin
  // via a crafted request path.
  it.each([
    ["protocol-relative authority", "//evil.example/path"],
    ["backslash-tricked authority", "/\\evil.example/path"],
    ["mixed slash-backslash authority", "/\\/evil.example"],
    ["non-absolute path", "evil.example"],
    ["scheme-relative-ish", "///evil.example"],
  ])("collapses a %s destination to root", (_label, hostile) => {
    const url = new URL(buildSignInUrl(`${ORIGIN}/`, hostile));
    expect(url.searchParams.get("redirect_url")).toBe("/");
  });

  it("still keeps a legitimate deep link with a single leading slash", () => {
    const url = new URL(buildSignInUrl(`${ORIGIN}/`, "/w/ws_1/fleets/f_9"));
    expect(url.searchParams.get("redirect_url")).toBe("/w/ws_1/fleets/f_9");
  });

  it("collapses tab-stripped cross-origin and malformed authority tricks to root", () => {
    expect(new URL(buildSignInUrl(`${ORIGIN}/`, "/\t/evil.example/path")).searchParams.get("redirect_url")).toBe("/");
    expect(new URL(buildSignInUrl(`${ORIGIN}/`, "/\t//[")).searchParams.get("redirect_url")).toBe("/");
  });

  it("strips Clerk's transient dev-browser token from redirect_url while preserving OAuth query parameters", () => {
    const consentWithDevJwt = `/oauth/consent?${CLERK_DEV_BROWSER_JWT_PARAM}=dvb_123&client_id=Ky3rjdwV1MnwI7wU&state=abc#allow`;
    const url = new URL(buildSignInUrl(`${ORIGIN}${consentWithDevJwt}`, consentWithDevJwt));
    expect(url.searchParams.get("redirect_url")).toBe("/oauth/consent?client_id=Ky3rjdwV1MnwI7wU&state=abc#allow");

    const onlyDevJwt = `/oauth/consent?${CLERK_DEV_BROWSER_JWT_PARAM}=dvb_123`;
    const bare = new URL(buildSignInUrl(`${ORIGIN}${onlyDevJwt}`, onlyDevJwt));
    expect(bare.searchParams.get("redirect_url")).toBe("/oauth/consent");
  });
});

describe("signInPath", () => {
  it("is the same destination as a same-origin path, guarded the same way", () => {
    expect(signInPath("/w/ws_1/fleets/f_1")).toBe(`${SIGN_IN_PATH}?redirect_url=%2Fw%2Fws_1%2Ffleets%2Ff_1`);
    expect(signInPath("//evil.example")).toBe(`${SIGN_IN_PATH}?redirect_url=%2F`);
  });
});
