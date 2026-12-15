import type { ReactNode } from "react";
import { ModelLabelsProvider } from "@/components/domain/models/ModelLabels";
import { requireCredential } from "@/lib/auth/credential";
import { NO_MODEL_LABELS } from "@/lib/model-labels";
import { modelLabelsCached } from "@/lib/model-labels-server";

/** Start the catalogue alongside the report. The table can display recorded model IDs until it resolves. */
export default async function BillingLayout({children}: {children: ReactNode}) {
  const token = await requireCredential();
  const labels = modelLabelsCached(token).catch(() => NO_MODEL_LABELS);
  return <ModelLabelsProvider labels={NO_MODEL_LABELS} pending={labels}>{children}</ModelLabelsProvider>;
}
