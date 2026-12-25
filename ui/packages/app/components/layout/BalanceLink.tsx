import { use } from "react";
import Link from "next/link";
import { cn, Tooltip, TooltipContent, TooltipTrigger } from "@agentsfleet/design-system";
import { formatBalance } from "@/lib/money";
import { NANOS_PER_USD, type TenantBilling } from "@/lib/types";

export const BALANCE_HREF = "/settings/billing";
export const BALANCE_LABEL = "Usage · Credits";
export const BALANCE_EXHAUSTED_ARIA_LABEL = "Credit balance exhausted";

const CENTS_PER_USD = 100n;
const NANOS_PER_CENT = BigInt(NANOS_PER_USD) / CENTS_PER_USD;
const CENT_DIGITS = 2;

/** Read cents at a glance; retain smaller credits and debts below a cent. */
export function formatHeaderBalance(nanos: string): string {
  const amount = BigInt(nanos);
  const magnitude = amount < 0n ? -amount : amount;
  return magnitude < NANOS_PER_CENT ? formatBalance(nanos) : formatBalance(nanos, CENT_DIGITS);
}

export type ShellBilling = TenantBilling | null | Promise<TenantBilling | null>;

/** Only the amount suspends. The workspace switcher and Usage stay usable. */
export function ShellBalance({billing, menu = false}: {billing: ShellBilling; menu?: boolean}) {
  const value = billing && "then" in billing ? use(billing) : billing;
  if (!value) return null;
  return menu
    ? <span className="flex shrink-0 flex-col items-end text-eyebrow leading-eyebrow">
        <span aria-label="Credit balance" className="tabular-nums text-muted-foreground">{formatHeaderBalance(value.balance_nanos)}</span>
        {value.is_exhausted && <span className="text-destructive">Credits exhausted</span>}
      </span>
    : <BalanceLink balanceNanos={value.balance_nanos} isExhausted={value.is_exhausted} />;
}

export function BalanceLink({
  balanceNanos,
  isExhausted,
}: {
  balanceNanos: string;
  isExhausted: boolean;
}) {
  const balance = formatHeaderBalance(balanceNanos);
  const label = `${BALANCE_LABEL} ${balance}${isExhausted ? " · " + BALANCE_EXHAUSTED_ARIA_LABEL : ""}`;
  // Billing has no allowance denominator. The ring is a shortcut, never a percentage.
  return <Tooltip>
    <TooltipTrigger asChild>
      <Link
        href={BALANCE_HREF}
        aria-label={label}
        data-exhausted={isExhausted ? "true" : undefined}
        className={cn(
          "group hidden size-10 shrink-0 items-center justify-center rounded-full hover:bg-muted md:flex [@media(pointer:coarse)]:size-11",
          "focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
          isExhausted ? "text-destructive" : "text-text-dim",
        )}
      >
        <svg width="32" height="32" viewBox="0 0 32 32" fill="currentColor" aria-hidden="true"
          className="motion-safe:transition-transform motion-safe:duration-200 motion-safe:group-hover:rotate-12 motion-safe:group-focus-visible:rotate-12">
          <circle cx="16" cy="16" r="15.25" fill="none" stroke="currentColor" strokeWidth="1.5" opacity=".8" />
          {isExhausted
            ? <path d="M14.5 8h3v10h-3zm0 13h3v3h-3z" />
            : <rect width="7" height="7" rx="1.25" x="12.5" y="12.5" opacity=".8" transform="rotate(45 16 16)" />}
        </svg>
      </Link>
    </TooltipTrigger>
    <TooltipContent side="top">{label}</TooltipContent>
  </Tooltip>;
}
