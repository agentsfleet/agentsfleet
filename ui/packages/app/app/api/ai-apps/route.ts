import { publishedResource } from "@agentsfleet/design-system/ai-setup";
import { API_ORIGIN } from "@/lib/api/client";

// An independent request keeps an unresponsive server out of dashboard
// rendering, page refresh and the serial server-action queue.
export async function GET(request: Request) {
  try {
    const response = await fetch(new URL("/.well-known/oauth-protected-resource", API_ORIGIN), {
      cache: "no-store", signal: request.signal, redirect: "error",
    });
    if (response.status === 404) return new Response(null, {status: 404});
    if (!response.ok) return unreadable("unreachable");
    const resource = publishedResource(await response.json().catch(() => null));
    return resource ? Response.json({resource}) : unreadable("malformed");
  } catch {
    return unreadable("unreachable");
  }
}

function unreadable(reason: "unreachable" | "malformed") {
  process.stderr.write(JSON.stringify({event: "mcp_address_unreadable", reason}) + "\n");
  return new Response(null, {status: 502});
}
