import type { BillingSearch } from "../lib/report-query";
import Link from "next/link";
import { Button, UnavailableState } from "@agentsfleet/design-system";
import { RouteRetryButton } from "@/components/domain/shared/navigation/RouteRetryButton";
import { BillingReportView } from "./BillingReportView";
import { accountStart, loadBillingReport } from "../lib/load-report";

/** The data region: one report request and the shared workspace list, then the report or a recovery state. */
export async function UsageReport({ token, query }: { token: string; query: BillingSearch }) {
  const [loaded, since] = await Promise.all([loadBillingReport(token, query), accountStart(token)]);
  return loaded.ok ? <BillingReportView report={loaded.report} since={since} /> :
    <UnavailableState title="Billing report unavailable" description="Your settled spending could not be loaded. Retry, or reset the filters and try again."
      actions={<><RouteRetryButton label="Retry report" /><Button variant="ghost" size="sm" asChild><Link href="/settings/billing">Reset filters</Link></Button></>} />;
}
