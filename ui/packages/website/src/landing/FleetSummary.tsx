import { DescriptionDetails, DescriptionList, DescriptionTerm } from "@agentsfleet/design-system";

export function FleetSummary() {
  return (
    <aside aria-label="Fleet summary" className="border-t border-border px-xl py-md">
      <DescriptionList layout="stacked" className="grid space-y-0 grid-cols-2 gap-xl text-label">
        <div className="grid gap-sm">
          <DescriptionTerm className="font-semibold text-text">
            Runs when
          </DescriptionTerm>
          <DescriptionDetails className="text-text-muted">
            Pull request merges
          </DescriptionDetails>
        </div>
        <div className="grid gap-sm">
          <DescriptionTerm className="font-semibold text-text">
            Can access
          </DescriptionTerm>
          <DescriptionDetails className="text-text-muted">
            GitHub · Read only
          </DescriptionDetails>
        </div>
      </DescriptionList>
    </aside>
  );
}
