import { describe, expect, it } from "vitest";
import {
  BUILTIN_PROFILES,
  DEFAULTS,
  launch,
  resumesTab,
  MCP_AGENTS,
  normalize,
  sessionProfile,
  UI_SCALE,
  upgradeSnapshot,
  withMcp,
  type Profile,
} from "./settings.svelte";
import { THEME_IDS } from "./themes";

// What profiles store (tab id, fallback and MCP flags are added when a tab opens) ...
const CLAUDE = "claude";
const CLAUDE_RESUME = "claude --resume";
// ... and what a tab runs.
const MCP = '--mcp-config "$PITWALL_MCP_CONFIG"';
const CLAUDE_RUN = `claude ${MCP} --session-id "$PITWALL_TAB_ID"`;
const CLAUDE_RESUME_RUN = `claude ${MCP} --resume "$PITWALL_TAB_ID" || ${CLAUDE_RUN}`;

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
    // A custom profile (id "x") has no MCP toggle.
    expect(s.profiles[0]).toEqual({ id: "x", name: "Codex", command: "codex", resume: "", enabled: false, mcp: false });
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

  it.each([
    [true, true],
    [false, false],
    [undefined, false],
    ["yes", false],
    [1, false],
  ])("editorVim %j loads as %j", (editorVim, expected) => {
    expect(normalize({ editorVim }).editorVim).toBe(expected);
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
    expect(s.profiles[0].command).toBe(CLAUDE);
    expect(s.profiles[0].resume).toBe(CLAUDE_RESUME);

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
    expect(s.profiles[0]).toMatchObject({ command: "pi", resume: "pi --continue || pi", mcp: true, enabled: true });
  });

  it("upgrades saved tabs that still carry an old built-in resume command", () => {
    const old = {
      name: "Claude",
      command: 'claude --mcp-config "$PITWALL_MCP_CONFIG"',
      resume: 'claude --continue --mcp-config "$PITWALL_MCP_CONFIG"',
    };
    expect(upgradeSnapshot(old)).toEqual({ ...old, command: CLAUDE_RUN, resume: CLAUDE_RESUME_RUN });
    const custom = { name: "Mine", command: "claude --model opus", resume: "claude --continue" };
    expect(upgradeSnapshot(custom)).toBe(custom);
    expect(upgradeSnapshot(custom, true)).toBe(custom);
  });

  describe("Claude tabs resume their own conversation", () => {
    const LEGACY = `claude ${MCP}`;
    const LEGACY_RESUME = `claude ${MCP} --continue || ${LEGACY}`;

    it("starts each tab under its tab id and resumes that id, else starts fresh", () => {
      const claude = BUILTIN_PROFILES.find((p) => p.id === "claude")!;
      expect([claude.command, claude.resume, claude.mcp]).toEqual([CLAUDE, CLAUDE_RESUME, true]);
      expect(sessionProfile(claude)).toEqual({ name: "Claude", command: CLAUDE_RUN, resume: CLAUDE_RESUME_RUN });
    });

    it.each([
      ["claude", ""],
      ["claude", "claude --continue"],
      ['claude --mcp-config "$PITWALL_MCP_CONFIG"', 'claude --continue --mcp-config "$PITWALL_MCP_CONFIG"'],
      [
        'claude --mcp-config "$PITWALL_MCP_CONFIG"',
        'claude --continue --mcp-config "$PITWALL_MCP_CONFIG" || claude --mcp-config "$PITWALL_MCP_CONFIG"',
      ],
    ])("tabs saved before tab ids (%s / %s) keep resuming the folder's latest conversation", (command, resume) => {
      const p = { name: "Claude", command, resume };
      expect(upgradeSnapshot(p, true)).toEqual({ ...p, command: LEGACY, resume: LEGACY_RESUME });
      // With a tab id they move to the exact resume.
      expect(upgradeSnapshot(p, false)).toEqual({ ...p, command: CLAUDE_RUN, resume: CLAUDE_RESUME_RUN });
    });

    it("leaves current snapshots alone, with or without a tab id", () => {
      for (const p of [
        { name: "Claude", command: CLAUDE_RUN, resume: CLAUDE_RESUME_RUN },
      ]) {
        expect(upgradeSnapshot(p)).toEqual(p);
      }
    });

    it("brings tab-id snapshots from before the MCP toggle to the same conversation", () => {
      const p = {
        name: "Claude",
        command: `claude --session-id "$PITWALL_TAB_ID" ${MCP}`,
        resume: `claude --resume "$PITWALL_TAB_ID" ${MCP} || claude --session-id "$PITWALL_TAB_ID" ${MCP}`,
      };
      expect(upgradeSnapshot(p)).toEqual({ ...p, command: CLAUDE_RUN, resume: CLAUDE_RESUME_RUN });
    });

    it("upgrades untouched built-in Claude profiles from the --continue default", () => {
      const s = normalize({
        profiles: [
          {
            id: "claude",
            name: "Claude",
            command: 'claude --mcp-config "$PITWALL_MCP_CONFIG"',
            resume: 'claude --continue --mcp-config "$PITWALL_MCP_CONFIG" || claude --mcp-config "$PITWALL_MCP_CONFIG"',
            enabled: true,
          },
        ],
      });
      expect(s.profiles[0]).toMatchObject({ command: CLAUDE, resume: CLAUDE_RESUME, enabled: true, mcp: true });
    });

    it("other built-ins still upgrade normally for legacy tabs", () => {
      const codex = BUILTIN_PROFILES.find((p) => p.id === "codex")!;
      const run = sessionProfile(codex);
      const p = { name: "Codex", command: run.command, resume: withMcp("codex", "codex resume --last") };
      expect(upgradeSnapshot(p, true)).toEqual({ ...p, resume: run.resume });
    });
  });

  describe("Claude's per-tab conversation", () => {
    const TAB = '"$PITWALL_TAB_ID"';
    const run = (command: string, resume = "", mcp = false) => launch("claude", command, resume, mcp);

    it.each([
      ["claude", `claude --session-id ${TAB}`],
      ["claude --model opus", `claude --session-id ${TAB} --model opus`],
      ["cd x && claude", `cd x && claude --session-id ${TAB}`],
      // Already picking a conversation: left alone.
      ["claude --continue", "claude --continue"],
      ["claude -c", "claude -c"],
      ["claude --resume abc", "claude --resume abc"],
      ["claude --session-id 123", "claude --session-id 123"],
      ["claude-dev", "claude-dev"],
      ["", ""],
    ])("starts %j as %j", (command, expected) => {
      expect(run(command).command).toBe(expected);
    });

    it.each([
      ["claude --resume", `claude --resume ${TAB} || claude --session-id ${TAB}`],
      ["claude -r", `claude -r ${TAB} || claude --session-id ${TAB}`],
      ["claude --resume --model opus", `claude --resume ${TAB} --model opus || claude --session-id ${TAB}`],
      // An explicit id or another way to resume: no tab id, no added fallback.
      ["claude --resume abc", "claude --resume abc"],
      ["claude --continue", "claude --continue"],
      // The user's own fallback: kept, and its fresh start gets the tab id too.
      ["claude --resume || claude", `claude --resume ${TAB} || claude --session-id ${TAB}`],
      ["", ""],
    ])("resumes %j as %j", (resume, expected) => {
      expect(run("claude", resume).resume).toBe(expected);
    });

    it("only per-tab resumes count as resuming the tab, not their fallback", () => {
      expect(resumesTab(run("claude", "claude --resume").resume)).toBe(true);
      expect(resumesTab(run("claude", "claude --continue").resume)).toBe(false);
      expect(resumesTab(`claude --continue || claude --session-id ${TAB}`)).toBe(false);
      expect(resumesTab('claude --resume "$env:PITWALL_TAB_ID"; if (-not $?) { claude }')).toBe(true);
    });

    it("leaves other agents' commands alone", () => {
      expect(launch("codex", "codex resume --last", "codex resume --last", false)).toEqual({
        command: "codex resume --last",
        resume: "codex resume --last",
      });
    });

    it("moves the tab id out of profiles saved by the build before", () => {
      const s = normalize({
        profiles: [
          {
            id: "claude",
            name: "Claude",
            command: `claude --session-id ${TAB} ${MCP}`,
            resume: `claude --resume ${TAB} ${MCP} || claude --session-id ${TAB} ${MCP}`,
            enabled: true,
          },
        ],
      });
      expect(s.profiles[0]).toMatchObject({ command: "claude", resume: "claude --resume", mcp: true });
    });
  });

  describe("MCP toggle", () => {
    const profile = (id: string, command: string, resume = "", mcp = true): Profile => ({
      id,
      name: id,
      command,
      resume,
      enabled: true,
      mcp,
    });

    it.each([
      ["claude", "claude", `claude ${MCP}`],
      ["claude", "claude --model opus", `claude ${MCP} --model opus`],
      ["claude", "claude --continue || claude", `claude ${MCP} --continue || claude ${MCP}`],
      ["claude", "cd sub && claude", `cd sub && claude ${MCP}`],
      ["claude", "FOO=1 claude -p", `FOO=1 claude ${MCP} -p`],
      ["claude", "claude-dev", "claude-dev"],
      ["claude", "/opt/bin/claude", "/opt/bin/claude"],
      ["claude", "echo claude", "echo claude"],
      ["claude", "", ""],
      [
        "codex",
        "codex resume --last || codex",
        'codex -c mcp_servers.pitwall.url=$PITWALL_MCP_URL -c mcp_servers.pitwall.bearer_token_env_var=PITWALL_MCP_TOKEN resume --last || codex -c mcp_servers.pitwall.url=$PITWALL_MCP_URL -c mcp_servers.pitwall.bearer_token_env_var=PITWALL_MCP_TOKEN',
      ],
      ["opencode", "opencode --continue", 'OPENCODE_CONFIG_CONTENT="$PITWALL_OPENCODE_CONFIG" opencode --continue'],
      ["pi", "pi --continue || pi", 'pi -e "$PITWALL_PI_EXTENSION" --continue || pi -e "$PITWALL_PI_EXTENSION"'],
      ["pi", "pip install x", "pip install x"],
      ["shell", "claude", "claude"],
      ["mine", "claude", "claude"],
    ])("%s: %s runs as %s", (id, command, run) => {
      expect(withMcp(id, command)).toBe(run);
    });

    it("adds the flags only while the toggle is on", () => {
      expect(sessionProfile(profile("pi", "pi", "pi --continue"))).toEqual({
        name: "pi",
        command: 'pi -e "$PITWALL_PI_EXTENSION"',
        resume: 'pi -e "$PITWALL_PI_EXTENSION" --continue',
      });
      expect(sessionProfile(profile("pi", "pi", "pi --continue", false))).toEqual({
        name: "pi",
        command: "pi",
        resume: "pi --continue",
      });
      // Custom profiles never get flags, whatever the field says.
      expect(sessionProfile(profile("mine", "claude", "", true)).command).toBe("claude");
    });

    it("shows built-ins without MCP flags and with the toggle on", () => {
      for (const p of BUILTIN_PROFILES) {
        expect(p.command + p.resume, p.id).not.toMatch(/PITWALL_MCP|PITWALL_PI_EXTENSION|PITWALL_OPENCODE|mcp_servers/);
        expect(p.mcp, p.id).toBe(MCP_AGENTS.includes(p.id));
      }
      expect(MCP_AGENTS).toEqual(["claude", "codex", "opencode", "pi"]);
    });

    it("moves flags saved in commands into the toggle, also in customised commands", () => {
      const s = normalize({
        profiles: [
          { id: "claude", name: "Claude", command: `claude ${MCP} --model opus`, resume: `claude --continue ${MCP}`, enabled: true },
          { id: "pi", name: "pi", command: "pi --verbose", resume: "", enabled: true },
        ],
      });
      expect(s.profiles[0]).toMatchObject({ command: "claude --model opus", resume: "claude --continue", mcp: true });
      // A customised command without the flags: MCP was off.
      expect(s.profiles[1]).toMatchObject({ command: "pi --verbose", mcp: false });
    });

    it("keeps an explicit toggle", () => {
      const s = normalize({
        profiles: [
          { id: "codex", name: "Codex", command: "codex", resume: "codex resume --last || codex", enabled: true, mcp: false },
        ],
      });
      expect(s.profiles[0].mcp).toBe(false);
      expect(normalize(structuredClone(s))).toEqual(s);
    });
  });

  it("leaves customised built-ins alone", () => {
    const s = normalize({ profiles: [{ id: "claude", name: "Claude", command: "claude --model opus", resume: "" }] });
    expect(s.profiles[0].command).toBe("claude --model opus");
  });
});
