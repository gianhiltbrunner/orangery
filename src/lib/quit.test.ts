// @vitest-environment happy-dom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { handleQuitRequest } from "./quit";

let calls: string[];

beforeEach(() => {
  calls = [];
  mockIPC((cmd) => void calls.push(cmd));
});

afterEach(() => clearMocks());

describe("handleQuitRequest", () => {
  it("quits when the window can be left", async () => {
    await handleQuitRequest(async () => true);
    expect(calls).toEqual(["quit_app"]);
  });

  it("reports a cancelled quit when the user keeps their edits", async () => {
    await handleQuitRequest(async () => false);
    expect(calls).toEqual(["quit_cancelled"]);
  });
});
