import { describe, expect, it } from "vitest";
import { mention } from "./selection";

describe("mention", () => {
  it("formats paths and line ranges relative to the session folder", () => {
    expect(mention("/repo/src/a.ts", "/repo", 3, 5)).toBe("@src/a.ts#L3-5");
    expect(mention("/repo/src/a.ts", "/repo", 7, 7)).toBe("@src/a.ts#L7");
    expect(mention("/repo/README.md", "/repo")).toBe("@README.md");
    expect(mention("/other/a.ts", "/repo", 1, 2)).toBe("@/other/a.ts#L1-2");
    expect(mention("/repo/my notes.md", "/repo")).toBe('@"my notes.md"');
    expect(mention("/repo2/a.ts", "/repo")).toBe("@/repo2/a.ts");
  });
});
