import { describe, expect, it } from "vitest";
import { accessLines, accessShort, sandboxAccess } from "./sandbox-access";

const run = {
  provider: "sbx" as const,
  agent: "claude",
  args: [],
  resumeArgs: [],
  allow: ["registry.npmjs.org"],
  mounts: [
    { path: "/Users/me/shared/docs", write: false },
    { path: "/Users/me/cache", write: true },
  ],
};
const tab = (over: object = {}) => ({
  folder: "/Users/me/project",
  profile: { name: "Claude (sbx)", command: "claude", resume: "", sandbox: run },
  allowedHosts: ["registry.opentofu.org", "registry.npmjs.org"],
  ...over,
});

describe("sandboxAccess", () => {
  it("lists the session folder, the extra folders and the hosts, marking this tab's own", () => {
    const a = sandboxAccess(tab())!;
    expect(a.folders.map((f) => f.path)).toEqual(["/Users/me/project", "/Users/me/shared/docs", "/Users/me/cache"]);
    expect(a.hosts).toEqual([
      { host: "registry.npmjs.org", tab: false },
      { host: "registry.opentofu.org", tab: true },
    ]);
    expect(accessLines(a)).toEqual([
      "Folders: /Users/me/project (read and write), /Users/me/shared/docs (read-only), /Users/me/cache (read and write)",
      "Hosts: registry.npmjs.org, registry.opentofu.org (this tab)",
    ]);
    expect(accessShort(a)).toBe(
      "Docker Sandbox · + docs (ro), cache · registry.npmjs.org, registry.opentofu.org (tab)",
    );
  });

  it("lists the AWS profiles, the default marked when there are several", () => {
    const aws = {
      profiles: [
        { profile: "dev", region: "eu-west-1" },
        { profile: "prod", region: "us-east-1" },
      ],
      default: "prod",
    };
    const a = sandboxAccess(tab({ profile: { name: "x", command: "", resume: "", sandbox: { ...run, aws } } }))!;
    expect(a.aws).toEqual([
      { profile: "dev", region: "eu-west-1", default: false },
      { profile: "prod", region: "us-east-1", default: true },
    ]);
    expect(accessLines(a).at(-1)).toBe("AWS: dev (eu-west-1), prod (us-east-1, default)");
    expect(accessShort(a).endsWith(" · AWS dev, prod")).toBe(true);
    const one = { profiles: [aws.profiles[0]], default: "dev" };
    const b = sandboxAccess(tab({ profile: { name: "x", command: "", resume: "", sandbox: { ...run, aws: one } } }))!;
    expect(accessLines(b).at(-1)).toBe("AWS: dev (eu-west-1)");
  });

  it("keeps it short when there's nothing extra, and has nothing for host tabs", () => {
    const bare = sandboxAccess(
      tab({
        folder: null,
        allowedHosts: [],
        profile: { name: "x", command: "", resume: "", sandbox: { ...run, allow: [], mounts: [] } },
      }),
    )!;
    expect(accessShort(bare)).toBe("Docker Sandbox");
    expect(accessLines(bare)).toEqual(["Folders: ~ (read and write)", "Hosts: only sbx's global rules"]);
    expect(sandboxAccess(tab({ profile: { name: "x", command: "", resume: "" } }))).toBeNull();
    expect(
      sandboxAccess(tab({ profile: { name: "x", command: "", resume: "", sandbox: { ...run, error: "no" } } })),
    ).toBeNull();
  });
});
