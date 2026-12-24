import { clerkMiddleware, createRouteMatcher } from "@clerk/nextjs/server";
import { NextResponse } from "next/server";
import { buildSignInUrl, CLERK_DEV_BROWSER_JWT_PARAM } from "@/lib/auth/sign-in-redirect";
import { CONNECTOR_COMPLETION_PATH } from "@/lib/connectors/completion";

const CONNECTOR_CALLBACK_ROUTE = /^\/api\/connectors\/[a-z][a-z0-9_-]{0,63}\/callback$/;

const isPublicRoute = createRouteMatcher([
  "/sign-in(.*)",
  "/sign-up(.*)",
  CONNECTOR_COMPLETION_PATH,
  // The relay requires a credential before any exchange; anonymous visits only recover.
  CONNECTOR_CALLBACK_ROUTE,
]);

export default clerkMiddleware(async (auth, request) => {
  if (!isPublicRoute(request)) {
    // Clerk's development instance appends `__clerk_db_jwt` across origins and
    // performs its handshake only on `Sec-Fetch-Dest: document` requests. Next.js
    // soft navigation (`_rsc` fetch) reaches this callback with `__clerk_db_jwt`
    // still present, which Clerk marks `signedOut` (`dev-browser-sync`) before
    // reading `__session`. Redirecting `GET`/`HEAD` without that transient param
    // lets the follow-up request evaluate `__session` under `auth.protect`.
    if ((request.method === "GET" || request.method === "HEAD")
      && request.nextUrl.searchParams.has(CLERK_DEV_BROWSER_JWT_PARAM)) {
      const cleanUrl = request.nextUrl.clone();
      cleanUrl.searchParams.delete(CLERK_DEV_BROWSER_JWT_PARAM);
      const response = NextResponse.redirect(cleanUrl);
      response.headers.set("Cache-Control", "no-store");
      return response;
    }
    // Route unauthenticated hits to our embedded `/sign-in` page (Clerk would
    // otherwise use the hosted Account Portal, since NEXT_PUBLIC_CLERK_SIGN_IN_URL
    // isn't set outside tests). Carry the intended destination on `redirect_url`
    // so a completed sign-in returns to the deep-linked page instead of the
    // default workspace conversation. A relative path keeps the target same-origin.
    const destination = request.nextUrl.pathname + request.nextUrl.search;
    await auth.protect({ unauthenticatedUrl: buildSignInUrl(request.url, destination) });
  }
});

export const config = {
  matcher: [
    // Skip Next.js internals and static files
    "/((?!_next|[^?]*\\.(?:html?|css|js(?!on)|jpe?g|webp|png|gif|svg|ttf|woff2?|ico|csv|docx?|xlsx?|zip|webmanifest)).*)",
    "/(api|trpc)(.*)",
  ],
};
