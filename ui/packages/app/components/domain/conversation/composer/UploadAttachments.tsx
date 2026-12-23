"use client";

import { formatUploadSize, type TurnUpload } from "@/lib/api/message-files";
import { uploadPath } from "@/lib/api/turn-download";
import { useFleetScope } from "../stream/FleetScope";
import { useState } from "react";
import { AttachmentPrimitive, ComposerPrimitive, useAuiEvent, useAuiState } from "@assistant-ui/react";
import { Button, Section } from "@agentsfleet/design-system";
import { CodeIcon, FileTextIcon, ImagesIcon, PackageIcon, PaperclipIcon, XIcon } from "@phosphor-icons/react/ssr";

/** Native attachment contexts own preparation, error state and removal. */
export function AddFiles() {
  const supported = useAuiState(state => state.thread.capabilities.attachments);
  if (!supported) return null;
  return <ComposerPrimitive.AddAttachment asChild><Button variant="ghost" size="icon-row" className="text-info pointer-coarse:size-11 [&_svg]:size-4.5" aria-label="Attach files" title="Attach files (up to 20 MiB each)">
    <PaperclipIcon aria-hidden="true" />
  </Button></ComposerPrimitive.AddAttachment>;
}

export function ComposerUploadAttachments() {
  // Each file completes independently. A valid sibling cannot acknowledge a rejection.
  const [errors, setErrors] = useState<readonly string[]>([]);
  useAuiEvent("composer.attachmentAddError", turn => setErrors(previous => [...new Set([...previous, turn.message])]));
  useAuiEvent("composer.send", () => setErrors([]));
  return <>
    {errors.length > 0 ? <div role="alert" className="flex items-center gap-sm text-label text-destructive">
      <Section aria-label="Attachment errors" tabIndex={0} className="max-h-32 flex-1 gap-xs overflow-y-auto wrap-anywhere focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring">
        {errors.map(error => <div key={error}>{error}</div>)}
      </Section>
      <Button variant="ghost" size="icon-sm" aria-label="Dismiss attachment error" onClick={() => setErrors([])}><XIcon aria-hidden="true" /></Button>
    </div> : null}
    <div className="upload-list mb-md">
      <ComposerPrimitive.Attachments>{() => <UploadAttachment />}</ComposerPrimitive.Attachments>
    </div>
  </>;
}

export function MessageUploadAttachments({uploads, turnId}: {uploads: readonly TurnUpload[]; turnId: string | null}) {
  const scope = useFleetScope();
  return uploads.length ? <div className="upload-list sent-files">{uploads.map(upload => {
    const path = scope && turnId ? uploadPath({...scope, turnId, uploadId: upload.id}) : null;
    const name = upload.name || "Unnamed file";
    const label = <><FileIcon name={name} /><bdi className="min-w-0 wrap-anywhere">{name}</bdi></>;
    const size = formatUploadSize(upload.size_bytes);
    return path
      ? <a key={upload.id} className="upload-chip" href={`/live${path}`} download title={size} aria-label={`Save as… ${name}`}>
          {label}<span className="file-save" aria-hidden="true">Save as…</span>
        </a>
      : <span key={upload.id} className="upload-chip" title={size}>{label}</span>;
  })}</div> : null;
}

export function FileIcon({name}: {name: string}) {
  if (/\.(png|jpe?g|webp)$/i.test(name)) return <ImagesIcon aria-hidden="true" />;
  if (/\.zip$/i.test(name)) return <PackageIcon aria-hidden="true" />;
  if (/\.(py|ts)$/i.test(name)) return <CodeIcon aria-hidden="true" />;
  return <FileTextIcon aria-hidden="true" />;
}

function DraftFilename({name}: {name: string}) {
  const suffix = name.match(/.([.][a-z0-9]{1,10})$/i)?.[1] ?? "";
  const stem = name.slice(0, name.length - suffix.length);
  return <span className="upload-name" title={name} dir="ltr">{stem}<bdi>{suffix}</bdi></span>;
}

function UploadAttachment() {
  const {name} = useAuiState(state => state.attachment);
  return <AttachmentPrimitive.Root className="upload-chip upload-draft">
    <FileIcon name={name} />
    <DraftFilename name={name} />
    <AttachmentPrimitive.Remove asChild>
      <Button variant="ghost" size="icon-sm" aria-label="Remove attachment" aria-description={name}><XIcon aria-hidden="true" /></Button>
    </AttachmentPrimitive.Remove>
  </AttachmentPrimitive.Root>;
}
