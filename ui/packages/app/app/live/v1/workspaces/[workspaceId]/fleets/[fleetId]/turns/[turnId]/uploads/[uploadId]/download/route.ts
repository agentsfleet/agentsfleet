import { attachmentResponse } from "@/lib/api/attachment-response";
import { uploadPath } from "@/lib/api/turn-download";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

type Params = {params: Promise<Parameters<typeof uploadPath>[0]>};

export async function GET(request: Request, {params}: Params) {
  return attachmentResponse(request, uploadPath(await params));
}
