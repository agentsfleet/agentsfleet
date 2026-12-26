// Read-only org GitHub repository and branch discovery proxy.

import { proxyTenantGithub } from "@/lib/api/workspace-proxy";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";
export const GET = proxyTenantGithub;
