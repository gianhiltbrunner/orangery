import { describe, expect, it } from "vitest";

// A runtime path: the script imports with a `.ts` extension, which Node needs and the type checker refuses.
const file = "../../scripts/agent-compat.ts";
const { declaredOptions }: { declaredOptions: (help: string) => Set<string> } = await import(/* @vite-ignore */ file);

describe("weekly agent check", () => {
  it("reads the options each agent's help declares", () => {
    const claude = declaredOptions(
      [
        "  --session-id <uuid>                   Use a specific session ID",
        "  --settings <file-or-json>             Settings file or JSON string",
        "                                        apiKeyHelper via --mcp-config (only mentioned)",
      ].join("\n"),
    );
    expect(claude.has("--session-id")).toBe(true);
    expect(claude.has("--settings")).toBe(true);
    // Mentioned in another option's description isn't declared.
    expect(claude.has("--mcp-config")).toBe(false);
    expect(declaredOptions("  --extension, -e <path>   Load an extension").has("-e")).toBe(true);
    expect(declaredOptions("  -c, --config <key=value>").has("-c")).toBe(true);
  });
});
