"use client";

import { useState } from "react";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@agentsfleet/design-system";
import AddSecretForm, { SECRET_FORM_MODE } from "./AddSecretForm";
import type { SignInShape } from "@/lib/api/secrets-types";

export type EditSecretDialogProps = {
  workspaceId: string;
  name: string;
  initialHost?: string;
  initialShape?: SignInShape;
  open: boolean;
  onOpenChange: (open: boolean) => void;
};

/** Stored values are write-only; replacement uses the same sign-in form as creation. */
export default function EditSecretDialog({
  workspaceId,
  name,
  initialHost,
  initialShape,
  open,
  onOpenChange,
}: EditSecretDialogProps) {
  const [pending, setPending] = useState(false);
  const close = () => {if (!pending) onOpenChange(false);};
  return <Dialog open={open} onOpenChange={close}>
    <DialogContent className="ph-no-capture ph-no-record" closeDisabled={pending}>
      <DialogHeader>
        <DialogTitle>Replace secret</DialogTitle>
        <DialogDescription>
          <span className="mb-md block font-medium text-foreground">“{name}”</span>Re-enter every field you want to keep. Saving replaces all fields.
        </DialogDescription>
      </DialogHeader>
      {open ? <AddSecretForm key={name} workspaceId={workspaceId} initialName={name}
        initialHost={initialHost} initialShape={initialShape} mode={SECRET_FORM_MODE.REPLACE}
        onPendingChange={setPending} onCancel={close} onDone={() => onOpenChange(false)} /> : null}
    </DialogContent>
  </Dialog>;
}
