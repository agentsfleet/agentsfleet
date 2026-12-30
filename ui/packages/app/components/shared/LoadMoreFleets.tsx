import type { MouseEventHandler } from "react";
import { Button, Spinner } from "@agentsfleet/design-system";
import { CaretDownIcon } from "@phosphor-icons/react/ssr";

type Props = {
  loading: boolean;
  retry?: "Retry" | "Try again";
  onClick: MouseEventHandler<HTMLButtonElement>;
};

export function LoadMoreFleets({loading, retry, onClick}: Props) {
  const label = retry ?? "Load more";
  return <Button type="button" data-load-fleets="" variant="ghost" size="compact"
    className="w-full focus-visible:ring-inset disabled:cursor-progress disabled:hover:bg-transparent"
    aria-label={label} aria-busy={loading} disabled={loading} onClick={onClick}>
    {loading ? <Spinner size="sm" srLabel="Loading more fleets" /> :
      <>{label}{retry ? null : <CaretDownIcon aria-hidden="true" />}</>}
  </Button>;
}
