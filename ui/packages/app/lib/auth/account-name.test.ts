import { describe, expect, it } from "vitest";
import { accountName, nameInitials } from "./account-name";

describe("account identity", () => {
  it("uses a supplied name or the email handle before falling back to the person icon", () => {
    expect(accountName("  Nia Patel  ", "nia@example.test")).toBe("Nia Patel");
    expect(accountName(" ", "nia@example.test")).toBe("nia");
    expect(nameInitials(accountName(null, null))).toBe("");
  });

  it("uses at most two initials without splitting a supplementary Unicode character", () => {
    expect(nameInitials("  𠮷本   rios Lee ")).toBe("𠮷R");
  });
});
