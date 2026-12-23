import { API_ORIGIN } from "@/lib/api/client";
import { proxyReadTimeoutMs } from "@/lib/api/timeouts";
import { uploadPath } from "@/lib/api/turn-download";
import { credential } from "@/lib/auth/credential";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

type Params = {params: Promise<Parameters<typeof uploadPath>[0]>};
const privateHeaders = {"Cache-Control": "private, no-store", "X-Content-Type-Options": "nosniff"};

function refused(status: number) {
  return new Response(null, {status, headers: privateHeaders});
}

export async function GET(request: Request, {params}: Params) {
  const path = uploadPath(await params);
  if (!path) return refused(400);
  const token = await credential();
  if (!token) return refused(401);
  try {
    const upstream = await fetch(API_ORIGIN + path, {
      headers: {Authorization: `Bearer ${token}`},
      cache: "no-store", redirect: "error",
      signal: AbortSignal.any([request.signal, AbortSignal.timeout(proxyReadTimeoutMs())]),
    });
    const disposition = upstream.headers.get("content-disposition");
    if (upstream.status !== 200 || !disposition?.startsWith("attachment;") || !upstream.body) {
      await upstream.body?.cancel();
      return refused(upstream.status >= 400 ? upstream.status : 502);
    }
    const headers = new Headers({...privateHeaders, "Content-Type": "application/octet-stream", "Content-Disposition": disposition});
    const length = upstream.headers.get("content-length");
    if (length && !upstream.headers.has("content-encoding")) headers.set("Content-Length", length);
    return new Response(upstream.body, {headers});
  } catch {
    return refused(502);
  }
}
