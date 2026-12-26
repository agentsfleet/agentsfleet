import type { BillingReport } from "@/lib/api/billing_report";
import type { BillingSearch } from "./report-query";
import { getBillingReport } from "@/lib/api/billing_report";
import { reportOptions } from "./report-query";
import { listTenantWorkspacesCached } from "@/lib/workspace";

type Loaded = { ok: true; report: BillingReport } | { ok: false };

/**
 * One report request; model names come from the dashboard's shared label
 * store, not a catalogue read here. A report outage never becomes an empty
 * ledger.
 */
export async function loadBillingReport(token: string, query: BillingSearch): Promise<Loaded> {
  try {
    return { ok: true, report: await getBillingReport(token, reportOptions(query)) };
  } catch {
    return { ok: false };
  }
}

/**
 * When the caller's account began. Its first workspace is made with it and
 * none is ever deleted, so the oldest one says. This is the dashboard layout's
 * own read, shared within the render.
 */
export async function accountStart(token: string): Promise<string | undefined> {
  const { items, tenant_id: account } = await listTenantWorkspacesCached(token);
  return items.filter((workspace) => workspace.account.tenant_id === account)
    .map((workspace) => workspace.created_at).toSorted()[0];
}
