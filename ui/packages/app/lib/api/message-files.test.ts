import type { AppendMessage } from "@assistant-ui/react";
import { describe, expect, it, vi } from "vitest";
import { buildMultipartRequest, FileAttachmentAdapter, formatUploadSize, messageFiles, sameFiles, TurnUploadSchema } from "./message-files";

const adapter = new FileAttachmentAdapter();
const draft: AppendMessage = {parentId: null, sourceId: null, createdAt: new Date(), role: "user", content: [],
  runConfig: {}, metadata: {custom: {}}};

describe("file attachments", () => {
  it("stages native files locally and keeps their order on send", async () => {
    const network = vi.spyOn(globalThis, "fetch");
    try {
      const first = new File([], "資料");
      const second = new File(["bytes"], "notes.txt", {type: "text/plain"});
      const attachments = await Promise.all([first, second].map(async file => adapter.send(await adapter.add({file}))));
      expect(adapter.accept).toBe("*/*");
      expect(messageFiles(draft)).toEqual([]);
      const [firstAttachment] = attachments;
      if (!firstAttachment) throw new Error("Expected staged attachment");
      expect(messageFiles({...draft, attachments: [{...firstAttachment, file: undefined}, ...attachments]})).toEqual([first, second]);
      expect(sameFiles([first, second], [first, second])).toBe(true);
      expect(sameFiles([first], [])).toBe(false);
      expect(sameFiles([undefined], [first])).toBe(false);
      expect(sameFiles([first, second], [second, first])).toBe(false);
      const body = buildMultipartRequest({message: ""}, [first, second]);
      expect([...body.keys()]).toEqual(["request", "file", "file"]);
      const requestPart = body.get("request");
      const secondPart = body.getAll("file")[1];
      if (!(requestPart instanceof File) || !(secondPart instanceof File)) throw new Error("Expected multipart File parts");
      expect(requestPart.type).toBe("application/json");
      expect(await secondPart.text()).toBe("bytes");
      await adapter.remove();
      expect(network).not.toHaveBeenCalled();
    } finally {network.mockRestore();}
  });

  it("leaves a file's size to the daemon: 21 MiB is staged and sent whole", async () => {
    const file = new File([new Uint8Array(21 * 1024 * 1024)], "large.pdf");
    const staged = await adapter.add({file});
    await expect(adapter.send(staged)).resolves.toMatchObject({file});
    const part = buildMultipartRequest({}, [file]).get("file");
    expect(part).toMatchObject({name: "large.pdf", size: 22_020_096});
  });

  it("normalizes omitted upload names to null", () => {
    expect(TurnUploadSchema.parse({id: "u1", media_type: "application/pdf", size_bytes: 12}).name).toBeNull();
    expect(TurnUploadSchema.parse({id: "u2", name: "q3.pdf", media_type: "application/pdf", size_bytes: 12}).name).toBe("q3.pdf");
  });

  it("formats byte sizes on both sides of binary unit boundaries", () => {
    expect([0, 1023, 1024, 1536, 20 * 1024 * 1024].map(formatUploadSize)).toEqual(["0 B", "1023 B", "1 KiB", "1.5 KiB", "20 MiB"]);
  });
});

it("keeps all six file parts, whatever their size", () => {
  const files = Array.from({length: 6}, (_, index) =>
    new File([index === 0 ? new Uint8Array(1024 * 1024) : "text"], `source-${index}.txt`));
  const body = buildMultipartRequest({message: "Review"}, files);
  const parts = body.getAll("file").filter(part => part instanceof File);
  expect(parts.map(part => [part.name, part.size])).toEqual(files.map(file => [file.name, file.size]));
});
