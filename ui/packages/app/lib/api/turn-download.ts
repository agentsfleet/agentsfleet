import { z } from "zod";

type Turn = {workspaceId: string; fleetId: string; turnId: string};
type UploadLocation = Turn & {uploadId: string};
const id = z.uuidv7();

/** Use recorded identities only. A filename or a path from Markdown is never a route. */
export function uploadPath({workspaceId, fleetId, turnId, uploadId}: UploadLocation) {
  if (![workspaceId, fleetId, turnId, uploadId].every(value => id.safeParse(value).success)) return null;
  return `/v1/workspaces/${workspaceId}/fleets/${fleetId}/turns/${turnId}/uploads/${uploadId}/download`;
}

export const ArtifactSchema = z.object({
  id, reference: z.string().startsWith("/workspace/"), size_bytes: z.number().int().nonnegative(),
  sha256: z.string().regex(/^[0-9a-f]{64}$/), available: z.boolean(),
  progress: z.object({received_bytes:z.number().int().nonnegative(),
    state:z.enum(["preparing","uploading","ready","interrupted","cancelled","expired"])}).optional(),
});
export type Artifact = z.infer<typeof ArtifactSchema>;

export function artifactPath({workspaceId, fleetId, turnId, artifactId}: Turn & {artifactId: string}) {
  if (![workspaceId, fleetId, turnId, artifactId].every(value => id.safeParse(value).success)) return null;
  return `/v1/workspaces/${workspaceId}/fleets/${fleetId}/turns/${turnId}/artifacts/${artifactId}/download`;
}
