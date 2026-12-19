import type { ReactNode } from "react";
import { PageTitle, WatchSky } from "@agentsfleet/design-system";

type Props = { arrival: "first" | "return"; title: string; description: string; children: ReactNode };

export function AccountPanel({ arrival, title, description, children }: Props) {
  return (
    <div className="guffy-account" data-arrival={arrival}>
      <div className="guffy-hello">
        <WatchSky variant="account" />
        <PageTitle>{title}</PageTitle>
        <p>{description}</p>
      </div>
      <div className="guffy-form">{children}</div>
    </div>
  );
}
