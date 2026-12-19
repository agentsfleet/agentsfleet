"use client";

import { CreationHeader } from "@agentsfleet/design-system";
import { LockKeyIcon } from "@phosphor-icons/react/ssr";
import { SecretValueNotice } from "./SecretValueNotice";

export function AddSecretDialogHeader({ title }: { title: string }) {
  return (
    <CreationHeader title={title} icon={<LockKeyIcon size={18} />}>
      <SecretValueNotice />
    </CreationHeader>
  );
}
