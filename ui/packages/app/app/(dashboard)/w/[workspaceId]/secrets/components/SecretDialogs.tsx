"use client";

import { ConfirmDialog } from "@agentsfleet/design-system";
import EditSecretDialogDynamic from "@/components/domain/shared/dialogs/EditSecretDialogDynamic";
import type { Secret } from "@/lib/api/secrets";
import { SECRET_KIND } from "@/lib/api/secrets-types";
import {
  DELETE_CONNECTION_CONFIRM,
  DELETE_SECRET_CONFIRM,
  DELETE_SECRET_DESCRIPTION,
  deleteConnectionDescription,
} from "../copy";

export function SecretDialogs({
  workspaceId,
  editTarget,
  target,
  connection,
  error,
  onEditClose,
  onDeleteClose,
  onConfirmDelete,
}: {
  workspaceId: string;
  editTarget: Secret | null;
  target: string | null;
  connection: string | undefined;
  error: string | null;
  onEditClose: () => void;
  onDeleteClose: () => void;
  onConfirmDelete: (name: string) => Promise<void>;
}) {
  const initialHost = editTarget?.kind === SECRET_KIND.custom_secret ? editTarget.host : undefined;
  const initialShape = editTarget?.kind === SECRET_KIND.custom_secret ? editTarget.shape : undefined;
  return (
    <>
      <EditSecretDialogDynamic
        workspaceId={workspaceId}
        name={editTarget?.name ?? ""}
        initialHost={initialHost}
        initialShape={initialShape}
        open={editTarget !== null}
        onOpenChange={onEditClose}
      />
      <ConfirmDialog
        open={target !== null}
        onOpenChange={onDeleteClose}
        title="Delete secret?"
        description={<><span className="mb-md block font-medium text-foreground">“{target}”</span>{connection ? deleteConnectionDescription(connection) : DELETE_SECRET_DESCRIPTION}</>}
        confirmLabel={connection ? DELETE_CONNECTION_CONFIRM : DELETE_SECRET_CONFIRM}
        intent="destructive"
        errorMessage={error}
        // The promise reaches the dialog so it can hold both buttons disabled
        // and read "Working…" until the delete has settled.
        onConfirm={target ? () => onConfirmDelete(target) : undefined}
      />
    </>
  );
}
