import { describe, expect, it } from "vitest";
import { DEFAULTS, normalize, UI_SCALE, upgradeSnapshot } from "./settings.svelte";
import { THEME_IDS } from "./themes";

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
    expect(s.uiScale).toBe(100);
    expect(s.notifications).toBe(true);
  });

  it("defaults to the System theme at 100% text size", () => {
    expect(DEFAULTS.theme).toBe("system");
    expect(DEFAULTS.uiScale).toBe(100);
    expect(UI_SCALE.min).toBeLessThan(100);
    expect(UI_SCALE.max).toBeGreaterThan(100);
  });

  it.each(["system", ...THEME_IDS])("keeps the theme %s", (theme) => {
    expect(normalize({ theme }).theme).toBe(theme);
  });

  it.each([["neon"], [""], ["Nord"], [42], [null], [{ id: "nord" }], [["nord"]]])(
    "falls back to System for the theme %j",
    (theme) => {
      expect(normalize({ theme }).theme).toBe("system");
    },
  );

  it.each([
    [120, 120],
    [80, 80],
    [150, 150],
    [79, 80],
    [500, 150],
    [10, 80],
    [-5, 80],
    [112.4, 112],
    [112.6, 113],
    ["130", 130],
  ])("clamps and rounds the interface scale %j to %i", (uiScale, expected) => {
    expect(normalize({ uiScale }).uiScale).toBe(expected);
  });

  it.each([[undefined], [null], [""], ["big"], [NaN], [Infinity], [{}], [[120]], [true]])(
    "uses the default for a missing or bad interface scale (%j)",
    (uiScale) => {
      expect(normalize({ uiScale }).uiScale).toBe(100);
    },
  );

  it("loads files from before themes and scaling existed", () => {
    const s = normalize({ profiles: [], theme: "dark", terminalFontSize: 14 });
    expect(s).toMatchObject({ theme: "dark", uiScale: 100, terminalFontSize: 14 });
  });

  it.each([[null], [""], [true], ["big"]])("uses the default for a bad terminal font size (%j)", (size) => {
    expect(normalize({ terminalFontSize: size }).terminalFontSize).toBe(DEFAULTS.terminalFontSize);
  });

  it("keeps the interface scale apart from the terminal font size", () => {
    const s = normalize({ uiScale: 140, terminalFontSize: 11 });
    expect(s.uiScale).toBe(140);
    expect(s.terminalFontSize).toBe(11);
  });

  it("round-trips its own output unchanged", () => {
    const once = normalize({ theme: "solarized-dark", uiScale: 90, terminalFontSize: 15 });
    expect(normalize(structuredClone(once))).toEqual(once);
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
