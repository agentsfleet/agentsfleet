import { describe, expect, it } from "bun:test";

import { gotoWithSecret } from "./browser.ts";

interface GotoCall {
  readonly url: string;
  readonly timeout: number | undefined;
}

// A one-time sign-in ticket in a public CI log signs in as the fixture user
// until it expires, so a failed navigation must never print it.
// A ticket keeps to characters percent-encoding leaves alone.
const TICKET = "fixture-sign-in-ticket.body_x";
const SIGN_IN_URL = `https://portal.example.test/sign-in?__clerk_ticket=${TICKET}`;
// Percent-encoding leaves a ticket's characters alone, but not every secret's.
const ENCODED_SECRET = "base64/secret+padding==";
const TIMEOUT_MS = 1_000;

async function failureOf(
  navigation: (url: string) => string, url = SIGN_IN_URL, secret = TICKET,
): Promise<string> {
  const page = {
    goto: async (url: string): Promise<null> => {
      throw new Error(navigation(url));
    },
  };
  try {
    await gotoWithSecret(page, url, secret, TIMEOUT_MS);
  } catch (error: unknown) {
    return String(error);
  }
  throw new Error("expected the navigation to fail");
}

describe("gotoWithSecret", () => {
  it("keeps the ticket out of a timed-out navigation's call log", async () => {
    const failure = await failureOf((url) =>
      `TimeoutError: page.goto: Timeout ${TIMEOUT_MS}ms exceeded.\nCall log:\n  - navigating to "${url}", waiting until "load"`);
    expect(failure).toContain("[REDACTED]");
    expect(failure).toContain("Timeout");
    expect(failure).not.toContain(TICKET);
  });

  it("keeps a percent-encoded secret out of a network failure", async () => {
    const url = `https://portal.example.test/sign-in?__clerk_ticket=${encodeURIComponent(ENCODED_SECRET)}`;
    const failure = await failureOf((target) => `page.goto: net::ERR_FAILED at ${target}`, url, ENCODED_SECRET);
    expect(failure).toContain("net::ERR_FAILED");
    expect(failure).toContain("[REDACTED]");
    expect(failure).not.toContain(encodeURIComponent(ENCODED_SECRET));
  });

  it("navigates to the URL with the caller's timeout when nothing fails", async () => {
    const calls: GotoCall[] = [];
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
