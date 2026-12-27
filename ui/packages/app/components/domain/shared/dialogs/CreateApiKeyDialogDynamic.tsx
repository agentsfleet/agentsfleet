"use client";

import nextDynamic from "next/dynamic";
import type { ComponentProps } from "react";
import { Skeleton } from "@agentsfleet/design-system";

// Render the trigger with the page so Next can preload its code before
// hydration. Keep the dialog's form dependencies in a separate chunk.
const InnerCreateApiKeyDialog = nextDynamic(
  () =>
    import(
      "@/app/(dashboard)/settings/security/components/CreateApiKeyDialog"
    ).then((mod) => ({ default: mod.default })),
  { loading: () => <Skeleton className="h-8 w-32 rounded-md" /> },
);

export default function CreateApiKeyDialogDynamic(
  props: ComponentProps<typeof InnerCreateApiKeyDialog>,
) {
  return <InnerCreateApiKeyDialog {...props} />;
}
