import {ok} from "node:assert/strict";
import {readFileSync} from "node:fs";
import {createServer} from "node:http";
import {basename, dirname, resolve} from "node:path";

// A file: URL opens the image in Chromium. Serve only the approved page and its downloadable samples.
export async function withHumanAppDownloads(reference: string, run: (origin: string) => Promise<void>) {
  // Chromium handles native attachment downloads outside Playwright route interception.
  const server = createServer((req, res) => {
    const route = new URL(req.url ?? "/", "http://localhost").pathname;
    if (route === "/docs/human_app.html") {
      res.writeHead(200, {"Content-Type": "text/html; charset=utf-8"});
      res.end(readFileSync(reference));
    } else if (route === "/docs/ux-assets/iana-reserved-domains.png" || route === "/docs/ux-assets/domain-review.zip") {
      res.writeHead(200, {"Content-Type": route.endsWith(".png") ? "image/png" : "application/zip"});
      res.end(readFileSync(resolve(dirname(reference), "ux-assets", basename(route))));
    } else {
      res.writeHead(204);
      res.end();
    }
  });
  await new Promise<void>((ready, reject) => server.once("error", reject).listen(0, "127.0.0.1", ready));
  try {
    const address = server.address();
    ok(address && typeof address === "object");
    await run("http://127.0.0.1:" + address.port);
  } finally {
    server.closeAllConnections();
    server.close();
  }
}
