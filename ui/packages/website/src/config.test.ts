import { afterEach, describe, expect, it, vi } from "vitest";

// Pin the user-facing destination independently of the configuration export.
const WAITLIST = "https://accounts.agentsfleet.net/waitlist";
const PREVIEW_WAITLIST = "https://accounts-preview.agentsfleet.net/waitlist";

afterEach(() => {
  vi.unstubAllEnvs();
  vi.resetModules();
});

describe("Public access follows the configured waitlist destination", () => {
  it.each([
    { configured: undefined, expected: WAITLIST, label: "missing" },
    { configured: "", expected: WAITLIST, label: "empty" },
    { configured: "   ", expected: WAITLIST, label: "whitespace-only" },
    { configured: WAITLIST, expected: WAITLIST, label: "production" },
    { configured: PREVIEW_WAITLIST, expected: PREVIEW_WAITLIST, label: "preview" },
    { configured: ` ${PREVIEW_WAITLIST} `, expected: PREVIEW_WAITLIST, label: "whitespace" },
  ])("uses the expected destination for $label configuration", async ({ configured, expected }) => {
    vi.stubEnv("VITE_WAITLIST_URL", configured);
    vi.resetModules();
    const { PUBLIC_ACCESS_URL, WAITLIST_URL } = await import("./config");
    expect(WAITLIST_URL).toBe(expected);
    expect(PUBLIC_ACCESS_URL).toBe(expected);
  });
});
