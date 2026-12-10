"use client";

import { type ComponentProps } from "react";
import { Slot } from "@radix-ui/react-slot";
import { cn } from "../utils";

export type NavItemProps = ComponentProps<"a"> & {
  asChild?: boolean;
  active?: boolean;
  appearance?: "default" | "rail" | "list";
  tone?: "default" | "accent";
};

/**
 * A navigation destination; asChild preserves the consumer's router link.
 */
export function NavItem({ asChild = false, active = false, appearance = "default", tone = "default", className, onFocus, ...props }: NavItemProps) {
  const Component = asChild ? Slot : "a";
  return (
    <Component
      {...props}
      onFocus={(event) => {
        onFocus?.(event);
        if (event.defaultPrevented) return;
        const navigation = event.currentTarget.closest("nav");
        if (!navigation || navigation.scrollWidth <= navigation.clientWidth) return;
        const item = event.currentTarget.getBoundingClientRect();
        const viewport = navigation.getBoundingClientRect();
        if (item.left < viewport.left) navigation.scrollLeft += item.left - viewport.left;
        else if (item.right > viewport.right) navigation.scrollLeft += item.right - viewport.right;
      }}
      aria-current={active ? "page" : undefined}
      data-active={active ? "true" : undefined}
      className={cn(
        "flex min-h-9 shrink-0 items-center gap-md rounded-md px-md py-xs font-sans text-body-sm text-muted-foreground no-underline pointer-coarse:min-h-11",
        "transition duration-snap ease-snap hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring data-[active=true]:font-medium",
        appearance === "default"
          ? "hover:bg-accent data-[active=true]:bg-pulse/10 data-[active=true]:text-pulse"
          : "relative w-full data-[active=true]:text-pulse data-[active=true]:font-semibold data-[active=true]:before:absolute data-[active=true]:before:start-0 data-[active=true]:before:h-4 data-[active=true]:before:w-0.5 data-[active=true]:before:rounded-full data-[active=true]:before:bg-current",
        appearance === "rail" && "min-h-11 gap-lg px-lg font-medium md:min-h-12",
        appearance === "list" && "text-label leading-label",
        tone === "accent" && appearance === "default" && "hover:bg-primary/6 data-[active=true]:bg-primary/15 data-[active=true]:text-foreground",
        className,
      )}
    />
  );
}
