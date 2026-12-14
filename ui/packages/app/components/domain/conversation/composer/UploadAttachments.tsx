"use client";

import { OverflowLabel } from "@/components/shared/OverflowLabel";
import { useState } from "react";
import { AttachmentPrimitive, ComposerPrimitive, MessagePrimitive, useAuiEvent, useAuiState } from "@assistant-ui/react";
import { Button, cn } from "@agentsfleet/design-system";
import { FileTextIcon, PaperclipIcon, XIcon } from "@phosphor-icons/react/ssr";

/** Native attachment contexts own preparation, error state and removal. */
export function AddUploadPreview({imageOnly}: {imageOnly: boolean}) {
  const supported = useAuiState(state => state.thread.capabilities.attachments);
  if (!supported) return null;
  return <ComposerPrimitive.AddAttachment asChild><Button variant="ghost" size="icon-row" className="text-info pointer-coarse:size-11 [&_svg]:size-4.5" aria-label={imageOnly ? "Attach an image" : "Attach an image or preview file"} title={imageOnly ? "Attach an image · up to 5 MiB" : "Attach an image or preview file"}>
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
    <ComposerPrimitive.Attachments>{() => <UploadAttachment removable />}</ComposerPrimitive.Attachments>
  </>;
}

export function MessageUploadAttachments({preparing}: {preparing?: boolean}) {
  const count = useAuiState(state => (state.message.submission?.attachments ?? state.message.attachments ?? []).length);
  if (!count) return null;
  return <div className="mb-lg flex min-w-0 flex-wrap gap-sm"><MessagePrimitive.Attachments>{() => <UploadAttachment preparing={preparing} message />}</MessagePrimitive.Attachments></div>;
}

function UploadAttachment({removable, preparing, message}: {removable?: boolean; preparing?: boolean; message?: boolean}) {
  const {status, name, type} = useAuiState(state => state.attachment);
  const image = type === "image";
  const uploading = status.type === "running" || (preparing && status.type !== "complete" && status.type !== "incomplete");
  const description = image ? "Image attachment" : "Preview upload. The file is not stored or analyzed.";
  return <AttachmentPrimitive.Root title={description} className={cn("min-h-9 min-w-0 grid-cols-[minmax(0,1fr)_auto] items-center gap-md rounded-control border border-border py-sm text-eyebrow leading-normal", message ? "inline-flex max-w-full flex-wrap bg-card px-lg" : "grid bg-muted px-lg")}>
    <span className="flex min-w-0 items-center gap-md"><FileTextIcon className="size-4 shrink-0" aria-hidden="true" />{message ? <span className="min-w-0 wrap-anywhere" title={name}><AttachmentPrimitive.Name /></span>
      : <OverflowLabel className="min-w-0 flex-1" title={name}><AttachmentPrimitive.Name /></OverflowLabel>}</span>
    {removable || !message || status.type !== "complete" ? <span className="flex shrink-0 items-center gap-md"><span data-chat-loading={uploading} className="whitespace-nowrap text-eyebrow text-muted-foreground">{uploading ? "Uploading…" : image ? "Image" : "Preview"}</span>
      {removable ? <AttachmentPrimitive.Remove asChild><Button variant="ghost" size="icon-sm" aria-label="Remove attachment"><XIcon aria-hidden="true" /></Button></AttachmentPrimitive.Remove> : null}
    </span> : <span className="sr-only">{description}</span>}
    {status.type === "incomplete" ? <output className="col-span-full break-words text-destructive">{status.message || "Upload failed. Remove this file and try again."}</output> : null}
  </AttachmentPrimitive.Root>;
}
