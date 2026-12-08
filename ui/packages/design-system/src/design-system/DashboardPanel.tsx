import { Slot } from "@radix-ui/react-slot";
import { cva, type VariantProps } from "class-variance-authority";
import { type ComponentProps, type ReactNode } from "react";

import { cn } from "../utils";

const dashboardPanelVariants = cva(
  [
    "rounded-md border border-border bg-card",
    "transition-colors duration-snap ease-snap",
  ].join(" "),
  {
    variants: {
      padding: {
        none: "p-0",
        compact: "p-lg",
        default: "p-xl",
      },
    },
    defaultVariants: {
      padding: "default",
    },
  },
);

export type DashboardPanelProps = ComponentProps<"div"> &
  VariantProps<typeof dashboardPanelVariants> & {
    asChild?: boolean;
  };

export function DashboardPanel({
  asChild = false,
  padding,
  className,
  ref,
  ...props
}: DashboardPanelProps) {
  const Comp = asChild ? Slot : "div";
  return (
    <Comp
      ref={ref}
      data-dashboard-panel=""
      className={cn(dashboardPanelVariants({ padding }), className)}
      {...props}
    />
  );
}

export function DashboardPanelHeader({
  className,
  ref,
  ...props
}: ComponentProps<"div">) {
  return (
    <div
      ref={ref}
      className={cn(
        "flex flex-col gap-2 md:flex-row md:items-start md:justify-between",
        className,
      )}
      {...props}
    />
  );
}

export function DashboardPanelTitle({
  className,
  ref,
  ...props
}: ComponentProps<"h2">) {
  return (
    <h2
      ref={ref}
      className={cn("text-heading font-medium leading-heading text-foreground", className)}
      {...props}
    />
  );
}

export function DashboardPanelDescription({
  className,
  ref,
  ...props
}: ComponentProps<"p">) {
  return (
    <p
      ref={ref}
      className={cn("text-body-sm leading-body-sm text-muted-foreground", className)}
      {...props}
    />
  );
}

export function DashboardPanelContent({
  className,
  ref,
  ...props
}: ComponentProps<"div">) {
  return <div ref={ref} className={cn("mt-lg", className)} {...props} />;
}

/** A recorded output pairs a compact header with code or terminal lines. */
export function OutputPanel({header, footer, children, className, ...props}: ComponentProps<"div"> & {header: ReactNode; footer?: ReactNode}) {
  return (
    <DashboardPanel {...props} padding="none" className={cn("w-full min-w-0 overflow-hidden rounded-sm bg-surface-deep font-mono text-label", className)}>
      <div className="flex min-w-0 flex-wrap items-center gap-md border-b border-border px-lg py-md font-sans text-eyebrow leading-inherit text-text-dim [&>button]:ml-auto [&>button]:size-10 [&>button]:min-h-10 [&>button]:min-w-10 [&>button_svg]:size-4">
        {header}
      </div>
      {children}
      {footer ? <div className="border-t border-border-subtle px-lg py-sm text-right font-sans text-eyebrow leading-inherit text-text-dim">{footer}</div> : null}
    </DashboardPanel>
  );
}

export { dashboardPanelVariants };
