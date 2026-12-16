import { describe, expect, it } from "vitest";
import { awsDefaultOf, awsProfileList, awsRun, MAX_AWS_PROFILES, savedAwsRun, stillAllowedAws } from "./aws-profiles";
import { parseSaved } from "./session-store.svelte";
import { BUILTIN_PROFILES, normalize, sessionProfile } from "./settings.svelte";

const dev = { profile: "dev", region: "eu-west-1" };
const prod = { profile: "prod", region: "us-east-1" };

describe("AWS profiles", () => {
  it("cleans a saved list and moves single-profile settings to one", () => {
    expect(awsProfileList([dev, dev, { profile: "a b", region: "x" }, prod])).toEqual([dev, prod]);
    expect(awsProfileList(undefined, { awsProfile: "dev", awsRegion: "eu-west-1" })).toEqual([dev]);
    expect(awsProfileList(undefined, { awsProfile: "", awsRegion: "" })).toEqual([]);
    expect(awsProfileList([], { awsProfile: "dev", awsRegion: "eu-west-1" })).toEqual([]);
    const many = Array.from({ length: 12 }, (_, i) => ({ profile: `p${i}`, region: "eu-west-1" }));
    expect(awsProfileList(many)).toHaveLength(MAX_AWS_PROFILES);
  });

  it("passes on only complete rows, with the default", () => {
    expect(awsRun([dev, { profile: "prod", region: "" }], "prod")).toEqual({ profiles: [dev], default: "dev" });
    expect(awsRun([], "")).toBeNull();
  });

  it("reads a saved tab's AWS, old or new, and refuses malformed ones", () => {
    expect(savedAwsRun(undefined)).toBeNull();
    expect(savedAwsRun(null)).toBeNull();
    expect(savedAwsRun(dev)).toEqual({ profiles: [dev], default: "dev" });
    expect(savedAwsRun({ profiles: [dev, prod], default: "prod" })).toEqual({ profiles: [dev, prod], default: "prod" });
    for (const bad of [
      "dev",
      { profiles: [] },
      { profiles: [dev, dev] },
      { profiles: [{ profile: "--x", region: "eu-west-1" }] },
      { profiles: [{ profile: "dev", region: "" }] },
      { profile: "dev" },
      { profiles: Array.from({ length: 9 }, (_, i) => ({ profile: `p${i}`, region: "eu-west-1" })) },
    ]) {
      expect(savedAwsRun(bad), JSON.stringify(bad)).toBeUndefined();
    }
  });

  it("restores tabs saved with one AWS profile as a list of one", () => {
    const sandbox = (aws: unknown) => ({
      profile: {
        name: "C",
        command: "claude",
        resume: "",
        sandbox: { agent: "claude", args: [], resumeArgs: [], aws },
      },
      folder: "/a",
      name: "",
    });
    const saved = parseSaved({ sessions: [sandbox(dev), sandbox({ profile: "a]b", region: "x" })] })!;
    expect(saved.sessions[0].profile.sandbox?.aws).toEqual({ profiles: [dev], default: "dev" });
    expect(saved.sessions[1].profile.sandbox).toBeUndefined();
  });

  it("brings AWS along as the chosen host profiles, only with Orangery's server on", () => {
    const claude = { ...BUILTIN_PROFILES.find((b) => b.id === "claude")!, sandbox: "sbx" as const };
    const dev = { profile: "bafu-agent-test", region: "eu-central-2" };
    const prod = { profile: "prod-read", region: "us-east-1" };
    const withAws = { ...claude, awsProfiles: [dev, prod], awsDefault: "prod-read" };
    expect(sessionProfile(withAws).sandbox?.aws).toEqual({ profiles: [dev, prod], default: "prod-read" });
    expect(sessionProfile({ ...withAws, awsDefault: "" }).sandbox?.aws?.default).toBe("bafu-agent-test");
    expect(sessionProfile(withAws, { mcp: false }).sandbox?.aws).toBeNull();
    // A row still without a region isn't passed on; with none complete, no AWS.
    const half = { ...withAws, awsProfiles: [dev, { ...prod, region: "" }] };
    expect(sessionProfile(half).sandbox?.aws).toEqual({ profiles: [dev], default: "bafu-agent-test" });
    expect(sessionProfile({ ...withAws, awsProfiles: [{ ...dev, region: "" }] }).sandbox?.aws).toBeNull();
    expect(sessionProfile(claude).sandbox?.aws).toBeNull();
  });

  it("keeps valid AWS settings, drops bad ones, and moves single-profile ones to the list", () => {
    const s = normalize({
      profiles: [
        { id: "a", name: "A", command: "claude", awsProfile: "dev-role", awsRegion: "eu-west-1" },
        { id: "b", name: "B", command: "claude", awsProfile: "--debug", awsRegion: "EU WEST" },
        { id: "c", name: "C", command: "claude", awsProfile: "dev-role", awsRegion: "" },
        {
          id: "d",
          name: "D",
          command: "claude",
          awsProfiles: [
            { profile: "dev", region: "eu-west-1" },
            { profile: "dev", region: "us-east-1" },
            { profile: "a]b", region: "eu-west-1" },
            { profile: "prod", region: "EU" },
            "nonsense",
            ...Array.from({ length: 10 }, (_, i) => ({ profile: `p${i}`, region: "eu-west-1" })),
          ],
          awsDefault: "prod",
        },
        { id: "e", name: "E", command: "claude", awsProfiles: [], awsDefault: "--x" },
      ],
    });
    const [a, b, c, d, e] = s.profiles;
    expect([a.awsProfiles, a.awsDefault]).toEqual([[{ profile: "dev-role", region: "eu-west-1" }], ""]);
    expect("awsProfile" in a || "awsRegion" in a).toBe(false);
    expect(b.awsProfiles).toEqual([]);
    expect(c.awsProfiles).toEqual([{ profile: "dev-role", region: "" }]);
    expect(d.awsProfiles.length).toBe(8);
    expect(d.awsProfiles.slice(0, 3)).toEqual([
      { profile: "dev", region: "eu-west-1" },
      { profile: "prod", region: "" },
      { profile: "p0", region: "eu-west-1" },
    ]);
    expect(d.awsDefault).toBe("prod");
    expect(e.awsDefault).toBe("");
  });

  it("a host profile named default is always the default", () => {
    const list = [
      { profile: "dev", region: "eu-west-1" },
      { profile: "default", region: "us-east-1" },
    ];
    expect(awsDefaultOf(list, "dev")).toBe("default");
    expect(awsDefaultOf(list.slice(0, 1), "gone")).toBe("dev");
    expect(awsDefaultOf([], "")).toBe("");
  });
});

describe("a tab's AWS at its next start", () => {
  const saved = {
    profiles: [
      { profile: "dev", region: "eu-central-1" },
      { profile: "prod", region: "eu-central-1" },
    ],
    default: "prod",
  };
  const now = (list: { profile: string; region: string }[], awsDefault = "") => ({ awsProfiles: list, awsDefault });

  it("keeps only the profiles its profile still lists, revoking the rest", () => {
    expect(stillAllowedAws(saved, now([{ profile: "dev", region: "eu-central-1" }]))).toEqual({
      profiles: [{ profile: "dev", region: "eu-central-1" }],
      default: "dev",
    });
  });

  it("never adds profiles the tab didn't have, and takes current regions and default", () => {
    const run = stillAllowedAws(
      saved,
      now(
        [
          { profile: "prod", region: "us-east-1" },
          { profile: "dev", region: "eu-west-1" },
          { profile: "audit", region: "eu-west-1" },
        ],
        "dev",
      ),
    );
    expect(run).toEqual({
      profiles: [
        { profile: "prod", region: "us-east-1" },
        { profile: "dev", region: "eu-west-1" },
      ],
      default: "dev",
    });
  });

  it("gives none when its profile was deleted or lists none of them any more", () => {
    expect(stillAllowedAws(saved, null)).toBeNull();
    expect(stillAllowedAws(saved, now([]))).toBeNull();
    expect(stillAllowedAws(saved, now([{ profile: "audit", region: "eu-west-1" }]))).toBeNull();
    expect(stillAllowedAws(null, now([{ profile: "dev", region: "eu-west-1" }]))).toBeNull();
  });

  it("leaves tabs saved before tabs kept their profile's id as they were", () => {
    expect(stillAllowedAws(saved, undefined)).toBe(saved);
  });
});
