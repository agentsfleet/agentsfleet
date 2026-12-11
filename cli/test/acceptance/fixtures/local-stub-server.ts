/**
 * Tiny local HTTP server for tests that need a backend "shape" but not a
 * real one — `agentsfleet login` SIGINT semantics, --no-open behavior, etc.
 *
 * Responds to:
 *   GET  /v1/auth/cli-config            → { issuer, client_id, app_url }
 *   POST /oauth/device_authorization    → { device_code, user_code, verification_uri, expires_in, interval }
 *   POST /oauth/token                   → { error: "authorization_pending" } (forever — caller decides when to interrupt)
 *   GET  /v1/users/me                   → { scopes } when the policy sets `scopes` (counted)
 *
 * Everything else returns 404. No persistence, no auth, no concurrency
 * concerns — each test gets its own server bound to an ephemeral port.
 */

import http from "node:http";
import type { AddressInfo } from "node:net";

export interface LocalStubPolicy {
  readonly appUrl?: string;
  readonly clientId?: string;
  // When set, the identity read answers with these scopes; scoped help reads them.
  readonly scopes?: ReadonlyArray<string>;
}

export interface LocalStubHandle {
  readonly baseUrl: string;
  // How many identity reads the server has answered.
  identityReads(): number;
  close(): Promise<void>;
}

export async function startLocalStubServer(opts?: LocalStubPolicy): Promise<LocalStubHandle> {
  const policy: LocalStubPolicy = opts ?? {};
  let identityReads = 0;
  let baseUrl = "";
  const server = http.createServer((req, res) => {
    const reqUrl = req.url ?? "";
    if (req.method === "GET" && reqUrl === "/v1/users/me" && policy.scopes !== undefined) {
      identityReads += 1;
      respondJson(res, 200, { scopes: policy.scopes });
      return;
    }
    if (req.method === "GET" && reqUrl === "/v1/auth/cli-config") {
      respondJson(res, 200, {
        issuer: baseUrl,
        client_id: policy.clientId ?? "stub_cli_client_id",
        app_url: policy.appUrl ?? "https://app.stub.local",
      });
      return;
    }
    if (req.method === "POST" && reqUrl === "/oauth/device_authorization") {
      respondJson(res, 200, {
        device_code: "dev_code_stub",
        user_code: "STUB-CODE",
        verification_uri: `${policy.appUrl ?? "https://app.stub.local"}/oauth/device`,
        expires_in: 600,
        interval: 1,
      });
      return;
    }
    if (req.method === "POST" && reqUrl === "/oauth/token") {
      respondJson(res, 400, { error: "authorization_pending" });
      return;
    }
    respondJson(res, 404, { error_code: "NOT_FOUND", detail: `no route: ${req.method} ${reqUrl}` });
  });

  await new Promise<void>((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => resolve());
  });

  const address = server.address() as AddressInfo;
  baseUrl = `http://127.0.0.1:${address.port}`;

  return {
    baseUrl,
    identityReads: () => identityReads,
    close: () => new Promise<void>((resolve) => server.close(() => resolve())),
  };
}

function respondJson(res: http.ServerResponse, status: number, body: unknown): void {
  const payload = JSON.stringify(body);
  res.writeHead(status, {
    "content-type": "application/json",
    "content-length": Buffer.byteLength(payload),
  });
  res.end(payload);
}
