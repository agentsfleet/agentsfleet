import React, { Suspense } from "react";
import DashboardLoading from "@/app/(dashboard)/loading";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { renderToReadableStream } from "react-dom/server";
import { TooltipProvider } from "@agentsfleet/design-system";
import { ModelLabelsProvider } from "@/components/domain/models/ModelLabels";
import { mockAuthOnce } from "./helpers/dashboard-mocks";
import { OWN_ACCOUNT } from "./helpers/workspace-fixtures";
import { BILLING_AT, BILLING_FLEET, BILLING_MODEL, BILLING_MODEL_NAME, billingReport } from "./helpers/billing-report";
import type { BillingSearch } from "@/app/(dashboard)/settings/billing/lib/report-query";

vi.mock("@clerk/nextjs/server", async () => (await import("./helpers/dashboard-mocks")).clerkServerMock());
vi.mock("next/navigation", async () => (await import("./helpers/dashboard-mocks")).nextNavigationMock());
import BillingSettingsPage from "@/app/(dashboard)/settings/billing/page";
import { accountStart, loadBillingReport } from "@/app/(dashboard)/settings/billing/lib/load-report";
import { UsageReport } from "@/app/(dashboard)/settings/billing/components/UsageReport";

type Backend = { reportStatus?: number; report?: unknown; reportGate?: Promise<void>; reportFailure?: Error };
const requests: URL[] = [];
const LABELS = { [BILLING_MODEL]: BILLING_MODEL_NAME };
const INVITER = { account: { tenant_id: "tenant_inviter", owner_name: "Ada" }, role: "member" };
const WORKSPACES = [
  { id: "ws_invited", name: "Invited", created_at: "2025-01-05T00:00:00.000Z", ...INVITER },
  { id: "ws_second", name: "Second", created_at: "2026-10-05T00:00:00.000Z", ...OWN_ACCOUNT },
  { id: "ws_first", name: "First", created_at: "2026-02-05T00:00:00.000Z", ...OWN_ACCOUNT },
];

function backend(options: Backend = {}) {
  vi.stubGlobal("fetch", vi.fn(async (input: string | URL | Request) => {
    const url = new URL(typeof input === "string" || input instanceof URL ? input : input.url, "https://example.test");
    // The dashboard layout's own read, which a real render shares.
    if (url.pathname.endsWith("/tenants/me/workspaces")) {
      return Response.json({ items: WORKSPACES, tenant_id: OWN_ACCOUNT.account.tenant_id, total: null, next_cursor: null });
    }
    requests.push(url);
    if (url.pathname.endsWith("/reports/current")) {
      await options.reportGate;
      if (options.reportFailure) throw options.reportFailure;
      return Response.json(options.report ?? billingReport(), { status: options.reportStatus ?? 200 });
    }
    throw new Error(`Unexpected test request: ${url.pathname}`);
  }));
}

const decoder = new TextDecoder();

/** The streamed data region after its reads settle, inside the billing layout's label store. */
async function markup(query: BillingSearch = {}, labels: Record<string, string> = LABELS): Promise<string> {
  const region = await UsageReport({ token: "fixture-token", query });
  const stream = await renderToReadableStream(<TooltipProvider><ModelLabelsProvider labels={labels}>{region}</ModelLabelsProvider></TooltipProvider>);
  await stream.allReady;
  return new Response(stream).text().then(html => html.replaceAll(/<template[^>]*><\/template>|<!--\$\??-->|<!--\/\$-->/g, ""));
}

const reads = (suffix: string) => requests.filter(url => url.pathname.endsWith(suffix));

beforeEach(() => { mockAuthOnce({ token: "fixture-token" }); requests.length = 0; });
afterEach(() => { vi.unstubAllGlobals(); vi.clearAllMocks(); });

describe("served billing page composition", () => {
  it("usage_first_load_has_one_report_request: the report region reads one report and reuses the route’s model labels", async () => {
    backend();
    const html = await markup();
    expect(html).toContain("Settled charges");
    expect(html).toContain("Payment alerts");
    expect(html).not.toContain("More filters");
    expect(html).not.toContain("Charge details");
    expect(html).not.toContain("Add credits");
    expect(html).toContain(BILLING_MODEL_NAME);
    expect(requests).toHaveLength(1);
    expect(requests[0]?.pathname).toBe("/backend/v1/tenants/me/billing/reports/current");
    expect(html).not.toContain("Charge details");
  });

  it("names models from the label store, and shows identifiers it does not name without zeroing usage", async () => {
    const report = billingReport();
    backend({ report: billingReport({ spending: { ...report.spending,
      by_fleet: [{ key: report.spending.by_fleet[0]!.key, label: "Payment alerts", models: [BILLING_MODEL, "retired-model", "constructor"], totals: report.totals }] } }) });
    const html = await markup();
    expect(html).toContain(BILLING_MODEL_NAME);
    expect(html).toContain("retired-model");
    expect(html).toContain("constructor");
    expect(html).not.toContain("function Object");
    requests.length = 0;
    const unlabelled = await markup({}, {});
    expect(unlabelled).toContain(BILLING_MODEL);
    expect(unlabelled).not.toContain(BILLING_MODEL_NAME);
    expect(unlabelled).toContain("$0.0001");
    expect(requests).toHaveLength(1);
  });

  it("dates the account from its own first workspace, never from an account the person was invited to", async () => {
    backend();
    expect(await accountStart("fixture-token")).toBe("2026-02-05T00:00:00.000Z");
  });

  it("serves an initial period and fleet link through the page with one report read", async () => {
    backend({report: billingReport({period: "week", from_at: "2026-10-19T00:00:00Z"})});
    const page = await BillingSettingsPage({searchParams: Promise.resolve({period: "week", fleet: BILLING_FLEET, through_at: BILLING_AT})});
    const stream = await renderToReadableStream(<TooltipProvider><ModelLabelsProvider labels={LABELS}>{page}</ModelLabelsProvider></TooltipProvider>);
    await stream.allReady;
    const html = await new Response(stream).text();
    expect(html).toContain("Settled charges");
    expect(html).toContain("Payment alerts");
    expect(requests).toHaveLength(1);
    expect(Object.fromEntries(requests[0]!.searchParams)).toMatchObject({period: "week", fleet_id: BILLING_FLEET, through_at: BILLING_AT});
  });

  it("keeps the dashboard loader until the complete report can replace it", async () => {
    let release = () => {};
    backend({ reportGate: new Promise<void>(resolve => { release = resolve; }) });
    const page = await BillingSettingsPage({});
    const stream = await renderToReadableStream(<TooltipProvider><ModelLabelsProvider labels={LABELS}>
      <main><Suspense fallback={<DashboardLoading />}>{page}</Suspense></main>
    </ModelLabelsProvider></TooltipProvider>);
    const streamed = stream.getReader();
    const shell = decoder.decode((await streamed.read()).value);
    expect(shell).not.toContain("See what your fleets used");
    expect(shell.match(/aria-label="Loading page"/g)).toHaveLength(1);
    expect(shell).not.toContain("Settled charges");
    expect(reads("/reports/current")).toHaveLength(1);
    release();
    let rest = "";
    for (let chunk = await streamed.read(); !chunk.done; chunk = await streamed.read()) rest += decoder.decode(chunk.value);
    expect(rest).toContain("Settled charges");
    expect(rest).not.toContain("Loading page");
  });

  it.each([{ reportStatus: 403 }, { report: { totals: {} } }, { reportFailure: new TypeError("fetch failed") }])("a refused, malformed or unreachable report shows recovery without claiming zero: %j", async options => {
    backend(options);
    const html = await markup();
    expect(html).toContain("Billing report unavailable");
    expect(html).toContain("Retry report");
    expect(html).toContain("Reset filters");
    expect(html).not.toContain("No settled charges for this period.");
    expect(requests).toHaveLength(1);
  });

  it("threads exact filters and cutoff to the report, and drops removed model and paging inputs", async () => {
    backend();
    await markup({ period: "today", model: BILLING_MODEL, fleet: BILLING_FLEET, through_at: BILLING_AT, c: ["previous", "current"], cps: "50", ps: "50", activity: "old", dc: "old" });
    expect(requests).toHaveLength(1);
    expect(Object.fromEntries(reads("/reports/current")[0]?.searchParams ?? [])).toEqual({ period: "today", fleet_id: BILLING_FLEET, through_at: BILLING_AT });
  });
});
