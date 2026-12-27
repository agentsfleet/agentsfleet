"use client";

import nextDynamic from "next/dynamic";
import type { ComponentProps } from "react";
import { Skeleton } from "@agentsfleet/design-system";

// Render the trigger with the page so Next can preload its code before
// hydration. Keep the dialog's form dependencies in a separate chunk.
const InnerInviteDialog = nextDynamic(
  () =>
    import("@/app/(dashboard)/settings/members/components/InviteDialog").then((mod) => ({
      default: mod.default,
    })),
  { loading: () => <Skeleton className="h-8 w-24 rounded-md" /> },
);

export default function InviteDialogDynamic(props: ComponentProps<typeof InnerInviteDialog>) {
  return <InnerInviteDialog {...props} />;
}
