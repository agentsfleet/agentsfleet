import { describe, expect, it } from "bun:test";

import { gotoWithSecret } from "./browser.ts";

class NavigationTimeout extends Error {}

// A one-time sign-in ticket in a public CI log signs in as the fixture user
// until it expires, so these checks pin that every failed navigation hides it.
const TICKET = "fixture-sign-in-ticket.body_x";
const PORTAL_ORIGIN = "https://portal.example.test";
const SIGN_IN_URL = `${PORTAL_ORIGIN}/sign-in?__clerk_ticket=${TICKET}`;
// Percent-encoding and form-encoding change these characters, and differently.
const ENCODED_SECRET = "base64/secret+padding== a~b!c(d)'e";
const TIMEOUT_MS = 1_000;

async function failureOf(navigation: (url: string) => unknown, url = SIGN_IN_URL, secret = TICKET): Promise<Error> {
  const page = {
    goto: async (target: string): Promise<null> => {
      throw navigation(target);
    },
  };
  try {
    await gotoWithSecret(page, url, secret, TIMEOUT_MS);
  } catch (error: unknown) {
    if (error instanceof Error) return error;
    throw new Error(`expected an Error, got ${String(error)}`);
  }
  throw new Error("expected the navigation to fail");
}

describe("gotoWithSecret", () => {
  it("keeps the ticket out of a timed-out navigation and keeps the error's class", async () => {
    const failure = await failureOf((url) =>
      new NavigationTimeout(`page.goto: Timeout ${TIMEOUT_MS}ms exceeded.\nCall log:\n  - navigating to "${url}"`));
    expect(failure).toBeInstanceOf(NavigationTimeout);
    expect(failure.message).toContain("[REDACTED]");
    expect(failure.message).not.toContain(TICKET);
    expect(failure.stack ?? "").not.toContain(TICKET);
  });

  it("keeps a percent-encoded secret out of a network failure", async () => {
    const url = `${PORTAL_ORIGIN}/sign-in?__clerk_ticket=${encodeURIComponent(ENCODED_SECRET)}`;
    const failure = await failureOf((target) => new Error(`page.goto: net::ERR_FAILED at ${target}`), url, ENCODED_SECRET);
    expect(failure.message).toContain("net::ERR_FAILED");
    expect(failure.message).not.toContain(encodeURIComponent(ENCODED_SECRET));
  });

  it("keeps a secret out of an error quoting the URL searchParams built", async () => {
    const url = new URL(`${PORTAL_ORIGIN}/sign-in`);
    url.searchParams.set("__clerk_ticket", ENCODED_SECRET);
    const failure = await failureOf((target) => new Error(`page.goto: net::ERR_FAILED at ${target}`),
      url.toString(), ENCODED_SECRET);
    expect(failure.message).toBe(`page.goto: net::ERR_FAILED at ${PORTAL_ORIGIN}/sign-in?__clerk_ticket=[REDACTED]`);
  });

  it("keeps the ticket out of a navigation that rejects with a bare string", async () => {
    const failure = await failureOf((url) => `navigating to "${url}" failed`);
    expect(failure.message).toBe(`navigating to "https://portal.example.test/sign-in?__clerk_ticket=[REDACTED]" failed`);
  });

  it("navigates to the URL with the caller's timeout when nothing fails", async () => {
    const calls: { url: string; timeout: number | undefined }[] = [];
    const page = {
      goto: async (url: string, options?: { timeout?: number }): Promise<null> => {
        calls.push({ url, timeout: options?.timeout });
        return null;
      },
    };
    await gotoWithSecret(page, SIGN_IN_URL, TICKET, TIMEOUT_MS);
    expect(calls).toEqual([{ url: SIGN_IN_URL, timeout: TIMEOUT_MS }]);
  });
});
