import { Button } from "@agentsfleet/design-system";
import { CaretDownIcon } from "@phosphor-icons/react/ssr";

export const SHOW_ALL_LABEL = "Show all";
export const SHOW_LESS_LABEL = "Show less";

export function InlineOutputToggle({expanded, onToggle}: {expanded: boolean; onToggle: () => void}) {
  return <Button type="button" variant="link" size="eyebrow" aria-expanded={expanded} onClick={onToggle}
    className="min-h-9 w-full justify-between gap-md p-md text-label pointer-coarse:min-h-11">
    {expanded ? SHOW_LESS_LABEL : SHOW_ALL_LABEL}
    <CaretDownIcon size={14} className={expanded ? "rotate-180" : undefined} aria-hidden="true" />
  </Button>;
}
