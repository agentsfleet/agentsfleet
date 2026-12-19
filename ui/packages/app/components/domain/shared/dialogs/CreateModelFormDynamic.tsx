"use client";

import type { ComponentProps } from "react";
import nextDynamic from "next/dynamic";

// Client shim for the "Create model" form so the /settings/models initial
// bundle stays light until interaction opens the dialog.
const InnerCreateModelForm = nextDynamic(
  () =>
    import("@/app/(dashboard)/w/[workspaceId]/settings/models/components/CreateModelForm").then(
      (mod) => ({ default: mod.CreateModelForm }),
    ),
  { ssr: false, loading: () => null },
);

export default function CreateModelFormDynamic(
  props: ComponentProps<typeof InnerCreateModelForm>,
) {
  return <InnerCreateModelForm {...props} />;
}
