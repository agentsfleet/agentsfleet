// @vitest-environment node
import React from "react";
import {renderToReadableStream} from "react-dom/server";
import {expect, it, vi} from "vitest";
import CreateApiKeyDialogDynamic from "@/components/domain/shared/dialogs/CreateApiKeyDialogDynamic";
import InviteDialogDynamic from "@/components/domain/shared/dialogs/InviteDialogDynamic";

// Use the App Router implementation that Next aliases in production.
vi.mock("next/dynamic", async () => ({default: (await import("next/dist/shared/lib/app-dynamic")).default}));
vi.mock("@/app/(dashboard)/settings/security/actions", () => ({createApiKeyAction: vi.fn()}));
vi.mock("@/app/(dashboard)/settings/members/actions", () => ({createInviteAction: vi.fn()}));

// Value: protects=early settings actions; fails_when=server sends only skeletons;
// why_new=the island tests stub the loader; seam=server HTML; no_claim=hydration time.
it("renders key and invite triggers in server HTML without exposing closed form fields", async () => {
  const stream = await renderToReadableStream(<>
    <CreateApiKeyDialogDynamic onCreated={vi.fn()} />
    <InviteDialogDynamic onSettled={vi.fn()} />
  </>);
  await stream.allReady;
  const html = await new Response(stream).text();
  expect(html).toContain("Create API key");
  expect(html).toContain("Invite member");
  expect(html).not.toContain("<input");
});
