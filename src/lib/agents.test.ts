import { describe, expect, it } from "vitest";
import { ORANGERY_FLAGS } from "./agent-flags";
import {
  AGENT_KINDS,
  detectAgent,
  newlineFor,
  withMcp,
  programName,
  rejectedFlag,
  SANDBOX_AGENTS,
  validAgentField,
} from "./agents";
import { BUILTIN_PROFILES, isAgent, sessionProfile, type Profile } from "./settings.svelte";

const MCP = '--mcp-config "$ORANGERY_MCP_CONFIG"';
const HOOK = '--settings "$ORANGERY_CLAUDE_SETTINGS"';
const TAB = '"$ORANGERY_TAB_ID"';

const profile = (id: string, command: string, resume = "", extra: Partial<Profile> = {}): Profile => ({
  id,
  name: id,
  command,
  resume,
  enabled: true,
  mcp: true,
  sandbox: "host",
  sandboxAllow: [],
  sandboxDeny: [],
  awsProfiles: [],
  awsDefault: "",
  sandboxMounts: [],
  ...extra,
});

describe("detecting the agent a profile runs", () => {
  it("goes by the program its command starts", () => {
    expect(programName("FOO=1 BAR=x /usr/local/bin/claude -c")).toBe("claude");
    expect(programName("C:\\Tools\\codex.exe resume")).toBe("codex");
    expect(programName("'opencode' --continue")).toBe("opencode");
    expect(programName("FOO=1")).toBeNull();
    expect(detectAgent({ command: "claude --model opus" })).toBe("claude");
    expect(detectAgent({ command: "pi" })).toBe("pi");
    for (const other of ["", "bash", "aider --yes", "claude-wrapper", "cd x && claude"]) {
      expect(detectAgent({ command: other }), other).toBeNull();
    }
  });

  it("lets an explicit agent field win", () => {
    expect(detectAgent({ command: "my-claude --x", agent: "claude" })).toBe("claude");
    expect(detectAgent({ command: "claude", agent: "none" })).toBeNull();
    expect(detectAgent({ command: "claude", agent: "codex" })).toBe("codex");
    expect(validAgentField("none") && validAgentField("pi")).toBe(true);
    expect(validAgentField("bash") || validAgentField(undefined)).toBe(false);
  });

  it("finds every built-in agent from its own command", () => {
    for (const p of BUILTIN_PROFILES) expect(detectAgent(p), p.id).toBe(p.id === "shell" ? null : p.id);
    expect(AGENT_KINDS).toEqual(["claude", "codex", "opencode", "pi"]);
    expect(SANDBOX_AGENTS).toEqual(["claude", "codex", "opencode"]);
  });
});

describe("newlineFor", () => {
  it("is the agent's own, on the host and in a sandbox", () => {
    const data = (tab: Parameters<typeof newlineFor>[0]) => newlineFor(tab)?.data;
    expect(data({ command: "claude --model opus" })).toBe("\x1b\r");
    expect(data({ command: "pi" })).toBe("\n");
    expect(data({ command: "", sandbox: { agent: "codex" } })).toBe("\x1b\r");
    // Launch commands can start with something else (opencode's config on Windows).
    expect(data({ command: "$env:X=1; opencode", plain: { command: "opencode" } })).toBe("\x1b\r");
    // Restored tabs may have nothing but that.
    expect(data({ command: withMcp("opencode", "opencode") })).toBe("\x1b\r");
  });
  it("names the programs it's for: the agent and the profile's own", () => {
    expect(newlineFor({ command: "/opt/bin/claude -c" })?.programs).toEqual(["claude"]);
    const own = { data: "\x1b\r", programs: ["claude", "my-claude"] };
    expect(newlineFor({ command: "my-claude", agent: "claude" })).toEqual(own);
    // A tab saved before the field was kept: its launch command still says so.
    expect(newlineFor({ command: `my-claude ${MCP} --x`, plain: { command: "my-claude --x" } })).toEqual(own);
  });
  it("is nothing for shells and other programs", () => {
    for (const command of ["", "bash", "aider"]) expect(newlineFor({ command }), command).toBeNull();
    expect(newlineFor({ command: "claude", agent: "none" })).toBeNull();
    expect(newlineFor({ command: "", sandbox: { agent: "shell" } })).toBeNull();
  });
});

describe("agent handling follows the program, not the profile id", () => {
  it("gives a user's own Claude profile a per-tab conversation and MCP", () => {
    const run = sessionProfile(profile("my-opus", "claude --model opus", "claude --resume"));
    expect(run.command).toBe(`claude ${MCP} ${HOOK} --session-id ${TAB} --model opus`);
    expect(run.resume).toContain(`claude ${MCP} ${HOOK} --resume "$ORANGERY_CLAUDE_SESSION"`);
    expect(isAgent(profile("my-opus", "claude --model opus"))).toBe(true);
  });

  it("leaves a profile that happens to be called claude alone when it runs something else", () => {
    expect(sessionProfile(profile("claude", "bash", "bash -l"))).toEqual({
      id: "claude",
      name: "claude",
      command: "bash",
      resume: "bash -l",
    });
    expect(isAgent(profile("claude", "bash"))).toBe(false);
  });

  it("takes the explicit agent field over the command", () => {
    // A wrapper the user says is Claude gets Claude's flags.
    const wrapped = sessionProfile(profile("w", "my-claude --x", "", { agent: "claude" }));
    // The tab keeps the field: later edits of its profile don't change it.
    expect(wrapped.agent).toBe("claude");
    expect(wrapped.command).toBe(`my-claude ${MCP} ${HOOK} --session-id ${TAB} --x`);
    // `none`: Claude run as a plain command.
    expect(sessionProfile(profile("plain", "claude", "", { agent: "none" })).command).toBe("claude");
    expect(isAgent(profile("plain", "claude", "", { agent: "none" }))).toBe(false);
  });

  it("finds the agent behind a path or variables", () => {
    expect(sessionProfile(profile("p", "/opt/bin/claude")).command).toBe(
      `/opt/bin/claude ${MCP} ${HOOK} --session-id ${TAB}`,
    );
    expect(sessionProfile(profile("p", "FOO=1 codex", "", { mcp: false })).command).toBe("FOO=1 codex");
  });

  it("keeps the built-in profiles' commands", () => {
    const claude = sessionProfile(BUILTIN_PROFILES[0]);
    expect(claude.command).toBe(`claude ${MCP} ${HOOK} --session-id ${TAB}`);
    expect(claude.resume).toBe(
      `claude ${MCP} ${HOOK} --resume "$ORANGERY_CLAUDE_SESSION" || claude ${MCP} ${HOOK} --session-id ${TAB}`,
    );
  });
});

describe("Orangery's own options", () => {
  it("are all listed in agent-flags.ts, which the weekly agent check reads", () => {
    for (const p of BUILTIN_PROFILES) {
      const kind = detectAgent(p);
      if (!kind) continue;
      const run = sessionProfile({ ...p, mcp: true, sandbox: "host" });
      const plain = new Set(`${p.command} ${p.resume}`.split(/\s+/));
      const added = `${run.command} ${run.resume}`.split(/\s+/).filter((w) => w.startsWith("-") && !plain.has(w));
      for (const flag of added) expect(ORANGERY_FLAGS[kind], `${kind} ${flag}`).toContain(flag);
      // A tab keeps the profile's own commands to fall back to.
      if (added.length) expect(run.plain).toEqual({ command: p.command, resume: p.resume });
    }
  });

  it("spots an agent refusing one of them", () => {
    const ours = 'claude --settings "$S" --session-id "$T" -c';
    expect(rejectedFlag("error: unknown option '--session-id'", ours, "claude -c")).toBe("--session-id");
    expect(rejectedFlag("\x1b[1merror:\x1b[0m unexpected argument '-c' found", "codex -c a=b", "codex")).toBe("-c");
    expect(rejectedFlag("Error: Unknown option: -e", 'pi -e "$X"', "pi")).toBe("-e");
    expect(rejectedFlag("Unrecognized option: --settings", ours, "claude")).toBe("--settings");
    // The user's own options, or ordinary output, never count.
    expect(rejectedFlag("error: unknown option '-c'", ours, "claude -c")).toBeNull();
    expect(rejectedFlag("Welcome back!", ours, "claude")).toBeNull();
  });
});
