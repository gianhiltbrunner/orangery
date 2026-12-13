import { describe, expect, it } from "vitest";
import { DEFAULTS, normalize, upgradeSnapshot } from "./settings.svelte";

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
    expect(s.profiles[0]).toEqual({ id: "x", name: "Codex", command: "codex", resume: "", enabled: false });
    // Built-ins added since: offered once. Claude and Shell were seen before, so not re-added.
    expect(s.profiles.map((p) => p.id)).toEqual(["x", "codex", "opencode", "pi"]);
    expect(s.startup).toBeNull();
    expect(s.theme).toBe("system");
    expect(s.terminalFontSize).toBe(24);
    expect(s.notifications).toBe(true);
  });

  it("upgrades untouched built-ins and offers new ones once", () => {
    const s = normalize({
      profiles: [
        { id: "claude", name: "Claude", command: "claude" },
        { id: "shell", name: "Shell", command: "" },
      ],
    });
    expect(s.profiles.map((p) => p.id)).toEqual(["claude", "codex", "opencode", "pi", "shell"]);
    expect(s.profiles[0].command).toBe('claude --mcp-config "$PITWALL_MCP_CONFIG"');
    expect(s.profiles[0].resume).toBe(
      'claude --continue --mcp-config "$PITWALL_MCP_CONFIG" || claude --mcp-config "$PITWALL_MCP_CONFIG"',
    );

    // Removing one later sticks.
    const again = normalize({ ...s, profiles: s.profiles.filter((p) => p.id !== "codex") });
    expect(again.profiles.map((p) => p.id)).not.toContain("codex");
  });

  it("starts with every profile disabled and only enabled ones open on start", () => {
    expect(DEFAULTS.profiles.every((p) => !p.enabled)).toBe(true);
    expect(DEFAULTS.startup).toBeNull();
    const s = normalize({ profiles: [{ id: "a", name: "A", command: "a", enabled: true }], startup: "a" });
    expect(s.profiles[0].enabled).toBe(true);
    expect(s.startup).toBe("a");
  });

  it("adds a fresh-start fallback to resume commands saved without one", () => {
    const s = normalize({
      profiles: [{ id: "pi", name: "pi", command: 'pi -e "$PITWALL_PI_EXTENSION"', resume: 'pi --continue -e "$PITWALL_PI_EXTENSION"', enabled: true }],
      builtins: ["claude", "codex", "opencode", "pi", "shell"],
    });
    expect(s.profiles[0].resume).toBe('pi --continue -e "$PITWALL_PI_EXTENSION" || pi -e "$PITWALL_PI_EXTENSION"');
    expect(s.profiles[0].enabled).toBe(true);
  });

  it("upgrades saved tabs that still carry an old built-in resume command", () => {
    const old = {
      name: "Claude",
      command: 'claude --mcp-config "$PITWALL_MCP_CONFIG"',
      resume: 'claude --continue --mcp-config "$PITWALL_MCP_CONFIG"',
    };
    expect(upgradeSnapshot(old).resume).toBe(
      'claude --continue --mcp-config "$PITWALL_MCP_CONFIG" || claude --mcp-config "$PITWALL_MCP_CONFIG"',
    );
    const custom = { name: "Mine", command: "claude --model opus", resume: "claude --continue" };
    expect(upgradeSnapshot(custom)).toBe(custom);
  });

  it("leaves customised built-ins alone", () => {
    const s = normalize({ profiles: [{ id: "claude", name: "Claude", command: "claude --model opus", resume: "" }] });
    expect(s.profiles[0].command).toBe("claude --model opus");
  });
});
