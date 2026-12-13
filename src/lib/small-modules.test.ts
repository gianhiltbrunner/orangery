import { afterEach, describe, expect, it, vi } from "vitest";
import { Changes } from "./changes.svelte";
import { highlight, langFor } from "./highlight";
import { isInside, Reveal } from "./reveal.svelte";
import { load, save } from "./storage";

describe("langFor", () => {
  it("maps extensions, aliases and well-known file names", () => {
    expect(langFor("/r/src/main.ts")).toBe("ts");
    expect(langFor("/r/a.mjs")).toBe("js");
    expect(langFor("/r/a.cts")).toBe("ts");
    expect(langFor("/r/x.hpp")).toBe("cpp");
    expect(langFor("/r/main.tf")).toBe("hcl");
    expect(langFor("/r/lib.rs")).toBe("rs");
    expect(langFor("/r/Dockerfile")).toBe("docker");
    expect(langFor("/r/Makefile")).toBe("make");
    expect(langFor("/r/CMakeLists.txt")).toBe("cmake");
    expect(langFor("/r/.gitignore")).toBe("ini");
    expect(langFor("C:\\r\\.env")).toBe("dotenv");
    expect(langFor("/r/README.MD")).toBe("md");
  });

  it("returns null for unknown or missing extensions", () => {
    expect(langFor("/r/data.xyz123")).toBeNull();
    expect(langFor("/r/LICENSE")).toBeNull();
    expect(langFor("/r/notes.txt")).toBeNull();
  });
});

describe("highlight", () => {
  it("renders dual-theme HTML and falls back to plain text for unknown languages", async () => {
    const html = await highlight("const a = 1;\nlet b;", "ts");
    expect(html).toContain('class="shiki');
    expect(html.match(/class="line"/g)).toHaveLength(2);
    expect(html).toContain("--shiki-dark");
    const plain = await highlight("<b>", "nope");
    expect(plain).toContain("&#x3C;b>");
  });
});

describe("Changes", () => {
  it("records the latest batch and the folders it touched", () => {
    const c = new Changes();
    c.apply(["/r/a/x.ts", "/r/a/y.ts", "/r/b.ts"]);
    expect(c.tick).toBe(1);
    expect([...c.dirs].sort()).toEqual(["/r", "/r/a"]);
    c.apply(["/r/c.ts"]);
    expect(c.tick).toBe(2);
    expect([...c.paths]).toEqual(["/r/c.ts"]);
    expect([...c.dirs]).toEqual(["/r"]);
  });
});

describe("Reveal", () => {
  it("bumps the tick even for the same path", () => {
    const r = new Reveal();
    r.show("/a");
    r.show("/a");
    expect(r.path).toBe("/a");
    expect(r.tick).toBe(2);
  });

  it("isInside respects path boundaries and separators", () => {
    expect(isInside("/r/a/b", "/r/a")).toBe(true);
    expect(isInside("/r/a/b", "/r/a/")).toBe(true);
    expect(isInside("/r/ab", "/r/a")).toBe(false);
    expect(isInside("/r/a", "/r/a")).toBe(false);
    expect(isInside("C:\\r\\a\\b", "C:\\r\\a")).toBe(true);
    expect(isInside("C:\\r\\ab", "C:\\r\\a")).toBe(false);
    expect(isInside("C:\\r\\a\\b", "C:\\r\\a\\")).toBe(true);
  });
});

describe("storage", () => {
  afterEach(() => vi.unstubAllGlobals());

  function fakeStorage() {
    const m = new Map<string, string>();
    const ls = {
      getItem: (k: string) => m.get(k) ?? null,
      setItem: (k: string, v: string) => void m.set(k, v),
      removeItem: (k: string) => void m.delete(k),
    };
    vi.stubGlobal("localStorage", ls);
    return m;
  }

  it("round-trips JSON and removes null/undefined", () => {
    const m = fakeStorage();
    expect(load("k", 5)).toBe(5);
    save("k", { a: [1] });
    expect(load("k", null)).toEqual({ a: [1] });
    save("k", null);
    expect(m.has("k")).toBe(false);
    save("k", 1);
    save("k", undefined);
    expect(m.has("k")).toBe(false);
  });

  it("falls back on corrupt data or unavailable storage", () => {
    const m = fakeStorage();
    m.set("bad", "{nope");
    expect(load("bad", "fb")).toBe("fb");
    vi.stubGlobal("localStorage", {
      getItem: () => {
        throw new Error("blocked");
      },
      setItem: () => {
        throw new Error("blocked");
      },
    });
    expect(load("k", 1)).toBe(1);
    expect(() => save("k", 2)).not.toThrow();
  });
});
