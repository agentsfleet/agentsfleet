import { describe, expect, it } from "vitest";
import type { MessageState } from "@assistant-ui/react";

import { hasOwnContent, readUploads, readFailureDetail, readGroupMembers, readRestartAttempt } from "./fleetMessageReaders";
import { GROUP_META } from "../../conversation/thread/useFleetThreadEntries";

// The readers take assistant-ui's MessageState; a minimal custom-bag stand-in
// is enough to exercise the accessors' type guards directly.
function message(custom: Record<string, unknown>): MessageState {
  return { content: [], metadata: { custom } } as unknown as MessageState;
}

describe("readGroupMembers", () => {
  it("reads a non-empty member array, and null otherwise", () => {
    const members = ["a", "b"].map(id => ({id, role: "system", actor: "cron", text: "Scheduled wake-up", status: "processed", createdAt: new Date()}));
    expect(readGroupMembers(message({ [GROUP_META.MEMBERS]: members }))).toHaveLength(2);
    expect(readGroupMembers(message({ [GROUP_META.MEMBERS]: [] }))).toBeNull();
    expect(readGroupMembers(message({}))).toBeNull();
  });
  it("refuses incomplete members and invalid instants without throwing", () => {
    expect(readGroupMembers(message({[GROUP_META.MEMBERS]: [{id: "incomplete"}]}))).toBeNull();
    expect(readGroupMembers(message({[GROUP_META.MEMBERS]: [{id: "a", role: "system", actor: "cron", text: "Wake-up", status: "processed", createdAt: new Date(NaN)}]}))).toBeNull();
  });
});

describe("readFailureDetail", () => {
  it("keeps a non-empty diagnostic and ignores blank or absent values", () => {
    expect(readFailureDetail(message({ failureDetail: "Runner was unavailable" }))).toBe("Runner was unavailable");
    expect(readFailureDetail(message({ failureDetail: "" }))).toBeNull();
    expect(readFailureDetail(message({}))).toBeNull();
  });
});


describe("readRestartAttempt", () => {
  it("keeps the observed attempt and ignores absent or malformed metadata", () => {
    expect(readRestartAttempt(message({ restartAttempt: "42" }))).toBe("42");
    expect(readRestartAttempt(message({}))).toBeUndefined();
    expect(readRestartAttempt(message({ restartAttempt: 42 }))).toBeUndefined();
  });
});

it("reads only valid saved uploads and recognizes a file-only turn", () => {
  const upload = {id: "saved", name: null, media_type: "text/plain", size_bytes: 7};
  expect(readUploads(message({uploads: [upload]}))).toEqual([upload]);
  expect(hasOwnContent(message({uploads: [upload]}))).toBe(true);
  expect(readUploads(message({uploads: [{...upload, size_bytes: -1}]}))).toEqual([]);
});
