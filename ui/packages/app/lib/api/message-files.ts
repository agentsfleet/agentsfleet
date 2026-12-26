import type { AttachmentAdapter, CompleteAttachment, PendingAttachment } from "@assistant-ui/react";
import { v7 } from "uuid";
import { z } from "zod";

// The daemon's multipart reader enforces this ceiling on each file.
export const MAX_UPLOAD_BYTES = 20 * 1024 * 1024;
export const DIRECT_FILES_UNAVAILABLE = "Files need a signed-in browser session with direct API access.";
export const TurnUploadSchema = z.object({
  id: z.string(), name: z.string().nullish().transform((value) => value ?? null), media_type: z.string(), size_bytes: z.number().int().nonnegative(),
});
export type TurnUpload = z.infer<typeof TurnUploadSchema>;

export function formatUploadSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Number((bytes / 1024).toFixed(1))} KiB`;
  return `${Number((bytes / (1024 * 1024)).toFixed(1))} MiB`;
}

export function oversizeFileError(files: readonly File[]): string | null {
  const oversize = files.find(file => file.size > MAX_UPLOAD_BYTES);
  return oversize ? oversizeMessage(oversize) : null;
}

export function buildMultipartRequest(request: object, files: readonly File[]): FormData {
  const body = new FormData();
  body.append("request", new Blob([JSON.stringify(request)], {type: "application/json"}));
  for (const file of files) {
    checkSize(file);
    body.append("file", file, file.name);
  }
  return body;
}

export function messageFiles(message: {attachments?: readonly {file?: File}[]}): File[] {
  return (message.attachments ?? []).flatMap(({file}) => file ? [file] : []);
}

// A restored draft keeps its immutable File objects. A newly selected file is a new operation.
export function sameFiles(first: readonly (File | undefined)[], second: readonly File[]): boolean {
  return first.length === second.length && first.every((file, index) => file === second[index]);
}

export class FileAttachmentAdapter implements AttachmentAdapter {
  constructor(readonly accept: "*/*" | "*" = "*/*") {}

  // assistant-ui's fileMatchesAccept recognizes only "*" for arbitrary or missing MIME types.
  static forComposer() {
    return new FileAttachmentAdapter("*");
  }

  async add({file}: {file: File}): Promise<PendingAttachment> {
    checkSize(file);
    return {id: v7(), type: "file", file, name: file.name, contentType: file.type,
      status: {type: "requires-action", reason: "composer-send"}};
  }

  async send(attachment: PendingAttachment): Promise<CompleteAttachment> {
    checkSize(attachment.file);
    return {...attachment, status: {type: "complete"}, content: []};
  }

  async remove(): Promise<void> { /* The composer owns the only staged copy. */ }
}

function oversizeMessage(file: File): string {
  return `${file.name} exceeds the 20 MiB file limit.`;
}

function checkSize(file: File): void {
  if (file.size > MAX_UPLOAD_BYTES) throw new Error(oversizeMessage(file));
}
