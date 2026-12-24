// @vitest-environment node
import { describe, expect, it } from "vitest";
import { matchesFetchedPageUrl } from "./e2e/acceptance/fixtures/research-url";

const IANA_HTTP = "http://www.iana.org/domains/reserved";
const IANA_HTTPS = "https://www.iana.org/domains/reserved";

describe("matchesFetchedPageUrl", () => {
  it("accepts canonical same-scheme matches and http-to-https upgrades on the same page", () => {
    expect(matchesFetchedPageUrl(IANA_HTTPS, IANA_HTTPS)).toBe(true);
    expect(matchesFetchedPageUrl(IANA_HTTP, IANA_HTTP)).toBe(true);
    expect(matchesFetchedPageUrl(IANA_HTTP, IANA_HTTPS)).toBe(true);
    expect(matchesFetchedPageUrl("http://www.iana.org", "https://www.iana.org")).toBe(true);
    expect(matchesFetchedPageUrl("https://WWW.IANA.ORG:443/domains/reserved", IANA_HTTPS)).toBe(true);
    expect(matchesFetchedPageUrl("HTTP://www.iana.org/domains/reserved?q=1#top", "https://www.iana.org/domains/reserved?q=1#top")).toBe(true);
  });

  it("refuses downgrades, non-http schemes, ports, authority userinfo, control chars, and malformed inputs", () => {
    expect(matchesFetchedPageUrl(IANA_HTTPS, IANA_HTTP)).toBe(false);
    expect(matchesFetchedPageUrl(IANA_HTTPS, "https://example.org/domains/reserved")).toBe(false);
    expect(matchesFetchedPageUrl("ftp://www.iana.org/domains/reserved", IANA_HTTPS)).toBe(false);
    expect(matchesFetchedPageUrl(IANA_HTTP, "ftp://www.iana.org/domains/reserved")).toBe(false);
    expect(matchesFetchedPageUrl("javascript:alert(1)", "javascript:alert(1)")).toBe(false);
    expect(matchesFetchedPageUrl("not a url", "not a url")).toBe(false);
    expect(matchesFetchedPageUrl("", "")).toBe(false);
    expect(matchesFetchedPageUrl(IANA_HTTP, "https://[::1")).toBe(false);
    expect(matchesFetchedPageUrl(IANA_HTTP, "https://example.org/domains/reserved")).toBe(false);
    expect(matchesFetchedPageUrl(IANA_HTTP, "https://www.iana.org/domains/example")).toBe(false);
    expect(matchesFetchedPageUrl(IANA_HTTP, "https://www.iana.org:8443/domains/reserved")).toBe(false);
    expect(matchesFetchedPageUrl("http://www.iana.org:443/domains/reserved", IANA_HTTPS)).toBe(false);
    expect(matchesFetchedPageUrl("http://user:pass@www.iana.org/domains/reserved", "https://user:pass@www.iana.org/domains/reserved")).toBe(false);
    expect(matchesFetchedPageUrl(IANA_HTTP, "https://@www.iana.org/domains/reserved")).toBe(false);
    expect(matchesFetchedPageUrl(IANA_HTTP, "https:///@www.iana.org/domains/reserved")).toBe(false);
    expect(matchesFetchedPageUrl("https:@www.iana.org/domains/reserved?x=a://b", "https://www.iana.org/domains/reserved?x=a://b")).toBe(false);
    expect(matchesFetchedPageUrl(IANA_HTTP, `${IANA_HTTPS}\r\n`)).toBe(false);
    expect(matchesFetchedPageUrl(IANA_HTTP, "https://www.i\tana.org/domains/re\nserved")).toBe(false);
    expect(matchesFetchedPageUrl(IANA_HTTP, ` ${IANA_HTTPS} `)).toBe(false);
    expect(matchesFetchedPageUrl(IANA_HTTP, "https://www.iana.org\\domains/reserved")).toBe(false);
    expect(matchesFetchedPageUrl(IANA_HTTP, undefined)).toBe(false);
    expect(matchesFetchedPageUrl(IANA_HTTP, null)).toBe(false);
  });
});
