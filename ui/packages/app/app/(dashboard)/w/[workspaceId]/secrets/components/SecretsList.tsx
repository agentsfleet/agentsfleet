"use client";

import { useOptimistic, useState, useTransition } from "react";
import dynamic from "next/dynamic";
import { useRouter } from "next/navigation";
import { EmptyState, Section } from "@agentsfleet/design-system";
import { deleteSecretAction } from "../actions";
import { directVoidOrAction } from "@/lib/auth/browser-api";
import type { Secret } from "@/lib/api/secrets";
import { isDefiniteRefusal } from "@/lib/api/errors";
import { presentErrorString } from "@/lib/errors";
import { renderSecretAccess, SecretActions, SecretHostCell, SecretNameCell, secretType } from "./secret-row-cells";

const SecretDialogs = dynamic(
  () => import("./SecretDialogs").then(module => module.SecretDialogs),
  { ssr: false },
);

type Props = {
  workspaceId: string;
  secrets: Secret[];
  protectedSecretName?: string | null;
  /** Secret name → app display name, for each live connection. */
  connections?: Readonly<Record<string, string>>;
};

// This list has no sorting, filtering or pagination. Keep the table tokens and
// responsive container without building a client-side table model.
const RESPONSIVE = "hidden @min-[40rem]/data-table:table-cell";

function SecretTable({
  secrets,
  pending,
  protectedSecretName,
  onEdit,
  onDelete,
}: {
  secrets: Secret[];
  pending: boolean;
  protectedSecretName: string | null;
  onEdit: (name: string) => void;
  onDelete: (name: string) => void;
}) {
  if (!secrets.length && !pending) return <EmptyState title="Nothing to show yet" />;
  return <div data-slot="data-table" data-testid="data-table" data-surface="panel"
    className="@container/data-table flex min-h-0 w-full flex-1 flex-col overflow-hidden rounded-md border border-border bg-table-row">
    <Section tabIndex={0} aria-label="Stored secrets, scrollable"
      className="block min-h-0 flex-1 overflow-auto overscroll-x-contain focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-pulse @max-[16rem]/data-table:[--table-cell-inline:var(--sp-md)]">
      <table aria-busy={pending} className="w-full min-w-full border-collapse font-sans text-body-sm">
        <caption className="sr-only">Stored secrets</caption>
        <thead className="bg-table-header">
          <tr className="text-left text-eyebrow text-text-dim [&>th]:h-11 [&>th]:border-b [&>th]:border-border-subtle [&>th]:px-table-inline [&>th]:py-lg [&>th]:font-semibold">
            <th scope="col">Name</th>
            <th scope="col" className={RESPONSIVE}>Type</th>
            <th scope="col" className={RESPONSIVE}>Sends to</th>
            <th scope="col" className={RESPONSIVE}>Value</th>
            <th scope="col" className={RESPONSIVE}>Available to</th>
            <th scope="col" className="text-right"><span className="sr-only">Actions</span></th>
          </tr>
        </thead>
        <tbody>{secrets.map(secret => {
          const access = renderSecretAccess(secret);
          return <tr key={secret.name}
            className="border-b border-table-divider bg-table-row leading-label text-foreground last:border-b-0 even:bg-table-row-alternate focus-within:bg-table-row-hover hover:bg-table-row-hover [&>td]:h-12 [&>td]:px-table-inline [&>td]:py-table-block [&>td]:align-middle">
            <td className="font-medium"><SecretNameCell secret={secret} access={access} /></td>
            <td className={RESPONSIVE}>{secretType(secret)}</td>
            <td className={RESPONSIVE}><SecretHostCell secret={secret} /></td>
            <td className={RESPONSIVE}><span className="text-text-dim">Hidden</span></td>
            <td className={RESPONSIVE}>{access}</td>
            <td className="text-right"><SecretActions secret={secret} pending={pending}
              protectedFromDelete={protectedSecretName === secret.name} onEdit={onEdit} onDelete={onDelete} /></td>
          </tr>;
        })}</tbody>
      </table>
    </Section>
  </div>;
}

export default function SecretsList({
  workspaceId,
  secrets,
  protectedSecretName = null,
  connections = {},
}: Props) {
  const router = useRouter();
  const [pending, startTransition] = useTransition();
  const [target, setTarget] = useState<string | null>(null);
  const [editTarget, setEditTarget] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  // The row leaves the table the moment the operator confirms; the server is
  // told inside the same transition. A rejected delete ends that transition and
  // React restores the row from the server-rendered list on its own — the same
  // shape the fleet actions menu uses, so nothing here has to put it back.
  const [visibleSecrets, hideSecret] = useOptimistic(
    secrets,
    (current: Secret[], removedName: string) => current.filter((secret) => secret.name !== removedName),
  );

  // Resolves when the transition settles, so the dialog can hold its buttons
  // disabled and read "Working…" until then (the fleet actions menu's shape). A
  // confirm that returned at once would leave the dialog live, and a second
  // click would send a second delete.
  function onConfirmDelete(name: string): Promise<void> {
    if (name === protectedSecretName) return Promise.resolve();
    setError(null);
    return new Promise<void>((resolve) => {
      startTransition(async () => {
        try {
          hideSecret(name);
          const result = await deleteSecretDirectOrAction(workspaceId, name);
          if (!result.ok) {
            setError(
              presentErrorString({
                errorCode: result.errorCode,
                message: result.error,
                action: "delete the secret",
              }),
            );
            // A refusal the server made is a no-op: the row is back when the
            // transition ends. A failure whose outcome is unknown — a timeout,
            // a transport fault, a gateway error — may have deleted the row
            // anyway, and the re-read makes its return or absence server truth.
            if (!isDefiniteRefusal(result.status)) router.refresh();
            return;
          }
          setTarget(null);
          router.refresh();
        } finally {
          resolve();
        }
      });
    });
  }

  return (
    <div className="flex min-h-0 flex-col gap-lg">
      <SecretTable
        secrets={visibleSecrets}
        pending={pending}
        protectedSecretName={protectedSecretName}
        onEdit={(name) => {
          setError(null);
          setEditTarget(name);
        }}
        onDelete={(name) => {
          setError(null);
          setTarget(name);
        }}
      />
      {(target !== null || editTarget !== null) && <SecretDialogs
        workspaceId={workspaceId}
        editTarget={secrets.find((s) => s.name === editTarget) ?? null}
        target={target}
        connection={target !== null && Object.hasOwn(connections, target) ? connections[target] : undefined}
        error={error}
        onEditClose={() => setEditTarget(null)}
        onDeleteClose={() => {
          setTarget(null);
          setError(null);
        }}
        onConfirmDelete={onConfirmDelete}
      />}
    </div>
  );
}

function deleteSecretDirectOrAction(workspaceId: string, name: string) {
  return directVoidOrAction(
    `/v1/workspaces/${encodeURIComponent(workspaceId)}/secrets/${encodeURIComponent(name)}`,
    { method: "DELETE" },
    () => deleteSecretAction(workspaceId, name),
  );
}
