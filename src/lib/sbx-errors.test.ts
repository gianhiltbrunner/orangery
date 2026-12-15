import { describe, expect, it } from "vitest";
import { explainSbx, needsSignIn } from "./sbx-errors";

describe("explainSbx", () => {
  it("turns 'not signed in' into what to do", () => {
    const raw = "error: not signed in to Docker\n  try: sbx login";
    expect(explainSbx(raw)).toMatch(/isn't signed in.*Run `sbx login` once in a terminal tab/);
    expect(needsSignIn(raw)).toBe(true);
    expect(needsSignIn("error: something else")).toBe(false);
  });

  it("explains a missing network policy", () => {
    expect(explainSbx("error: global network policy has not been initialized\n  try: sbx policy init")).toMatch(
      /Run `sbx policy init balanced` once/,
    );
  });

  it("explains a missing sbx and an unreachable background service", () => {
    expect(explainSbx("Docker Sandboxes (sbx) isn't installed. See Settings > Sessions.")).toMatch(
      /isn't installed.*Settings > Sandbox/,
    );
    expect(explainSbx("error: cannot connect to sandboxd")).toMatch(
      /background service isn't answering.*cannot connect to sandboxd/,
    );
  });

  it("passes other errors through without sbx's prefix", () => {
    expect(explainSbx("error: sandbox 'x' already exists")).toBe("sandbox 'x' already exists");
    expect(explainSbx(new Error("boom"))).toBe("boom");
  });
});
