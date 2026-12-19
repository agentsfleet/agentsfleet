import { basename } from "node:path";
import { Effect } from "effect";
import { ValidationError } from "../../errors/index.ts";

export interface AttachedFile {
  readonly name: string;
  readonly bytes: Uint8Array<ArrayBuffer>;
}

export const MAX_UPLOAD_BYTES = 20 * 1024 * 1024;
const JSON_CONTENT_TYPE = "application/json" as const;
const OCTET_STREAM = "application/octet-stream" as const;
const PART_REQUEST = "request" as const;
const PART_FILE = "file" as const;
const ATTACH_SUGGESTION = "Provide a readable file path of at most 20 MiB to --attach." as const;

export function readAttachedFiles(
  paths: ReadonlyArray<string>,
): Effect.Effect<ReadonlyArray<AttachedFile>, ValidationError> {
  return Effect.forEach(paths, readAttachedFile);
}

export function buildMultipartBody(
  request: Record<string, unknown>,
  files: ReadonlyArray<AttachedFile>,
): FormData {
  const form = new FormData();
  form.append(PART_REQUEST, new Blob([JSON.stringify(request)], { type: JSON_CONTENT_TYPE }));
  for (const file of files) {
    form.append(PART_FILE, new Blob([file.bytes], { type: OCTET_STREAM }), file.name);
  }
  return form;
}

function readAttachedFile(filePath: string): Effect.Effect<AttachedFile, ValidationError> {
  return Effect.tryPromise({
    try: async () => {
      const file = Bun.file(filePath);
      // Slice bounds memory even if the source exceeds the limit or grows before open.
      return new Uint8Array(await file.slice(0, MAX_UPLOAD_BYTES + 1).arrayBuffer());
    },
    catch: () => new ValidationError({
      detail: `Unable to read attached file: ${filePath}`,
      suggestion: ATTACH_SUGGESTION,
    }),
  }).pipe(Effect.flatMap((bytes) => {
    if (bytes.byteLength > MAX_UPLOAD_BYTES) {
      return Effect.fail(new ValidationError({
        detail: `Attached file exceeds 20 MiB limit: ${filePath}`,
        suggestion: ATTACH_SUGGESTION,
      }));
    }
    return Effect.succeed({ name: basename(filePath), bytes });
  }));
}
