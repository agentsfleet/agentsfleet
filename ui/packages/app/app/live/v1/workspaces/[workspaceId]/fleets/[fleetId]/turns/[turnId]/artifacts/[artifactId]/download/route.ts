import { proxyWorkspace } from "@/lib/api/workspace-proxy";
import { attachmentResponse } from "@/lib/api/attachment-response";
import { artifactPath } from "@/lib/api/turn-download";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";
// The hosting platform ends a response, a streaming one included, after 300
// seconds unless the route asks for longer. 800 is the most it allows on our
// plan (vercel.com/docs/functions/limitations). A literal, because Next reads
// route settings without running the file.
// limit: EX08
export const maxDuration = 800;

type Params = {params: Promise<Parameters<typeof artifactPath>[0]>};

export async function GET(request: Request, {params}: Params) {
  return attachmentResponse(request, artifactPath(await params));
}

export async function PATCH(request: Request, {params}: Params) {
  const {workspaceId, fleetId, turnId, artifactId} = await params;
  return proxyWorkspace(request, {params: Promise.resolve({workspaceId,
    resourcePath: ["fleets", fleetId, "turns", turnId, "artifacts", artifactId, "download"]})});
}
