import { describe, expect, it } from "vitest";
import { parseRules, shortHost } from "./sbx-rules";

// Trimmed from sbx v0.56.0's `sbx policy ls --json` with the Balanced policy.
const BALANCED = {
  rules: [
    {
      id: "default-ai-services",
      scope: "global",
      resource_type: "network",
      decision: "allow",
      resources: ["api.anthropic.com:443", "**.chatgpt.com:443"],
      status: "active",
      provenance: { created_via: "default" },
    },
    {
      id: "default-os-packages",
      scope: "global",
      resource_type: "network",
      decision: "allow",
      resources: ["archive.ubuntu.com:80"],
      status: "active",
      provenance: { created_via: "default" },
    },
    {
      id: "default-shiny-new-thing",
      scope: "global",
      resource_type: "network",
      decision: "allow",
      resources: ["x.example:443"],
      status: "inactive",
      provenance: { created_via: "default" },
    },
    {
      id: "f51f6079-93ff-4192-92c3-6d11ab2ae12a",
      scope: "global",
      resource_type: "network",
      decision: "deny",
      resources: ["ads.example.com"],
      status: "active",
      provenance: { created_via: "added" },
    },
    {
      id: "0e8b",
      scope: "global",
      resource_type: "network",
      decision: "allow",
      resources: ["192.168.1.10", "*.npmjs.org"],
      status: "active",
      provenance: { created_via: "added" },
    },
    // A sandbox's own rule: not one for all sandboxes.
    {
      id: "s1",
      scope: "sandbox",
      resource_type: "network",
      decision: "allow",
      resources: ["only.me"],
      provenance: { created_via: "added" },
    },
    {
      id: "default-fs-read-allow-all",
      scope: "global",
      resource_type: "filesystem:read",
      decision: "allow",
      resources: ["**"],
    },
    {
      id: "default-deny-all",
      scope: "global",
      resource_type: "network",
      decision: "deny",
      resources: ["**"],
      status: "active",
    },
  ],
};

describe("parseRules", () => {
  it("splits sbx's rules into the user's own, the built-in groups and the fallback", () => {
    expect(parseRules(JSON.stringify(BALANCED))).toEqual({
      own: [
        { host: "*.npmjs.org", allow: true, active: true },
        { host: "192.168.1.10", allow: true, active: true },
        { host: "ads.example.com", allow: false, active: true },
      ],
      groups: [
        {
          id: "default-ai-services",
          title: "AI services",
          allow: true,
          hosts: ["api.anthropic.com:443", "**.chatgpt.com:443"],
          active: true,
        },
        {
          id: "default-os-packages",
          title: "OS packages",
          allow: true,
          hosts: ["archive.ubuntu.com:80"],
          active: true,
        },
        {
          id: "default-shiny-new-thing",
          title: "Shiny new thing",
          allow: true,
          hosts: ["x.example:443"],
          active: false,
        },
      ],
      fallback: "deny",
    });
  });

  it("returns null for anything but sbx's JSON (an older sbx prints a table)", () => {
    expect(parseRules("SOURCE   CREATED VIA   APPLIES TO")).toBeNull();
    expect(parseRules("null")).toBeNull();
    expect(parseRules('{"rules": 3}')).toBeNull();
  });

  it("copes with missing fields and odd entries", () => {
    const odd = {
      rules: [
        null,
        { resource_type: "network", decision: "maybe" },
        { resource_type: "network", decision: "allow", resources: ["a.example", 7] },
      ],
    };
    expect(parseRules(JSON.stringify(odd))).toEqual({
      own: [{ host: "a.example", allow: true, active: true }],
      groups: [],
      fallback: null,
    });
    expect(parseRules('{"rules": []}')).toEqual({ own: [], groups: [], fallback: null });
  });
});

it("shortHost drops the usual :443 only", () => {
  expect(shortHost("**.github.com:443")).toBe("**.github.com");
  expect(shortHost("archive.ubuntu.com:80")).toBe("archive.ubuntu.com:80");
  expect(shortHost("192.168.1.10")).toBe("192.168.1.10");
});
