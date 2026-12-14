"use client";

import { useState } from "react";
import {
  Dialog,
  DialogContent,
  CreationHeader,
  DialogTrigger,
  Button,
} from "@agentsfleet/design-system";
import { LockKeyIcon, PlusIcon } from "@phosphor-icons/react/ssr";
import AddSecretFormDynamic from "@/components/domain/shared/dialogs/AddSecretFormDynamic";
import { SecretValueNotice } from "./SecretValueNotice";

const ADD_SECRET_TRIGGER_LABEL = "Add secret";

export default function AddSecretDialog({ workspaceId }: { workspaceId: string }) {
  const [open, setOpen] = useState(false);
  const [pending, setPending] = useState(false);

  return (
    <Dialog open={open} onOpenChange={next => {if (!pending) setOpen(next);}}>
      <DialogTrigger asChild>
        <Button type="button" size="sm">
          <PlusIcon size={16} />
          {ADD_SECRET_TRIGGER_LABEL}
        </Button>
      </DialogTrigger>
      <DialogContent closeDisabled={pending}>
        <CreationHeader title={ADD_SECRET_TRIGGER_LABEL} icon={<LockKeyIcon size={18} />}>
          <SecretValueNotice />
        </CreationHeader>
        <AddSecretFormDynamic
          workspaceId={workspaceId}
          showValueNotice={false}
          onPendingChange={setPending}
          onDone={() => setOpen(false)}
          onCancel={() => setOpen(false)}
        />
      </DialogContent>
    </Dialog>
  );
}
