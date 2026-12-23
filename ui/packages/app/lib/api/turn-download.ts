import { z } from "zod";

type UploadLocation = { workspaceId: string; fleetId: string; turnId: string; uploadId: string };
const id = z.uuidv7();

/** Use recorded identities only. A filename or a path from Markdown is never a route. */
export function uploadPath({workspaceId, fleetId, turnId, uploadId}: UploadLocation) {
  if (![workspaceId, fleetId, turnId, uploadId].every(value => id.safeParse(value).success)) return null;
  return `/v1/workspaces/${workspaceId}/fleets/${fleetId}/turns/${turnId}/uploads/${uploadId}/download`;
}
