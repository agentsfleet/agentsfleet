"use client";

import { formatUploadSize, type TurnUpload } from "@/lib/api/message-files";
import { useState } from "react";
import { AttachmentPrimitive, ComposerPrimitive, useAuiEvent, useAuiState } from "@assistant-ui/react";
import { Button } from "@agentsfleet/design-system";
import { FileTextIcon, PaperclipIcon, XIcon } from "@phosphor-icons/react/ssr";

/** Native attachment contexts own preparation, error state and removal. */
export function AddFiles() {
  const supported = useAuiState(state => state.thread.capabilities.attachments);
  if (!supported) return null;
  return <ComposerPrimitive.AddAttachment asChild><Button variant="ghost" size="icon-row" className="text-info pointer-coarse:size-11 [&_svg]:size-4.5" aria-label="Attach files" title="Attach files (up to 20 MiB each)">
    <PaperclipIcon aria-hidden="true" />
  </Button></ComposerPrimitive.AddAttachment>;
}

export function ComposerUploadAttachments() {
  const [error, setError] = useState<string | null>(null);
  useAuiEvent("composer.attachmentAddError", turn => setError(turn.message));
  useAuiEvent("composer.attachmentAdd", () => setError(null));
  return <>
    {error ? <div role="alert" className="flex items-center gap-sm text-label text-destructive">
      <span className="min-w-0 flex-1 break-words">{error}</span>
      <Button variant="ghost" size="icon-sm" aria-label="Dismiss attachment error" onClick={() => setError(null)}><XIcon aria-hidden="true" /></Button>
    </div> : null}
    <div className="upload-list mb-md">
      <ComposerPrimitive.Attachments>{() => <UploadAttachment />}</ComposerPrimitive.Attachments>
    </div>
  </>;
}

export function MessageUploadAttachments({uploads}: {uploads: readonly TurnUpload[]}) {
  return uploads.length ? <div className="upload-list mb-lg">{uploads.map(upload =>
    <span key={upload.id} className="upload-chip">
      <FileTextIcon aria-hidden="true" /><span className="min-w-0 wrap-anywhere">{upload.name ?? "Unnamed file"}</span>
      <span className="upload-size">{formatUploadSize(upload.size_bytes)}</span>
    </span>)}</div> : null;
}

function DraftFilename({name}: {name: string}) {
  const suffix = name.match(/.([.][a-z0-9]{1,10})$/i)?.[1] ?? "";
  const stem = name.slice(0, name.length - suffix.length);
  return <span className="upload-name" title={name} dir="ltr">{stem}<bdi>{suffix}</bdi></span>;
}

function UploadAttachment() {
  const {name, file} = useAuiState(state => state.attachment);
  return <AttachmentPrimitive.Root className="upload-chip upload-draft">
    <FileTextIcon aria-hidden="true" />
    <DraftFilename name={name} />
    {file && <span className="upload-size">{formatUploadSize(file.size)}</span>}
    <AttachmentPrimitive.Remove asChild>
      <Button variant="ghost" size="icon-sm" aria-label="Remove attachment" aria-description={name}><XIcon aria-hidden="true" /></Button>
    </AttachmentPrimitive.Remove>
  </AttachmentPrimitive.Root>;
}
