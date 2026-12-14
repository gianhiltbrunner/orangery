import { describe, expect, it } from "vitest";
import { iconFor, programOf } from "./agent-icons";
import { BUILTIN_PROFILES } from "./settings.svelte";

describe("agent icons", () => {
  it("finds the program behind env prefixes, paths and flags", () => {
    expect(programOf("claude --mcp-config \"$ORANGERY_MCP_CONFIG\"")).toBe("claude");
    expect(programOf('OPENCODE_CONFIG_CONTENT="$ORANGERY_OPENCODE_CONFIG" opencode --continue')).toBe("opencode");
    expect(programOf('A="x y" B=1 /opt/homebrew/bin/pi -e x')).toBe("pi");
    expect(programOf("$env:OPENCODE_CONFIG_CONTENT=$env:X; opencode")).toBe("opencode");
    expect(programOf("C:\\Tools\\Gemini.exe")).toBe("gemini");
  });

  it("gives built-ins their marks and everything else a generic icon", () => {
    const icons = Object.fromEntries(BUILTIN_PROFILES.map((p) => [p.id, iconFor(p)]));
    expect(icons).toEqual({ claude: "claude", codex: "agent", opencode: "opencode", pi: "pi", shell: "shell" });
    expect(iconFor({ command: "aider --model sonnet" })).toBe("agent");
    expect(iconFor({ command: "  " })).toBe("shell");
  });
});
