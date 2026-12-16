import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { validAwsProfile, validAwsRegion } from "./aws-profiles";
import { validHost, validMountPath } from "./settings.svelte";

/**
 * The cases Rust checks too (sandbox::valid_host, aws::valid_profile,
 * aws::valid_region, sandbox::valid_mount), so both sides accept the same.
 */
type Cases = Record<"host" | "awsProfile" | "awsRegion" | "mountPath", { valid: string[]; invalid: string[] }>;
const cases: Cases = JSON.parse(readFileSync(new URL("./validator-cases.json", import.meta.url), "utf8"));

const validators: Record<keyof Cases, (v: string) => boolean> = {
  host: validHost,
  awsProfile: validAwsProfile,
  awsRegion: validAwsRegion,
  mountPath: validMountPath,
};

describe("validators shared with Rust", () => {
  for (const [name, check] of Object.entries(validators) as [keyof Cases, (v: string) => boolean][]) {
    describe(name, () => {
      it("has cases both ways", () => {
        expect(cases[name].valid.length).toBeGreaterThan(0);
        expect(cases[name].invalid.length).toBeGreaterThan(0);
      });
      it.each(cases[name].valid)("accepts %j", (v) => expect(check(v)).toBe(true));
      it.each(cases[name].invalid)("refuses %j", (v) => expect(check(v)).toBe(false));
    });
  }
});
