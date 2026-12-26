import type { AttachmentAdapter, CompleteAttachment, PendingAttachment } from "@assistant-ui/react";
import { v7 } from "uuid";
import { z } from "zod";

export const DIRECT_FILES_UNAVAILABLE = "Files can be sent only while you are signed in. Reload this page and try again.";
export const TurnUploadSchema = z.object({
  id: z.string(), name: z.string().nullish().transform((value) => value ?? null), media_type: z.string(), size_bytes: z.number().int().nonnegative(),
});
export type TurnUpload = z.infer<typeof TurnUploadSchema>;

const BYTES_PER_KIB = 1024;
const BYTES_PER_MIB = BYTES_PER_KIB * BYTES_PER_KIB;

export function formatUploadSize(bytes: number): string {
  if (bytes < BYTES_PER_KIB) return `${bytes} B`;
  if (bytes < BYTES_PER_MIB) return `${Number((bytes / BYTES_PER_KIB).toFixed(1))} KiB`;
  return `${Number((bytes / BYTES_PER_MIB).toFixed(1))} MiB`;
}

export function buildMultipartRequest(request: object, files: readonly File[]): FormData {
  const body = new FormData();
  body.append("request", new Blob([JSON.stringify(request)], {type: "application/json"}));
  for (const file of files) body.append("file", file, file.name);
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
    return {id: v7(), type: "file", file, name: file.name, contentType: file.type,
      status: {type: "requires-action", reason: "composer-send"}};
  }

  async send(attachment: PendingAttachment): Promise<CompleteAttachment> {
    return {...attachment, status: {type: "complete"}, content: []};
  }

  async remove(): Promise<void> { /* The composer owns the only staged copy. */ }
}
