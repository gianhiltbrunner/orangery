import { describe, expect, it } from "vitest";
import { normalize, type SettingsData } from "../settings.svelte";
import { rebaseDraft } from "./rebase";

const base = (): SettingsData => normalize({});
const copy = (s: SettingsData): SettingsData => structuredClone(s);
const claude = (s: SettingsData) => s.profiles.find((p) => p.id === "claude")!;

describe("rebaseDraft", () => {
  it("takes outside changes to fields the user hasn't touched", () => {
    const b = base();
    const mine = copy(b);
    mine.theme = "nord";
    const theirs = copy(b);
    theirs.theme = "paper";
    theirs.uiScale = 120;
    claude(theirs).sandboxAllow = ["registry.opentofu.org"];
    const out = rebaseDraft(b, mine, theirs);
    expect(out.theme).toBe("nord");
    expect(out.uiScale).toBe(120);
    expect(claude(out).sandboxAllow).toEqual(["registry.opentofu.org"]);
  });

  it("keeps the user's edit of a profile field and merges the others", () => {
    const b = base();
    const mine = copy(b);
    claude(mine).sandboxAllow = ["github.com"];
    const theirs = copy(b);
    claude(theirs).sandboxAllow = ["registry.opentofu.org"];
    claude(theirs).sandbox = "sbx";
    const out = rebaseDraft(b, mine, theirs);
    expect(claude(out).sandboxAllow).toEqual(["github.com"]);
    expect(claude(out).sandbox).toBe("sbx");
  });

  it("adds profiles added on either side and drops untouched ones removed outside", () => {
    const b = base();
    const mine = copy(b);
    mine.profiles.push({ ...claude(b), id: "mine", name: "Mine" });
    const theirs = copy(b);
    theirs.profiles = theirs.profiles.filter((p) => p.id !== "codex");
    theirs.profiles.push({ ...claude(b), id: "claude-sbx", name: "Claude (sbx)", sandbox: "sbx" });
    const ids = rebaseDraft(b, mine, theirs).profiles.map((p) => p.id);
    expect(ids).toContain("mine");
    expect(ids).toContain("claude-sbx");
    expect(ids).not.toContain("codex");
  });

  it("keeps a profile removed outside when the user edited it", () => {
    const b = base();
    const mine = copy(b);
    mine.profiles.find((p) => p.id === "codex")!.name = "Codex 2";
    const theirs = copy(b);
    theirs.profiles = theirs.profiles.filter((p) => p.id !== "codex");
    expect(rebaseDraft(b, mine, theirs).profiles.map((p) => p.name)).toContain("Codex 2");
  });
});
