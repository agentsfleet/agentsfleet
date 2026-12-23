"use client";

import type { SummaryApproval } from "./use-fleet-approval";
import { DescriptionDetails, DescriptionList, DescriptionTerm } from "@agentsfleet/design-system";

function evidenceHosts(evidence: Record<string, unknown> | undefined): string[] {
  const raw = evidence?.hosts;
  if (!Array.isArray(raw)) return [];
  return raw.filter((item): item is string => typeof item === "string" && item.length > 0);
}

/** Details for a pending access-restore request on a restricted workspace resource. */
export function AccessRequest({gate}: {gate: SummaryApproval}) {
  const name = typeof gate.evidence?.service === "string" ? gate.evidence.service : null;
  if (!name) return null;
  const hosts = evidenceHosts(gate.evidence);
  return <DescriptionList layout="stacked" className="space-y-md text-label leading-label" aria-label="Requested access">
    <div><DescriptionTerm className="text-eyebrow leading-eyebrow">Access</DescriptionTerm><DescriptionDetails className="wrap-anywhere font-medium">{name}</DescriptionDetails></div>
    {hosts.length > 0 ? <div>
      <DescriptionTerm className="text-eyebrow leading-eyebrow">Signs in to</DescriptionTerm>
      <DescriptionDetails className="wrap-anywhere font-mono">{hosts.join(", ")}</DescriptionDetails>
    </div> : null}
  </DescriptionList>;
}
