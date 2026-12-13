import { describe, expect, it } from "vitest";
import { basename, dirname, extname, kindOf, relativeTo, resolvePath } from "./paths";
import { isInside } from "./reveal.svelte";

describe("paths", () => {
  it("splits names", () => {
    expect(basename("/a/b/c.md")).toBe("c.md");
    expect(dirname("/a/b/c.md")).toBe("/a/b");
    expect(dirname("/c.md")).toBe("/");
    expect(extname("/a/Photo.JPG")).toBe("jpg");
    expect(extname("/a/.gitignore")).toBe("");
  });

  it("resolves relative links", () => {
    expect(resolvePath("/repo/docs", "../src/main.rs")).toBe("/repo/src/main.rs");
    expect(resolvePath("/repo/docs", "./img/a.png")).toBe("/repo/docs/img/a.png");
    expect(resolvePath("C:\\repo\\docs", "..\\src\\a.rs")).toBe("C:\\repo\\src\\a.rs");
  });

  it("classifies files", () => {
    expect(kindOf("a.png")).toBe("image");
    expect(kindOf("a.pdf")).toBe("pdf");
    expect(kindOf("README.md")).toBe("markdown");
    expect(kindOf("main.rs")).toBe("text");
  });

  it("relates paths to folders", () => {
    expect(relativeTo("/repo", "/repo/src/a.ts")).toBe("src/a.ts");
    expect(isInside("/repo/src/a.ts", "/repo/src")).toBe(true);
    expect(isInside("/repo/srcx/a.ts", "/repo/src")).toBe(false);
  });
});
