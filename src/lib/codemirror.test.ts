import { describe, expect, it } from "vitest";
import { languageFor } from "./codemirror";

describe("languageFor", () => {
  it.each([
    ["/r/src/a.ts", "TypeScript"],
    ["/r/src/App.tsx", "TSX"],
    ["/r/src-tauri/src/lib.rs", "Rust"],
    ["/r/scripts/release.sh", "Shell"],
    ["/r/README.md", "Markdown"],
    ["/r/package.json", "JSON"],
    ["/r/.github/workflows/ci.yml", "YAML"],
    ["/r/Cargo.toml", "TOML"],
    ["/r/tool.py", "Python"],
    ["/r/Dockerfile", "Dockerfile"],
    ["C:\\r\\src\\main.go", "Go"],
  ])("%s is %s", (path, name) => {
    expect(languageFor(path)?.name).toBe(name);
  });

  it.each(["/r/.git/COMMIT_EDITMSG", "/r/notes.txt", "/r/LICENSE", ""])("%j stays plain text", (path) => {
    expect(languageFor(path)).toBeNull();
  });
});
