import type { BillingSearch } from "./lib/report-query";
import { requireCredential } from "@/lib/auth/credential";
import { UsageLayout } from "./components/UsageLayout";
import { UsageReport } from "./components/UsageReport";

export const dynamic = "force-dynamic";

/** Let the dashboard keep one centered loader until the report or its recovery state is ready. */
export default async function BillingSettingsPage({
  searchParams,
}: {
  searchParams?: Promise<BillingSearch>;
} = {}) {
  const query = searchParams ? await searchParams : {};
  const token = await requireCredential();
  return <UsageLayout>
    <UsageReport token={token} query={query} />
  </UsageLayout>;
}
