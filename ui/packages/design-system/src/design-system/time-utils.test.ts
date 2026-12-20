import { describe, it, expect, vi } from "vitest";
import {
  TIME_INVALID_FALLBACK,
  coerceDate,
  formatTimeAbsolute,
  formatTimeClock,
  formatTimeRelative,
  MS_PER_SECOND,
  SECONDS_PER_DAY,
  SECONDS_PER_HOUR,
  SECONDS_PER_MINUTE,
  SECONDS_PER_MONTH,
  SECONDS_PER_YEAR,
  toIso,
  visibleTimeLabel,
} from "./time-utils";

const ISO = "2026-05-03T10:00:00.000Z";
const NOW = new Date("2026-05-03T12:00:00Z");

describe("coerceDate", () => {
  it("returns the same instance when given a Date", () => {
    const d = new Date(ISO);
    expect(coerceDate(d)).toBe(d);
  });
  it("parses an ISO string into a Date with the same epoch", () => {
    const d = coerceDate(ISO);
    expect(d).toBeInstanceOf(Date);
    expect(d.toISOString()).toBe(ISO);
  });
  it("returns Invalid Date for an unparseable string (caller's contract)", () => {
    const d = coerceDate("not-a-date");
    expect(d).toBeInstanceOf(Date);
    expect(Number.isNaN(d.getTime())).toBe(true);
  });
});

describe("toIso", () => {
  it("formats to canonical UTC ISO-8601 with milliseconds", () => {
    expect(toIso(new Date(ISO))).toBe(ISO);
  });
  it("normalises a non-UTC Date to a Z-suffixed UTC ISO string", () => {
    const d = new Date(Date.UTC(2026, 0, 2, 3, 4, 5, 678));
    expect(toIso(d)).toBe("2026-01-02T03:04:05.678Z");
  });
});

describe("formatTimeAbsolute", () => {
  // The exact text, not one Intl formatter's output: that output joins date and
  // time with "at" on some platforms' ICU and with a comma on others.
  it("formats en-US by default as date, comma, time on every platform", () => {
    expect(formatTimeAbsolute(ISO)).toBe("May 03, 2026, 10:00 AM");
  });

  it("respects an explicit locale", () => {
    const us = formatTimeAbsolute(ISO, "en-US");
    const gb = formatTimeAbsolute(ISO, "en-GB");
    // en-US uses month-name first; en-GB uses day first → strings differ.
    expect(us).not.toBe(gb);
  });

  it("accepts a Date instance and a string and produces equal output for the same epoch", () => {
    expect(formatTimeAbsolute(new Date(ISO))).toBe(formatTimeAbsolute(ISO));
  });

  it("does not include seconds (Intl options omit them)", () => {
    expect(formatTimeAbsolute(ISO)).not.toMatch(/:\d{2}:\d{2}/);
  });
});

describe("formatTimeRelative — sub-5s 'just now' band", () => {
  it.each([
    { label: "delta = 0", deltaMs: 0, expected: "just now" },
    { label: "tiny positive drift (+3s)", deltaMs: 3_000, expected: "just now" },
    { label: "tiny negative drift (-3s)", deltaMs: -3_000, expected: "just now" },
    { label: "5s ago threshold", deltaMs: -5_000, expected: "5 seconds ago" },
  ])("$label → $expected", ({ deltaMs, expected }) => {
    expect(formatTimeRelative(new Date(NOW.getTime() + deltaMs), NOW)).toBe(expected);
  });
});

const MINUTE_MS = SECONDS_PER_MINUTE * MS_PER_SECOND;
const HOUR_MS = SECONDS_PER_HOUR * MS_PER_SECOND;
const DAY_MS = SECONDS_PER_DAY * MS_PER_SECOND;
const MONTH_MS = SECONDS_PER_MONTH * MS_PER_SECOND;
const YEAR_MS = SECONDS_PER_YEAR * MS_PER_SECOND;

describe("formatTimeRelative — past direction", () => {
  it.each([
    [30_000, "30 seconds ago"],
    [MINUTE_MS, "1 minute ago"],
    [5 * MINUTE_MS, "5 minutes ago"],
    [HOUR_MS, "1 hour ago"],
    [3 * HOUR_MS, "3 hours ago"],
    [DAY_MS, "1 day ago"],
    [10 * DAY_MS, "10 days ago"],
    [MONTH_MS, "1 month ago"],
    [YEAR_MS, "1 year ago"],
  ])("delta=%i ms → %s", (deltaMs, expected) => {
    expect(formatTimeRelative(new Date(NOW.getTime() - deltaMs), NOW)).toBe(expected);
  });
});

describe("formatTimeRelative — future direction", () => {
  it.each([
    [30_000, "in 30 seconds"],
    [MINUTE_MS, "in 1 minute"],
    [10 * MINUTE_MS, "in 10 minutes"],
    [HOUR_MS, "in 1 hour"],
    [DAY_MS, "in 1 day"],
    [2 * MONTH_MS, "in 2 months"],
    [2 * YEAR_MS, "in 2 years"],
  ])("delta=+%i ms → %s", (deltaMs, expected) => {
    expect(formatTimeRelative(new Date(NOW.getTime() + deltaMs), NOW)).toBe(expected);
  });
});

describe("formatTimeRelative — accepts string input", () => {
  it("parses an ISO string the same as a Date instance", () => {
    const past = new Date(NOW.getTime() - 90 * 60_000);
    expect(formatTimeRelative(past.toISOString(), NOW)).toBe(
      formatTimeRelative(past, NOW),
    );
  });
});

describe("formatTimeRelative — defaults", () => {
  it("uses the current wall-clock when `now` is omitted (smoke check)", () => {
    // We can't pin Date.now() here without fakeTimers, so just assert the
    // shape: a freshly created Date renders as 'just now'.
    expect(formatTimeRelative(new Date())).toBe("just now");
  });
});

describe("invalid timestamp fallback", () => {
  // Guards against Intl.DateTimeFormat.format throwing RangeError on NaN Dates
  // and against formatTimeRelative cascading NaN into visible labels.
  const invalidInputs: Array<{ label: string; input: string | Date; locale?: string }> = [
    { label: "unparseable string", input: "not-a-date" },
    { label: "NaN-epoch Date", input: new Date(Number.NaN) },
    { label: "explicit locale", input: "garbage", locale: "en-GB" },
  ];

  it.each(invalidInputs)("formatTimeAbsolute returns fallback for $label", ({ input, locale }) => {
    expect(() => formatTimeAbsolute(input, locale)).not.toThrow();
    expect(formatTimeAbsolute(input, locale)).toBe(TIME_INVALID_FALLBACK);
  });

  it.each(invalidInputs)("formatTimeClock returns fallback for $label", ({ input, locale }) => {
    expect(formatTimeClock(input, locale)).toBe(TIME_INVALID_FALLBACK);
  });

  it.each<{ label: string; input: string | Date }>([
    { label: "unparseable string", input: "not-a-date" },
    { label: "NaN-epoch Date", input: new Date(Number.NaN) },
    { label: "empty string", input: "" },
    { label: "out-of-range ISO", input: "2026-99-99T00:00:00Z" },
    { label: "emoji", input: "🐈" },
  ])("formatTimeRelative returns fallback for $label", ({ input }) => {
    const out = formatTimeRelative(input, NOW);
    expect(out).toBe(TIME_INVALID_FALLBACK);
    expect(out).not.toMatch(/NaN/);
  });
});

describe("visibleTimeLabel", () => {
  it("'datetime' returns the iso argument verbatim", () => {
    expect(visibleTimeLabel(ISO, "datetime", "en-US", ISO)).toBe(ISO);
  });
  it("'absolute' returns formatTimeAbsolute(value, locale)", () => {
    expect(visibleTimeLabel(ISO, "absolute", "en-US", ISO)).toBe(
      formatTimeAbsolute(ISO, "en-US"),
    );
  });
  it("'relative' returns formatTimeRelative(value) using wall-clock now", () => {
    const past = new Date(Date.now() - 3 * 60_000).toISOString();
    expect(visibleTimeLabel(past, "relative", "en-US", past)).toMatch(/\d+ minutes? ago/);
  });
  it("'absolute' respects the passed locale", () => {
    expect(visibleTimeLabel(ISO, "absolute", "en-GB", ISO)).toBe(
      formatTimeAbsolute(ISO, "en-GB"),
    );
  });
  it("'clock' returns formatTimeClock(value, locale)", () => {
    expect(visibleTimeLabel(ISO, "clock", "en-US", ISO)).toBe(
      formatTimeClock(ISO, "en-US"),
    );
  });
});

describe("formatter reuse", () => {
  const ISO_AT = "2026-03-04T05:06:07Z";

  it("builds no formatter per call for the default locale", () => {
    const built = vi.spyOn(Intl, "DateTimeFormat");
    try {
      formatTimeAbsolute(ISO_AT);
      formatTimeClock(ISO_AT);
      expect(built).not.toHaveBeenCalled();
    } finally {
      built.mockRestore();
    }
  });

  it("builds one for a locale the caller names", () => {
    const built = vi.spyOn(Intl, "DateTimeFormat");
    try {
      expect(formatTimeClock(ISO_AT, "en-GB")).toBe(
        new Intl.DateTimeFormat("en-GB", { hour: "2-digit", minute: "2-digit", second: "2-digit" }).format(new Date(ISO_AT)),
      );
      expect(built).toHaveBeenCalledWith("en-GB", expect.any(Object));
    } finally {
      built.mockRestore();
    }
  });
});
