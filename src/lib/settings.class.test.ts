// @vitest-environment happy-dom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DEFAULTS, Settings } from "./settings.svelte";

afterEach(() => {
  clearMocks();
  vi.unstubAllGlobals();
  vi.resetModules();
});

describe("Settings", () => {
  it("loads the settings file through load_state", async () => {
    const calls: [string, unknown][] = [];
    mockIPC((cmd, args) => {
      calls.push([cmd, args]);
      return { profiles: [{ id: "a", name: "A", command: "a", enabled: true }], startup: "a", theme: "dark" };
    });
    const s = new Settings();
    await s.load();
    expect(calls).toEqual([["load_state", { name: "settings" }]]);
    expect(s.theme).toBe("dark");
    expect(s.enabled.map((p) => p.id)).toEqual(["a"]);
    expect(s.startupProfile()?.id).toBe("a");
    expect(s.error).toBeNull();
  });

  it("keeps defaults and reports an unreadable file", async () => {
    mockIPC(() => {
      throw "bad json";
    });
    const s = new Settings();
    await s.load();
    expect(s.error).toBe("Settings file could not be read, using defaults: bad json");
    expect(s.snapshot()).toEqual(DEFAULTS);
  });

  it("saves the normalized data, applies it and clears the error", async () => {
    const saved: unknown[] = [];
    mockIPC((cmd, args) => {
      if (cmd === "save_state") saved.push(args);
    });
    const s = new Settings();
    s.error = "old";
    const data = { ...s.snapshot(), terminalFontSize: 100, theme: "light" as const };
    await s.save(data);
    expect(saved).toHaveLength(1);
    expect(saved[0]).toMatchObject({ name: "settings", value: { terminalFontSize: 24, theme: "light" } });
    expect(s.terminalFontSize).toBe(24);
    expect(s.theme).toBe("light");
    expect(s.error).toBeNull();
  });

  it("loads, snapshots and saves the theme and interface scale", async () => {
    const saved: { value: { theme: string; uiScale: number } }[] = [];
    mockIPC((cmd, args) => {
      if (cmd === "load_state") return { theme: "nord", uiScale: 130 };
      if (cmd === "save_state") saved.push(args as (typeof saved)[number]);
    });
    const s = new Settings();
    await s.load();
    expect(s.theme).toBe("nord");
    expect(s.uiScale).toBe(130);
    expect(s.snapshot()).toMatchObject({ theme: "nord", uiScale: 130 });

    await s.save({ ...s.snapshot(), theme: "paper", uiScale: 999 });
    expect(saved[0].value).toMatchObject({ theme: "paper", uiScale: 150 });
    expect(s.theme).toBe("paper");
    expect(s.uiScale).toBe(150);
  });

  it("snapshots are copies: editing one doesn't change the settings", () => {
    const s = new Settings();
    const snap = s.snapshot();
    snap.uiScale = 140;
    snap.theme = "mocha";
    expect(s.uiScale).toBe(100);
    expect(s.theme).toBe("system");
  });

  it("leaves state untouched when saving fails", async () => {
    mockIPC(() => {
      throw "disk full";
    });
    const s = new Settings();
    await expect(s.save({ ...s.snapshot(), theme: "dark" })).rejects.toBe("disk full");
    expect(s.theme).toBe("system");
  });

  it("opens the startup profile only while it is enabled", () => {
    const s = new Settings();
    expect(s.startupProfile()).toBeNull();
    s.startup = "claude";
    expect(s.startupProfile()).toBeNull();
    s.profiles[0].enabled = true;
    expect(s.startupProfile()?.id).toBe("claude");
    expect(s.enabled.map((p) => p.id)).toEqual(["claude"]);
    expect(s.profile("nope")).toBeNull();
    expect(s.profile(null)).toBeNull();
  });

  it("snapshots a deep copy", () => {
    const s = new Settings();
    const snap = s.snapshot();
    snap.profiles[0].name = "changed";
    snap.builtins.push("x");
    expect(s.profiles[0].name).toBe("Claude");
    expect(s.builtins).not.toContain("x");
  });
});

describe("built-in commands", () => {
  it("use POSIX variable syntax elsewhere", async () => {
    vi.stubGlobal("navigator", { userAgent: "Mozilla/5.0 (Macintosh)" });
    const { BUILTIN_PROFILES } = await import("./settings.svelte");
    const byId = Object.fromEntries(BUILTIN_PROFILES.map((p) => [p.id, p]));
    expect(byId.codex.command).toContain("mcp_servers.pitwall.url=$PITWALL_MCP_URL");
    expect(byId.opencode.command).toBe('OPENCODE_CONFIG_CONTENT="$PITWALL_OPENCODE_CONFIG" opencode');
    expect(byId.pi.resume).toBe('pi --continue -e "$PITWALL_PI_EXTENSION" || pi -e "$PITWALL_PI_EXTENSION"');
  });

  it("use PowerShell variable syntax on Windows", async () => {
    vi.stubGlobal("navigator", { userAgent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64)" });
    const { BUILTIN_PROFILES } = await import("./settings.svelte");
    const byId = Object.fromEntries(BUILTIN_PROFILES.map((p) => [p.id, p]));
    expect(byId.claude.command).toBe('claude --mcp-config "$env:PITWALL_MCP_CONFIG"');
    expect(byId.codex.resume).toContain("mcp_servers.pitwall.url=$env:PITWALL_MCP_URL");
    expect(byId.codex.resume).toMatch(/ resume --last; if \(-not \$\?\) \{ codex .*\}$/);
    expect(byId.opencode.command).toBe("$env:OPENCODE_CONFIG_CONTENT=$env:PITWALL_OPENCODE_CONFIG; opencode");
    expect(byId.opencode.resume).toBe(
      "$env:OPENCODE_CONFIG_CONTENT=$env:PITWALL_OPENCODE_CONFIG; opencode --continue; if (-not $?) { $env:OPENCODE_CONFIG_CONTENT=$env:PITWALL_OPENCODE_CONFIG; opencode }",
    );
  });
});
