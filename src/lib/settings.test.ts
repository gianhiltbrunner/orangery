import { isAgentKind } from "./agents";
import { describe, expect, it } from "vitest";
import {
  BUILTIN_PROFILES,
  DEFAULTS,
  launch,
  resumesTab,
  sandboxRun,
  splitCommand,
  validHost,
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
const MCP = '--mcp-config "$ORANGERY_MCP_CONFIG"';
const HOOK = '--settings "$ORANGERY_CLAUDE_SETTINGS"';
const CLAUDE_RUN = `claude ${MCP} ${HOOK} --session-id "$ORANGERY_TAB_ID"`;
const CLAUDE_RESUME_RUN = `claude ${MCP} ${HOOK} --resume "$ORANGERY_CLAUDE_SESSION" || ${CLAUDE_RUN}`;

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
    expect(s.profiles[0]).toEqual({
      id: "x",
      name: "Codex",
      command: "codex",
      resume: "",
      enabled: false,
      mcp: false,
      sandbox: "host",
      sandboxAllow: [],
      sandboxDeny: [],
      awsProfile: "",
      awsRegion: "",
      sandboxMounts: [],
    });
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
      profiles: [
        {
          id: "pi",
          name: "pi",
          command: 'pi -e "$ORANGERY_PI_EXTENSION"',
          resume: 'pi --continue -e "$ORANGERY_PI_EXTENSION"',
          enabled: true,
        },
      ],
      builtins: ["claude", "codex", "opencode", "pi", "shell"],
    });
    expect(s.profiles[0]).toMatchObject({ command: "pi", resume: "pi --continue || pi", mcp: true, enabled: true });
  });

  it("upgrades saved tabs that still carry an old built-in resume command", () => {
    const old = {
      name: "Claude",
      command: 'claude --mcp-config "$ORANGERY_MCP_CONFIG"',
      resume: 'claude --continue --mcp-config "$ORANGERY_MCP_CONFIG"',
    };
    expect(upgradeSnapshot(old)).toEqual({ ...old, command: CLAUDE_RUN, resume: CLAUDE_RESUME_RUN });
    const custom = { name: "Mine", command: "claude --model opus", resume: "claude --continue" };
    expect(upgradeSnapshot(custom)).toBe(custom);
    expect(upgradeSnapshot(custom, true)).toBe(custom);
  });

  it("renames the variables of commands saved before the app was called Orangery", () => {
    // A built-in from then upgrades like any old default...
    const old = {
      name: "Claude",
      command: 'claude --mcp-config "$PITWALL_MCP_CONFIG"',
      resume: 'claude --continue --mcp-config "$PITWALL_MCP_CONFIG"',
    };
    expect(upgradeSnapshot(old)).toEqual({ ...old, command: CLAUDE_RUN, resume: CLAUDE_RESUME_RUN });
    // ...and the user's own commands keep working.
    const mine = {
      name: "Mine",
      command: 'codex -c mcp_servers.pitwall.url="$PITWALL_MCP_URL" --x',
      resume: 'echo "$PITWALL_TAB_ID"',
    };
    expect(upgradeSnapshot(mine)).toEqual({
      name: "Mine",
      command: 'codex -c mcp_servers.orangery.url="$ORANGERY_MCP_URL" --x',
      resume: 'echo "$ORANGERY_TAB_ID"',
    });
    const s = normalize({
      profiles: [{ id: "x1", name: "Mine", command: 'my-agent --tab "$PITWALL_TAB_ID"', resume: "" }],
    });
    expect(s.profiles[0].command).toBe('my-agent --tab "$ORANGERY_TAB_ID"');
  });

  describe("Claude tabs resume their own conversation", () => {
    const LEGACY = `claude ${MCP}`;
    const LEGACY_RESUME = `claude ${MCP} --continue || ${LEGACY}`;

    it("starts each tab under its tab id and resumes that id, else starts fresh", () => {
      const claude = BUILTIN_PROFILES.find((p) => p.id === "claude")!;
      expect([claude.command, claude.resume, claude.mcp]).toEqual([CLAUDE, CLAUDE_RESUME, true]);
      expect(sessionProfile(claude)).toEqual({
        id: "claude",
        name: "Claude",
        command: CLAUDE_RUN,
        resume: CLAUDE_RESUME_RUN,
        plain: { command: claude.command, resume: claude.resume },
      });
    });

    it.each([
      ["claude", ""],
      ["claude", "claude --continue"],
      ['claude --mcp-config "$ORANGERY_MCP_CONFIG"', 'claude --continue --mcp-config "$ORANGERY_MCP_CONFIG"'],
      [
        'claude --mcp-config "$ORANGERY_MCP_CONFIG"',
        'claude --continue --mcp-config "$ORANGERY_MCP_CONFIG" || claude --mcp-config "$ORANGERY_MCP_CONFIG"',
      ],
    ])("tabs saved before tab ids (%s / %s) keep resuming the folder's latest conversation", (command, resume) => {
      const p = { name: "Claude", command, resume };
      expect(upgradeSnapshot(p, true)).toEqual({ ...p, command: LEGACY, resume: LEGACY_RESUME });
      // With a tab id they move to the exact resume.
      expect(upgradeSnapshot(p, false)).toEqual({ ...p, command: CLAUDE_RUN, resume: CLAUDE_RESUME_RUN });
    });

    it("leaves current snapshots alone, with or without a tab id", () => {
      for (const p of [{ name: "Claude", command: CLAUDE_RUN, resume: CLAUDE_RESUME_RUN }]) {
        expect(upgradeSnapshot(p)).toEqual(p);
      }
    });

    it("brings tab-id snapshots from before the MCP toggle to the same conversation", () => {
      const p = {
        name: "Claude",
        command: `claude --session-id "$ORANGERY_TAB_ID" ${MCP}`,
        resume: `claude --resume "$ORANGERY_TAB_ID" ${MCP} || claude --session-id "$ORANGERY_TAB_ID" ${MCP}`,
      };
      expect(upgradeSnapshot(p)).toEqual({ ...p, command: CLAUDE_RUN, resume: CLAUDE_RESUME_RUN });
    });

    it("upgrades untouched built-in Claude profiles from the --continue default", () => {
      const s = normalize({
        profiles: [
          {
            id: "claude",
            name: "Claude",
            command: 'claude --mcp-config "$ORANGERY_MCP_CONFIG"',
            resume:
              'claude --continue --mcp-config "$ORANGERY_MCP_CONFIG" || claude --mcp-config "$ORANGERY_MCP_CONFIG"',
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
    const TAB = '"$ORANGERY_TAB_ID"';
    // The conversation Claude last reported for the tab (its SessionStart hook).
    const CS = '"$ORANGERY_CLAUDE_SESSION"';
    const H = HOOK;
    const run = (command: string, resume = "", mcp = false) => launch("claude", command, resume, mcp);

    it.each([
      ["claude", `claude ${H} --session-id ${TAB}`],
      ["claude --model opus", `claude ${H} --session-id ${TAB} --model opus`],
      ["cd x && claude", `cd x && claude ${H} --session-id ${TAB}`],
      // Already picking a conversation: left alone (but the hook still reports it).
      ["claude --continue", `claude ${H} --continue`],
      ["claude -c", `claude ${H} -c`],
      ["claude --resume abc", `claude ${H} --resume abc`],
      ["claude --session-id 123", `claude ${H} --session-id 123`],
      // The user's own settings: theirs (no hook, so no id tracking).
      ["claude --settings mine.json", `claude --session-id ${TAB} --settings mine.json`],
      ["claude-dev", "claude-dev"],
      ["", ""],
    ])("starts %j as %j", (command, expected) => {
      expect(run(command).command).toBe(expected);
    });

    it.each([
      ["claude --resume", `claude ${H} --resume ${CS} || claude ${H} --session-id ${TAB}`],
      ["claude -r", `claude ${H} -r ${CS} || claude ${H} --session-id ${TAB}`],
      ["claude --resume --model opus", `claude ${H} --resume ${CS} --model opus || claude ${H} --session-id ${TAB}`],
      // An explicit id or another way to resume: no tab id, no added fallback.
      ["claude --resume abc", `claude ${H} --resume abc`],
      ["claude --continue", `claude ${H} --continue`],
      // The user's own fallback: kept, and its fresh start gets the tab id too.
      ["claude --resume || claude", `claude ${H} --resume ${CS} || claude ${H} --session-id ${TAB}`],
      ["", ""],
    ])("resumes %j as %j", (resume, expected) => {
      expect(run("claude", resume).resume).toBe(expected);
    });

    it("only per-tab resumes count as resuming the tab, not their fallback", () => {
      expect(resumesTab(run("claude", "claude --resume").resume)).toBe(true);
      expect(resumesTab(run("claude", "claude --continue").resume)).toBe(false);
      expect(resumesTab(`claude --continue || claude --session-id ${TAB}`)).toBe(false);
      expect(resumesTab('claude --resume "$env:ORANGERY_TAB_ID"; if (-not $?) { claude }')).toBe(true);
      expect(resumesTab('claude --resume "$env:ORANGERY_CLAUDE_SESSION"; if (-not $?) { claude }')).toBe(true);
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
      sandbox: "host",
      sandboxAllow: [],
      sandboxDeny: [],
      awsProfile: "",
      awsRegion: "",
      sandboxMounts: [],
    });

    it.each([
      ["claude", "claude", `claude ${MCP}`],
      ["claude", "claude --model opus", `claude ${MCP} --model opus`],
      ["claude", "claude --continue || claude", `claude ${MCP} --continue || claude ${MCP}`],
      ["claude", "cd sub && claude", `cd sub && claude ${MCP}`],
      ["claude", "FOO=1 claude -p", `FOO=1 claude ${MCP} -p`],
      ["claude", "claude-dev", "claude-dev"],
      ["claude", "/opt/bin/claude", `/opt/bin/claude ${MCP}`],
      ["claude", "echo claude", "echo claude"],
      ["claude", "", ""],
      [
        "codex",
        "codex resume --last || codex",
        "codex -c mcp_servers.orangery.url=$ORANGERY_MCP_URL -c mcp_servers.orangery.bearer_token_env_var=ORANGERY_MCP_TOKEN resume --last || codex -c mcp_servers.orangery.url=$ORANGERY_MCP_URL -c mcp_servers.orangery.bearer_token_env_var=ORANGERY_MCP_TOKEN",
      ],
      ["opencode", "opencode --continue", 'OPENCODE_CONFIG_CONTENT="$ORANGERY_OPENCODE_CONFIG" opencode --continue'],
      ["pi", "pi --continue || pi", 'pi -e "$ORANGERY_PI_EXTENSION" --continue || pi -e "$ORANGERY_PI_EXTENSION"'],
      ["pi", "pip install x", "pip install x"],
      ["shell", "claude", "claude"],
      ["mine", "claude", "claude"],
    ])("%s: %s runs as %s", (id, command, run) => {
      expect(withMcp(isAgentKind(id) ? id : null, command)).toBe(run);
    });

    it("adds the flags only while the toggle is on", () => {
      expect(sessionProfile(profile("pi", "pi", "pi --continue"))).toEqual({
        id: "pi",
        name: "pi",
        command: 'pi -e "$ORANGERY_PI_EXTENSION"',
        resume: 'pi -e "$ORANGERY_PI_EXTENSION" --continue',
        // What the tab can run instead if pi refuses Orangery's option.
        plain: { command: "pi", resume: "pi --continue" },
      });
      expect(sessionProfile(profile("pi", "pi", "pi --continue", false))).toEqual({
        id: "pi",
        name: "pi",
        command: "pi",
        resume: "pi --continue",
      });
      // Profiles get flags for the agent they run, whatever their id.
      expect(sessionProfile(profile("mine", "claude", "", true)).command).toBe(
        `claude ${MCP} --settings "$ORANGERY_CLAUDE_SETTINGS" --session-id "$ORANGERY_TAB_ID"`,
      );
      expect(sessionProfile(profile("mine", "aider", "", true)).command).toBe("aider");
    });

    it("shows built-ins without MCP flags and with the toggle on", () => {
      for (const p of BUILTIN_PROFILES) {
        expect(p.command + p.resume, p.id).not.toMatch(
          /ORANGERY_MCP|ORANGERY_PI_EXTENSION|ORANGERY_OPENCODE|mcp_servers/,
        );
        expect(p.mcp, p.id).toBe(MCP_AGENTS.includes(p.id));
      }
      expect(MCP_AGENTS).toEqual(["claude", "codex", "opencode", "pi"]);
    });

    it("moves flags saved in commands into the toggle, also in customised commands", () => {
      const s = normalize({
        profiles: [
          {
            id: "claude",
            name: "Claude",
            command: `claude ${MCP} --model opus`,
            resume: `claude --continue ${MCP}`,
            enabled: true,
          },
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
          {
            id: "codex",
            name: "Codex",
            command: "codex",
            resume: "codex resume --last || codex",
            enabled: true,
            mcp: false,
          },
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

  describe("Docker Sandbox", () => {
    const p = (command: string, resume = "", extra: Partial<Profile> = {}): Profile => ({
      id: "x",
      name: "X",
      command,
      resume,
      enabled: true,
      mcp: false,
      sandbox: "sbx",
      sandboxAllow: [],
      sandboxDeny: [],
      awsProfile: "",
      awsRegion: "",
      sandboxMounts: [],
      ...extra,
    });

    it.each([
      ["claude", ["claude"]],
      ["  codex   -m  gpt  ", ["codex", "-m", "gpt"]],
      ['claude --append-system-prompt "be brief"', ["claude", "--append-system-prompt", "be brief"]],
      ["opencode 'a b' c\\ d", ["opencode", "a b", "c d"]],
      ['claude ""', ["claude", ""]],
      ["", []],
    ])("splits %j into its words", (command, words) => {
      expect(splitCommand(command)).toEqual(words);
    });

    it.each([
      "claude && rm -rf ~",
      "claude | tee",
      "claude; ls",
      "claude > out",
      "claude $HOME",
      "claude `id`",
      "claude $(id)",
      'claude "open',
      "claude *",
    ])("refuses shell syntax in %j", (command) => {
      expect(splitCommand(command)).toBeNull();
    });

    it("runs agents with their arguments, and resumes with --continue in the tab's own sandbox", () => {
      expect(sandboxRun(p("claude --model opus", "claude --resume"))).toEqual({
        provider: "sbx",
        agent: "claude",
        args: ["--model", "opus"],
        resumeArgs: ["--continue"],
        allow: [],
        deny: [],
        mounts: [],
      });
      expect(sandboxRun(p("codex", "codex resume --last || codex"))).toMatchObject({
        agent: "codex",
        resumeArgs: ["resume", "--last"],
      });
      expect(sandboxRun(p("opencode"))).toMatchObject({ agent: "opencode", args: [], resumeArgs: [] });
      expect(sandboxRun(p(""))).toMatchObject({ agent: "shell", args: [] });
    });

    it("carries the agent's own network rules", () => {
      const run = sandboxRun(p("claude", "", { sandboxAllow: ["registry.npmjs.org"], sandboxDeny: ["*.example.com"] }));
      expect([run.allow, run.deny]).toEqual([["registry.npmjs.org"], ["*.example.com"]]);
    });

    it.each([
      ["pi", "", /not pi/],
      ["aider --yes", "", /not aider/],
      ["claude && x", "", /Shell syntax/],
      ["claude", "codex resume", /must start with claude/],
    ])("explains why %j can't run in a sandbox", (command, resume, why) => {
      expect(sandboxRun(p(command, resume)).error).toMatch(why);
    });

    it("sessionProfile: sandboxed profiles get an sbx run, with Orangery along while its server runs", () => {
      const claude = BUILTIN_PROFILES.find((b) => b.id === "claude")!;
      const run = sessionProfile({ ...claude, sandbox: "sbx" });
      expect(run.sandbox).toMatchObject({ agent: "claude", args: [], inject: true, mcp: true });
      expect(run.command).toBe("claude");
      // The agent's toggle off: Orangery still comes along, the agent isn't connected.
      expect(sessionProfile({ ...claude, sandbox: "sbx", mcp: false }).sandbox).toMatchObject({
        inject: true,
        mcp: false,
      });
      // The server off: nothing of Orangery goes in.
      expect(sessionProfile({ ...claude, sandbox: "sbx" }, { mcp: false }).sandbox).toMatchObject({
        inject: false,
        mcp: false,
      });
      // A plain shell gets the editor and CLI, no agent to connect.
      const shell = BUILTIN_PROFILES.find((b) => b.id === "shell")!;
      expect(sessionProfile({ ...shell, sandbox: "sbx" }).sandbox).toMatchObject({
        agent: "shell",
        inject: true,
        mcp: false,
      });
      expect(sessionProfile(claude).sandbox).toBeUndefined();
      expect(sessionProfile(claude).command).toBe(CLAUDE_RUN);
    });

    it("brings AWS along as the chosen host profile, only with Orangery's server on", () => {
      const claude = { ...BUILTIN_PROFILES.find((b) => b.id === "claude")!, sandbox: "sbx" as const };
      const withAws = { ...claude, awsProfile: "bafu-agent-test", awsRegion: "eu-central-2" };
      expect(sessionProfile(withAws).sandbox?.aws).toEqual({ profile: "bafu-agent-test", region: "eu-central-2" });
      expect(sessionProfile(withAws, { mcp: false }).sandbox?.aws).toBeNull();
      expect(sessionProfile({ ...withAws, awsRegion: "" }).sandbox?.aws).toBeNull();
      expect(sessionProfile(claude).sandbox?.aws).toBeNull();
    });

    it("keeps a sandbox's extra folders, dropping paths sbx can't take", () => {
      const s = normalize({
        profiles: [
          {
            id: "a",
            name: "A",
            command: "claude",
            sandboxMounts: [
              { path: "/data/docs", write: false },
              { path: "/data/out", write: true },
              { path: "relative", write: true },
              { path: "/a:b", write: false },
              { path: "C:\\work\\x", write: "yes" },
              "nonsense",
            ],
          },
        ],
      });
      expect(s.profiles[0].sandboxMounts).toEqual([
        { path: "/data/docs", write: false },
        { path: "/data/out", write: true },
        { path: "C:\\work\\x", write: false },
      ]);
      const claude = { ...BUILTIN_PROFILES.find((b) => b.id === "claude")!, sandbox: "sbx" as const };
      expect(
        sessionProfile({ ...claude, sandboxMounts: [{ path: "/data/docs", write: false }] }).sandbox?.mounts,
      ).toEqual([{ path: "/data/docs", write: false }]);
    });

    it("keeps valid AWS settings and drops bad ones", () => {
      const s = normalize({
        profiles: [
          { id: "a", name: "A", command: "claude", awsProfile: "dev-role", awsRegion: "eu-west-1" },
          { id: "b", name: "B", command: "claude", awsProfile: "--debug", awsRegion: "EU WEST" },
        ],
      });
      expect([s.profiles[0].awsProfile, s.profiles[0].awsRegion]).toEqual(["dev-role", "eu-west-1"]);
      expect([s.profiles[1].awsProfile, s.profiles[1].awsRegion]).toEqual(["", ""]);
    });

    it("requireSandbox puts agents (not plain shells) in a sandbox", () => {
      const shell = BUILTIN_PROFILES.find((b) => b.id === "shell")!;
      for (const id of ["claude", "codex", "opencode", "pi"]) {
        const agent = BUILTIN_PROFILES.find((b) => b.id === id)!;
        expect(sessionProfile(agent, { requireSandbox: true }).sandbox, id).toBeDefined();
      }
      expect(sessionProfile(shell, { requireSandbox: true }).sandbox).toBeUndefined();
      // A custom profile that starts an agent counts too.
      expect(
        sessionProfile(p("claude --model x", "", { sandbox: "host", id: "mine" }), { requireSandbox: true }).sandbox,
      ).toBeDefined();
      expect(
        sessionProfile(p("npm run dev", "", { sandbox: "host", id: "dev" }), { requireSandbox: true }).sandbox,
      ).toBeUndefined();
    });

    it("mcp: false leaves the MCP flags off even where the toggle is on", () => {
      const claude = BUILTIN_PROFILES.find((b) => b.id === "claude")!;
      expect(sessionProfile(claude, { mcp: false }).command).toBe(`claude ${HOOK} --session-id "$ORANGERY_TAB_ID"`);
    });

    it.each([
      "api.anthropic.com",
      "*.npmjs.org",
      "192.168.1.10",
      "192.168.1.10:1234",
      "localhost",
      "[::1]",
      "[::1]:8080",
    ])("accepts the host %j", (h) => expect(validHost(h)).toBe(true));

    it.each([
      "",
      "-rm",
      "--all",
      "a b",
      "a;b",
      "$(x)",
      "a/b",
      ".x",
      "x.",
      "a..b",
      "*",
      "*.",
      "x:",
      "x:abc",
      "x:123456",
      "[]",
      "[zz]",
      "[::1",
      "::1",
      "a:1:2",
      "*.*.x",
    ])("refuses the host %j (same rules as Rust)", (h) => expect(validHost(h)).toBe(false));

    it("keeps valid, distinct saved hosts and the sandbox choice", () => {
      const s = normalize({
        profiles: [
          {
            id: "claude",
            name: "Claude",
            command: "claude",
            resume: "claude --resume",
            sandbox: "sbx",
            sandboxAllow: ["a.com", "a.com", "--x", 3],
            sandboxDeny: "nope",
          },
          { id: "x", name: "X", command: "x", sandbox: "vm" },
        ],
      });
      expect(s.profiles[0]).toMatchObject({ sandbox: "sbx", sandboxAllow: ["a.com"], sandboxDeny: [] });
      expect(s.profiles[1].sandbox).toBe("host");
    });

    it("loads requireSandbox (off by default) and mcpServer (on by default)", () => {
      expect(normalize({})).toMatchObject({ requireSandbox: false, mcpServer: true });
      expect(normalize({ requireSandbox: true, mcpServer: false })).toMatchObject({
        requireSandbox: true,
        mcpServer: false,
      });
      expect(normalize({ requireSandbox: "yes", mcpServer: 0 })).toMatchObject({
        requireSandbox: false,
        mcpServer: true,
      });
    });
  });
});
