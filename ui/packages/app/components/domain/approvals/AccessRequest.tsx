"use client";

import type { SummaryApproval } from "./use-fleet-approval";
import { useFleetLists } from "../fleet/FleetListsProvider";
import { DescriptionDetails, DescriptionList, DescriptionTerm } from "@agentsfleet/design-system";
import { connectorLabels } from "@/lib/connectors/labels";

/** Names the resource as the fleet's access list does, or by its id while that list is not loaded. */
export function useAccessTitle(gate: SummaryApproval) {
  const access = useFleetLists()?.access;
  const {service: name, namespace, kind} = gate.evidence ?? {};
  if (typeof name !== "string" || !name) return null;
  const rows = access?.kind === "ready" ? access.items : [];
  const label = rows.find(row => row.name === name && row.namespace === namespace)?.label
    ?? (kind === "app" ? connectorLabels.get(name) : undefined) ?? name;
  return `Restore ${label} access?`;
}

/** Details for a pending access-restore request on a restricted workspace resource. */
export function AccessRequest({gate}: {gate: SummaryApproval}) {
  const access = useFleetLists()?.access;
  const name = typeof gate.evidence?.service === "string" ? gate.evidence.service : null;
  if (!name) return gate.blast_radius ? <p className="wrap-anywhere">{gate.blast_radius}</p> : null;
  const kind = gate.evidence?.kind;
  const consequence = kind === "mcp" ? "Future runs of this fleet can call this MCP server’s tools again."
    : kind === "app" ? "Future runs of this fleet can use this connected app again."
    : kind === "secret" ? "Future runs of this fleet can use this workspace secret again."
    : gate.blast_radius || "Future runs of this fleet can use this resource again.";
  const rows = access?.kind === "ready" ? access.items : [];
  const restriction = rows.find(row => row.pending_gate_id === gate.gate_id)?.restriction_id;
  const shared = restriction ? rows.filter(row => row.restriction_id === restriction && row.name !== name) : [];
  const hosts = evidenceHosts(gate.evidence);
  return <div className="space-y-sm wrap-anywhere text-conversation leading-conversation" aria-label="Requested access">
    <p>{consequence}</p>
    {shared.length > 0 && <p>This restriction also affects {shared.map(row => row.label).join(", ")}.</p>}
    {hosts.length > 0 ? <DescriptionList layout="stacked" className="text-label leading-label"><div>
      <DescriptionTerm className="text-eyebrow leading-eyebrow">Signs in to</DescriptionTerm>
      <DescriptionDetails className="wrap-anywhere font-mono">{hosts.map(host => <span className="block" key={host}>{host}</span>)}</DescriptionDetails>
    </div></DescriptionList> : null}
  </div>;
}

function evidenceHosts(evidence: Record<string, unknown> | undefined): string[] {
  const raw = evidence?.hosts;
  if (!Array.isArray(raw)) return [];
  return [...new Set(raw.filter((item): item is string => typeof item === "string" && item.length > 0))];
}
