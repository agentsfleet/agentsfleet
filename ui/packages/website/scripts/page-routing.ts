import { existsSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import type { Connect, Plugin, ViteDevServer } from "vite";

interface PageServer {
  middlewares: { use(handler: Connect.NextHandleFunction): void };
  config: { root: string; build: { outDir: string } };
}

function registerRoutes(
  middleware: PageServer["middlewares"],
  directory: string,
  transform?: (url: string, html: string) => Promise<string>,
) {
  const notFound: Connect.NextHandleFunction = async (request, response, next) => {
    if (request.method !== "GET" && request.method !== "HEAD") return next();
    try {
      const file = await readFile(join(directory, "404.html"), "utf8");
      const html = transform ? await transform("/404.html", file) : file;
      response.writeHead(404, { "Content-Type": "text/html; charset=utf-8", "Cache-Control": "no-cache" });
      response.end(request.method === "HEAD" ? undefined : html);
    } catch (error) {
      next(error);
    }
  };

  middleware.use((request, response, next) => {
    if (request.method !== "GET" && request.method !== "HEAD") return next();
    const pathname = request.url?.split("?")[0] ?? "";
    if (/^\/examples\/?$/.test(pathname)) {
      response.writeHead(308, { Location: "/#works-with" }).end();
      return;
    }
    if (pathname === "/404.html") return notFound(request, response, next);
    const page = pathname.match(/^\/(agents|privacy|terms)\/?$/);
    if (page) request.url = `/${page[1]}/index.html`;
    if (transform && /^\/_design-system\/?$/.test(pathname)) request.url = "/app.html";
    next();
  });

  // Vite serves static assets before this hook and transforms existing HTML entries after it.
  return () => middleware.use((request, response, next) => {
    const pathname = request.url?.split("?")[0] ?? "";
    if (pathname !== "/404.html" && pathname.endsWith(".html") && existsSync(join(directory, pathname))) {
      return next();
    }
    return notFound(request, response, next);
  });
}

export function websiteRouting() {
  return {
    name: "website-routing",
    configureServer(server: PageServer & Pick<ViteDevServer, "transformIndexHtml">) {
      return registerRoutes(server.middlewares, server.config.root, (url, html) => server.transformIndexHtml(url, html));
    },
    configurePreviewServer(server: PageServer) {
      return registerRoutes(server.middlewares, resolve(server.config.root, server.config.build.outDir));
    },
  } satisfies Plugin;
}
