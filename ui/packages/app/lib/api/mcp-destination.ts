export type McpDestinationAuthKind = "none" | "bearer_secret" | "header_secret";

export type McpDestination = {
  endpoint_url: string;
  auth_kind: McpDestinationAuthKind;
  auth_header: string | null;
};

/**
 * Reports whether an edited server preserves the saved credential's destination:
 * normalized HTTPS endpoint, auth kind, and (for `header_secret`) case-insensitive header name.
 */
export function sameMcpDestination(
  server: McpDestination | null | undefined,
  nextEndpoint: string,
  nextAuth: McpDestinationAuthKind,
  nextHeader: string | null,
): boolean {
  if (!server || server.auth_kind !== nextAuth) return false;
  if (!URL.canParse(server.endpoint_url) || !URL.canParse(nextEndpoint)) return false;
  const prevUrl = new URL(server.endpoint_url);
  const nextUrl = new URL(nextEndpoint);
  if (prevUrl.protocol !== "https:" || nextUrl.protocol !== "https:") return false;
  if (prevUrl.href !== nextUrl.href) return false;
  if (nextAuth !== "header_secret") return true;
  return (server.auth_header ?? "").trim().toLowerCase() === (nextHeader ?? "").trim().toLowerCase();
}
