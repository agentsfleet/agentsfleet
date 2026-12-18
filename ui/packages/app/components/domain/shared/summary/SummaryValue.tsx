import type { ReactNode } from "react";
import { SUMMARY_ROW } from "./summary-row";

export function SummaryValue({children, loading}: {children: ReactNode; loading?: boolean}) {
  return <p data-chat-loading={loading} className={`${SUMMARY_ROW} text-muted-foreground`}>{children}</p>;
}
