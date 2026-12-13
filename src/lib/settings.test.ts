import { describe, expect, it } from "vitest";
import { DEFAULTS, normalize } from "./settings.svelte";

describe("settings", () => {
  it("fills defaults for a missing file", () => {
    expect(normalize(null)).toEqual(DEFAULTS);
  });

  it("keeps old files loading and drops bad values", () => {
    const s = normalize({
      profiles: [{ id: "x", name: "Codex", command: "codex" }, { name: 3 }],
      startup: "gone",
      theme: "neon",
      terminalFontSize: 99,
    });
    expect(s.profiles).toEqual([{ id: "x", name: "Codex", command: "codex", resume: "" }]);
    expect(s.startup).toBeNull();
    expect(s.theme).toBe("system");
    expect(s.terminalFontSize).toBe(24);
    expect(s.notifications).toBe(true);
  });

  it("gives built-in profiles saved before resume existed their default", () => {
    const s = normalize({ profiles: [{ id: "claude", name: "Claude", command: "claude" }] });
    expect(s.profiles[0].resume).toBe("claude --continue");
  });
});
