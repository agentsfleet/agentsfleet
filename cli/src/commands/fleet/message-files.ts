import { open } from "node:fs/promises";
import { basename } from "node:path";
import { Effect } from "effect";
import { ValidationError } from "../../errors/index.ts";

export interface AttachedFile {
  readonly name: string;
  /** Still on disk: the request reads it when it is sent. */
  readonly content: Blob;
}

const JSON_CONTENT_TYPE = "application/json" as const;
const OCTET_STREAM = "application/octet-stream" as const;
const PART_REQUEST = "request" as const;
const PART_FILE = "file" as const;
const ATTACH_SUGGESTION = "Provide a readable file path to --attach." as const;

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
    form.append(PART_FILE, file.content, file.name);
  }
  return form;
}

function readAttachedFile(filePath: string): Effect.Effect<AttachedFile, ValidationError> {
  return Effect.tryPromise({
    try: () => fileOnDisk(filePath),
    catch: () => new ValidationError({
      detail: `Unable to read attached file: ${filePath}`,
      suggestion: ATTACH_SUGGESTION,
    }),
  }).pipe(Effect.map((content) => ({ name: basename(filePath), content })));
}

/** Opens the file once, so a path that cannot be sent is refused before any request. */
async function fileOnDisk(filePath: string): Promise<Blob> {
  const handle = await open(filePath);
  try {
    if ((await handle.stat()).isDirectory()) throw new Error("a directory is not a file");
  } finally {
    await handle.close();
  }
  return Bun.file(filePath, { type: OCTET_STREAM });
}
