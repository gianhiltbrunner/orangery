import { describe, expect, it } from "vitest";
import { DEFAULT_PROVIDER, isProvider, providerOf, PROVIDERS } from "./sandbox-providers";
import { normalize, sandboxRun, sessionProfile, type Profile } from "./settings.svelte";
import { parseSaved } from "./session-store.svelte";

const profile = (extra: Partial<Profile> = {}): Profile => ({
  id: "c",
  name: "C",
  command: "claude",
  resume: "claude --resume",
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

describe("sandbox providers", () => {
  it("defaults to sbx and knows no others", () => {
    expect(DEFAULT_PROVIDER).toBe("sbx");
    expect(providerOf(undefined)).toBe(PROVIDERS.sbx);
    expect(providerOf(null)).toBe(PROVIDERS.sbx);
    expect(providerOf("sbx")).toBe(PROVIDERS.sbx);
    expect(providerOf("vm")).toBeNull();
    expect(isProvider("sbx") && !isProvider("host")).toBe(true);
    expect(PROVIDERS.sbx.agents).toEqual(["claude", "codex", "opencode", "shell"]);
    expect(PROVIDERS.sbx.explainError("error: not signed in to Docker")).toMatch(/sbx login/);
  });

  it("runs a profile with its own provider, and forced agents with the default one", () => {
    expect(sessionProfile(profile({ sandbox: "sbx" })).sandbox).toMatchObject({
      provider: "sbx",
      agent: "claude",
      resumeArgs: ["--continue"],
    });
    expect(sessionProfile(profile(), { requireSandbox: true }).sandbox?.provider).toBe("sbx");
    expect(sessionProfile(profile()).sandbox).toBeUndefined();
    expect(sandboxRun(profile({ command: "aider" })).error).toBe(
      "Docker Sandboxes can run claude, codex, opencode or a plain shell, not aider.",
    );
    // The agent comes from the profile's adapter: a user's `claude --model opus` runs sbx's claude.
    expect(sandboxRun(profile({ command: "claude --model opus", resume: "" }))).toMatchObject({
      agent: "claude",
      args: ["--model", "opus"],
    });
  });

  it("keeps settings and saved tabs from before there was a choice", () => {
    const s = normalize({
      profiles: [
        { id: "a", name: "A", command: "codex", sandbox: "sbx" },
        { id: "b", name: "B", command: "x", sandbox: "vm" },
      ],
    });
    expect(s.profiles.slice(0, 2).map((p) => p.sandbox)).toEqual(["sbx", "host"]);
    const saved = parseSaved({
      sessions: [
        {
          profile: { name: "C", command: "claude", resume: "", sandbox: { agent: "claude", args: [], resumeArgs: [] } },
          folder: "/a",
          name: "",
        },
        {
          profile: {
            name: "D",
            command: "claude",
            resume: "",
            sandbox: { provider: "vm", agent: "claude", args: [], resumeArgs: [] },
          },
          folder: "/a",
          name: "",
        },
      ],
    })!;
    expect(saved.sessions[0].profile.sandbox?.provider).toBe("sbx");
    expect(saved.sessions[1].profile.sandbox).toBeUndefined();
  });
});
