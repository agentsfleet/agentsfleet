"use client";

import { useState } from "react";
import dynamic from "next/dynamic";
import {
  Dialog,
  DialogContent,
  DialogTitle,
  DialogTrigger,
  Button,
} from "@agentsfleet/design-system";
import { PlusIcon } from "@phosphor-icons/react/ssr";
import AddSecretFormDynamic from "@/components/domain/shared/dialogs/AddSecretFormDynamic";

const ADD_SECRET_TRIGGER_LABEL = "Add secret";

const AddSecretDialogHeader = dynamic(
  () => import("./AddSecretDialogHeader").then(module => module.AddSecretDialogHeader),
  { ssr: false, loading: () => <DialogTitle>{ADD_SECRET_TRIGGER_LABEL}</DialogTitle> },
);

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
        <AddSecretDialogHeader title={ADD_SECRET_TRIGGER_LABEL} />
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
