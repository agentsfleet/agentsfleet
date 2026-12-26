import { expect, type Page } from "@playwright/test";

export async function frames(page: Page, chatProbe: string, turn: string) {
  const transport = chatProbe + "/fixture/conversation/frames";
  await expect.poll(async () => (await (await page.request.get(transport)).json()).readers).toBeGreaterThan(0);
  return async (kind: string, data: object) => {
    const res = await page.request.post(transport, {data: {kind, turn_id: turn, fencing_token: "1", ...data}});
    expect(res.ok()).toBe(true);
    expect((await res.json()).readers).toBeGreaterThan(0);
  };
}
