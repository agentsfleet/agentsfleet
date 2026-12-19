import type { AppendMessage } from "@assistant-ui/react";
import { describe, expect, it, vi } from "vitest";
import { buildMultipartRequest, FileAttachmentAdapter, formatUploadSize, MAX_UPLOAD_BYTES, messageFiles, oversizeFileError, sameFiles, TurnUploadSchema } from "./message-files";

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

  it("refuses an oversized file on add, send and request construction", async () => {
    const file = new File([], "large.pdf");
    const staged = await adapter.add({file});
    Object.defineProperty(file, "size", {value: MAX_UPLOAD_BYTES, configurable: true});
    await expect(adapter.send(staged)).resolves.toMatchObject({file});
    Object.defineProperty(file, "size", {value: MAX_UPLOAD_BYTES + 1});
    await expect(adapter.add({file})).rejects.toThrow(file.name);
    await expect(adapter.send(staged)).rejects.toThrow(file.name);
    expect(oversizeFileError([file])).toContain(file.name);
    expect(() => buildMultipartRequest({}, [file])).toThrow(file.name);
  });

  it("normalizes omitted upload names to null", () => {
    expect(TurnUploadSchema.parse({id: "u1", media_type: "application/pdf", size_bytes: 12}).name).toBeNull();
    expect(TurnUploadSchema.parse({id: "u2", name: "q3.pdf", media_type: "application/pdf", size_bytes: 12}).name).toBe("q3.pdf");
  });

  it("formats byte sizes on both sides of binary unit boundaries", () => {
    expect([0, 1023, 1024, 1536, MAX_UPLOAD_BYTES].map(formatUploadSize)).toEqual(["0 B", "1023 B", "1 KiB", "1.5 KiB", "20 MiB"]);
  });
});

it("keeps all six file parts, including a file exactly at the per-file limit", () => {
  const files = Array.from({length: 6}, (_, index) =>
    new File([index === 0 ? new Uint8Array(MAX_UPLOAD_BYTES) : "text"], `source-${index}.txt`));
  const body = buildMultipartRequest({message: "Review"}, files);
  const parts = body.getAll("file").filter(part => part instanceof File);
  expect(parts.map(part => [part.name, part.size])).toEqual(files.map(file => [file.name, file.size]));
});
