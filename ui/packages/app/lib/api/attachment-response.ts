import { API_ORIGIN } from "@/lib/api/client";
import { proxyReadTimeoutMs } from "@/lib/api/timeouts";
import { credential } from "@/lib/auth/credential";

const privateHeaders = {"Cache-Control": "private, no-store", "X-Content-Type-Options": "nosniff"};

function refused(status: number) {
  return new Response(null, {status, headers: privateHeaders});
}

export async function attachmentResponse(request: Request, path: string | null) {
  if (!path) return refused(400);
  const token = await credential();
  if (!token) return refused(401);
  // Limit time to headers. A slow, healthy body can take much longer to download.
  const controller = new AbortController();
  const timeout = setTimeout(() => controller.abort(), proxyReadTimeoutMs());
  try {
    const range = request.headers.get("range");
    const upstream = await fetch(API_ORIGIN + path, {
      headers: {Authorization: `Bearer ${token}`, ...(range ? {Range: range} : {})},
      cache: "no-store", redirect: "error",
      signal: AbortSignal.any([request.signal, controller.signal]),
    });
    const disposition = upstream.headers.get("content-disposition");
    const contentRange = upstream.headers.get("content-range");
    if (upstream.status === 416 && contentRange) {
      await upstream.body?.cancel();
      return new Response(null, {status: 416, headers: {...privateHeaders, "Content-Range": contentRange}});
    }
    const partial = upstream.status === 206 && range && contentRange;
    if ((upstream.status !== 200 && !partial) || !disposition?.startsWith("attachment;") || !upstream.body) {
      await upstream.body?.cancel();
      return refused(upstream.status >= 400 ? upstream.status : 502);
    }
    const headers = new Headers({...privateHeaders, "Content-Type": "application/octet-stream", "Content-Disposition": disposition});
    const length = upstream.headers.get("content-length");
    if (length && !upstream.headers.has("content-encoding")) headers.set("Content-Length", length);
    if (partial) headers.set("Content-Range", partial);
    if (upstream.headers.get("accept-ranges") === "bytes") headers.set("Accept-Ranges", "bytes");
    return new Response(upstream.body, {status: upstream.status, headers});
  } catch {
    return refused(502);
  } finally {
    clearTimeout(timeout);
  }
}
