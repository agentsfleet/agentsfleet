import { expect, it } from "vitest";
import { refusalSentence, refusalText } from "./refusal";

const GENERIC = "That request wasn't valid. Double-check the values you entered and try again.";
const NAMED = "key_name must be 1-64 chars, alphanumeric + hyphen + underscore";

it("shows the sentence that names the field when the person can correct the request", () => {
  expect(refusalSentence({ error_code: "UZ-REQ-001", user_message: GENERIC, detail: NAMED })).toBe(NAMED);
  expect(refusalSentence({ error_code: "UZ-REQ-002", detail: "Uploaded file exceeds the 20 MiB limit" })).toBe("Uploaded file exceeds the 20 MiB limit");
  expect(refusalSentence({ error_code: "UZ-REQ-001", user_message: GENERIC })).toBe(GENERIC);
});

it("keeps every other code's diagnostic behind its curated sentence", () => {
  expect(refusalSentence({ error_code: "UZ-AGT-012", user_message: "This fleet is archived.", detail: "status=archived" })).toBe("This fleet is archived.");
  expect(refusalSentence({ error_code: "UZ-AGT-012", detail: "status=archived" })).toBeUndefined();
  expect(refusalSentence({ detail: "no code" })).toBeUndefined();
});

it("falls back to the detail, then the title, then nothing", () => {
  expect(refusalText({ user_message: "Curated", detail: "Detail", title: "Title" })).toBe("Curated");
  expect(refusalText({ detail: "Detail", title: "Title" })).toBe("Detail");
  expect(refusalText({ title: "Title" })).toBe("Title");
  expect(refusalText({})).toBeUndefined();
});
