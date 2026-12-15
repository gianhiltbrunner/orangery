import { describe, expect, it } from "vitest";
import { AGENT_KINDS, detectAgent, programName, SANDBOX_AGENTS, validAgentField } from "./agents";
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
  awsProfile: "",
  awsRegion: "",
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

describe("agent handling follows the program, not the profile id", () => {
  it("gives a user's own Claude profile a per-tab conversation and MCP", () => {
    const run = sessionProfile(profile("my-opus", "claude --model opus", "claude --resume"));
    expect(run.command).toBe(`claude ${MCP} ${HOOK} --session-id ${TAB} --model opus`);
    expect(run.resume).toContain(`claude ${MCP} ${HOOK} --resume "$ORANGERY_CLAUDE_SESSION"`);
    expect(isAgent(profile("my-opus", "claude --model opus"))).toBe(true);
  });

  it("leaves a profile that happens to be called claude alone when it runs something else", () => {
    expect(sessionProfile(profile("claude", "bash", "bash -l"))).toEqual({
      name: "claude",
      command: "bash",
      resume: "bash -l",
    });
    expect(isAgent(profile("claude", "bash"))).toBe(false);
  });

  it("takes the explicit agent field over the command", () => {
    // A wrapper the user says is Claude gets Claude's flags.
    const wrapped = sessionProfile(profile("w", "my-claude --x", "", { agent: "claude" }));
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
