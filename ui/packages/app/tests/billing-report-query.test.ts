import {describe, expect, it} from "vitest";
import {BILLING_ALL, BILLING_QUERY, changedFilter, first, reportOptions, selectedBillingMonth} from "@/app/(dashboard)/settings/billing/lib/report-query";
import {reportingMonths} from "@/app/(dashboard)/settings/billing/lib/report-months";

describe("billing report navigation", () => {
  it("requests the current month without removed filters or pagination", () => {
    expect(reportOptions({})).toEqual({period: "month", fleet_id: undefined, through_at: undefined});
    expect(reportOptions({model: "old", limit: "50", c: "old", ps: "50", activity: "old", dc: "old"})).toEqual(reportOptions({}));
    expect(first(["first", "second"])).toBe("first");
    expect(first(undefined)).toBeUndefined();
  });
  it.each([BILLING_ALL, "fleet-id"])("maps fleet choice %s without widening explicit input", fleet => {
    expect(reportOptions({fleet, through_at: "cutoff", period: "today"})).toEqual({period: "today", through_at: "cutoff",
      fleet_id: fleet === BILLING_ALL ? undefined : fleet});
  });
  it("passes explicit invalid filters to server validation", () => {
    expect(reportOptions({period: "year", fleet: "bad-id"})).toMatchObject({period: "year", fleet_id: "bad-id"});
  });
  it("keeps the cutoff and clears obsolete URL state on a fleet change", () => {
    const original = new URLSearchParams("period=month&fleet=old&model=old&c=cursor&cps=50&ps=50&through_at=cutoff&activity=work&dc=detail");
    const next = changedFilter(original, BILLING_QUERY.fleet, "new-fleet");
    expect(Object.fromEntries(next)).toEqual({period: "month", fleet: "new-fleet", through_at: "cutoff"});
    expect(changedFilter(original, BILLING_QUERY.period, "today").has("through_at")).toBe(false);
    expect(changedFilter(original, BILLING_QUERY.fleet, BILLING_ALL).has("fleet")).toBe(false);
    expect(original.get("c")).toBe("cursor");
  });
  it.each([["2026-11-01T00:00:00Z", "2026-10", "2026-10-31T23:59:59.999Z"],
    ["2026-01-01T00:00:00Z", "2025-12", "2025-12-31T23:59:59.999Z"],
    ["2024-03-01T00:00:00Z", "2024-02", "2024-02-29T23:59:59.999Z"]])(
    "selects the prior calendar month from %s using the API cutoff", (from, expected, cutoff) => {
      const params = new URLSearchParams("period=today&fleet=deleted-fleet&model=old&c=old&through_at=old&activity=old&dc=old");
      const month = reportingMonths(new Date(from), from, "2024-01-20T09:00:00Z")[1];
      expect(month?.value).toBe(expected);
      expect(month?.through).toBe(cutoff);
      expect(Object.fromEntries(selectedBillingMonth(params, month?.through))).toEqual({period: "month", fleet: "deleted-fleet", through_at: cutoff});
      expect(params.get("period")).toBe("today");
    });
  it("offers every month since the account's first, past a year, with no cutoff on the current one", () => {
    const now = new Date("2026-11-15T12:00:00Z");
    const months = reportingMonths(now, "2026-11-01T00:00:00Z", "2024-02-29T23:59:59.999Z");
    expect(months[0]).toMatchObject({value: "2026-11"});
    expect(months[0]?.through).toBeUndefined();
    expect(months.at(-1)?.value).toBe("2024-02");
    expect(months).toHaveLength(34);
    expect(new Set(months.map(month => month.value)).size).toBe(34);
    expect(reportingMonths(now, "2026-11-01T00:00:00Z", "2026-11-02T00:00:00Z").map(month => month.value)).toEqual(["2026-11"]);
    expect(selectedBillingMonth(new URLSearchParams("through_at=old")).has("through_at")).toBe(false);
    // A link to a month before the account began still names the month on screen.
    expect(reportingMonths(now, "2025-12-01T00:00:00Z", "2026-10-05T00:00:00Z").at(-1)?.value).toBe("2025-12");
    expect(reportingMonths(now, "2025-12-01T00:00:00Z").at(-1)?.value).toBe("2025-12");
  });
});
