import { DescriptionDetails, DescriptionList, DescriptionTerm } from "@agentsfleet/design-system";

export function FleetSummary({ approved }: { approved: boolean }) {
  return (
    <aside aria-label="Fleet summary" className="rounded-b-lg border-t border-border px-xl py-lg">
      <DescriptionList layout="stacked" className="grid space-y-0 grid-cols-2 gap-xl text-label">
        <div className="grid gap-sm">
          <DescriptionTerm className="font-semibold text-text">
            Wakes on
          </DescriptionTerm>
          <DescriptionDetails className="text-text-muted">
            {approved ? "Pull request merges" : "No triggers yet"}
          </DescriptionDetails>
        </div>
        <div className="grid gap-sm">
          <DescriptionTerm className="font-semibold text-text">
            Can access
          </DescriptionTerm>
          <DescriptionDetails className="text-text-muted">
            {approved ? "GitHub · acme/web" : "No access yet"}
          </DescriptionDetails>
        </div>
      </DescriptionList>
    </aside>
  );
}
