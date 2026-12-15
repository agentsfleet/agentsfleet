import type { ReactNode } from "react";
import { ArrowClockwiseIcon } from "@phosphor-icons/react/ssr";
import { Button, PageTitle } from "@agentsfleet/design-system";
import { AccountFlight } from "./AccountFlight";

type Props = { arrival: "first" | "return"; title: string; description: string; children: ReactNode };

export function AccountPanel({ arrival, title, description, children }: Props) {
  return (
    <div className="guffy-account" data-arrival={arrival}>
      <AccountFlight>
        <PageTitle>{title}</PageTitle>
        <p>{description}</p>
        <Button type="submit" variant="ghost" size="compact" className="flight-replay">
          <ArrowClockwiseIcon size={16} aria-hidden="true" />Replay flight
        </Button>
      </AccountFlight>
      <div className="guffy-form">{children}</div>
    </div>
  );
}
