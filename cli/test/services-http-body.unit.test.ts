import { expect, test } from "bun:test";
import { Effect, Layer, Option } from "effect";
import { CliConfig } from "../src/services/config.ts";
import { HttpClient, httpClientLayer } from "../src/services/http-client.ts";

test("a pre-encoded request body reaches the server unchanged", async () => {
  const bodies: string[] = [];
  const server = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: async request => {
    bodies.push(await request.text());
    return Response.json({ saved: true });
  } });
  const origin = `http://127.0.0.1:${server.port}`;
  const config = Layer.succeed(CliConfig, {
    apiUrl: origin, dashboardUrl: origin, accessToken: Option.none(), jsonMode: false,
    telemetryPosthogKey: "", telemetryPosthogHost: origin,
  });
  const encoded = '{"message":"Support triage"}';
  try {
    const response = await Effect.runPromise(Effect.gen(function* () {
      const http = yield* HttpClient;
      return yield* http.request({ path: "/save", method: "POST", body: encoded });
    }).pipe(Effect.provide(Layer.provide(httpClientLayer, config))));
    expect(response).toEqual({ saved: true });
    expect(bodies).toEqual([encoded]);
  } finally { await server.stop(true); }
});

test("a FormData body omits application/json Content-Type and arrives as multipart", async () => {
  const seen: { contentType: string; request: string; fileName: string }[] = [];
  const server = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: async request => {
    const contentType = request.headers.get("content-type") ?? "";
    const form = await request.formData();
    const reqPart = form.get("request") as Blob;
    const filePart = form.get("file") as File;
    seen.push({ contentType, request: await reqPart.text(), fileName: filePart.name });
    return Response.json({ uploaded: true });
  } });
  const origin = `http://127.0.0.1:${server.port}`;
  const config = Layer.succeed(CliConfig, {
    apiUrl: origin, dashboardUrl: origin, accessToken: Option.none(), jsonMode: false,
    telemetryPosthogKey: "", telemetryPosthogHost: origin,
  });
  const form = new FormData();
  form.append("request", new Blob(['{"message":""}'], { type: "application/json" }));
  form.append("file", new Blob(["abc"], { type: "application/octet-stream" }), "note.txt");
  try {
    const response = await Effect.runPromise(Effect.gen(function* () {
      const http = yield* HttpClient;
      return yield* http.request({ path: "/upload", method: "POST", body: form });
    }).pipe(Effect.provide(Layer.provide(httpClientLayer, config))));
    expect(response).toEqual({ uploaded: true });
    expect(seen).toHaveLength(1);
    expect(seen[0]?.contentType).toMatch(/^multipart\/form-data; boundary=/);
    expect(seen[0]?.contentType).not.toContain("application/json");
    expect(seen[0]?.request).toBe('{"message":""}');
    expect(seen[0]?.fileName).toBe("note.txt");
  } finally { await server.stop(true); }
});

test("a FormData body carrying operation_id retries on 429 and delivers intact file bytes", async () => {
  const seen: { request: string; fileName: string; fileBody: string }[] = [];
  let attempts = 0;
  const server = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: async request => {
    attempts += 1;
    const form = await request.formData();
    const reqPart = form.get("request") as Blob;
    const filePart = form.get("file") as File;
    seen.push({ request: await reqPart.text(), fileName: filePart.name, fileBody: await filePart.text() });
    if (attempts === 1) {
      return new Response(JSON.stringify({ error_code: "UZ-API-001", detail: "rate limited" }), {
        status: 429,
        headers: { "content-type": "application/json", "Retry-After": "0" },
      });
    }
    return Response.json({ uploaded: true });
  } });
  const origin = `http://127.0.0.1:${server.port}`;
  const config = Layer.succeed(CliConfig, {
    apiUrl: origin, dashboardUrl: origin, accessToken: Option.none(), jsonMode: false,
    telemetryPosthogKey: "", telemetryPosthogHost: origin,
  });
  const payload = JSON.stringify({ message: "hi", operation_id: "0199a0b0-0000-7000-8000-000000000011" });
  const form = new FormData();
  form.append("request", new Blob([payload], { type: "application/json" }));
  form.append("file", new Blob(["hello-file"], { type: "application/octet-stream" }), "note.txt");
  try {
    const response = await Effect.runPromise(Effect.gen(function* () {
      const http = yield* HttpClient;
      return yield* http.request({ path: "/upload", method: "POST", body: form });
    }).pipe(Effect.provide(Layer.provide(httpClientLayer, config))));
    expect(response).toEqual({ uploaded: true });
    expect(attempts).toBe(2);
    expect(seen).toEqual([
      { request: payload, fileName: "note.txt", fileBody: "hello-file" },
      { request: payload, fileName: "note.txt", fileBody: "hello-file" },
    ]);
  } finally { await server.stop(true); }
});
