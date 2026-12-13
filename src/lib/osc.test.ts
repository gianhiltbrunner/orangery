import { describe, expect, it } from "vitest";
import { parseOsc777, parseOsc9, parseOsc99 } from "./osc";

describe("OSC 9", () => {
  it("reads notifications", () => {
    expect(parseOsc9("Claude needs your permission to use Bash")).toEqual({
      kind: "notify",
      message: "Claude needs your permission to use Bash",
    });
  });

  it("reads progress states", () => {
    expect(parseOsc9("4;3")).toEqual({ kind: "progress", busy: true, error: false });
    expect(parseOsc9("4;1;40")).toEqual({ kind: "progress", busy: true, error: false });
    expect(parseOsc9("4;0")).toEqual({ kind: "progress", busy: false, error: false });
    expect(parseOsc9("4;2;100")).toEqual({ kind: "progress", busy: false, error: true });
  });

  it("ignores other subcommands", () => {
    expect(parseOsc9("9;/Users/me/project")).toBeNull();
  });
});

describe("OSC 777", () => {
  it("joins title and body", () => {
    expect(parseOsc777("notify;Codex;Turn complete")).toEqual({ kind: "notify", message: "Codex: Turn complete" });
    expect(parseOsc777("notify;Done;")).toEqual({ kind: "notify", message: "Done" });
  });

  it("ignores non-notify commands", () => {
    expect(parseOsc777("preexec")).toBeNull();
  });
});

describe("OSC 99", () => {
  it("reads kitty notifications and skips control messages", () => {
    expect(parseOsc99("i=1:d=0;Build finished")).toEqual({ kind: "notify", message: "Build finished" });
    expect(parseOsc99("i=1:p=close;")).toBeNull();
    expect(parseOsc99("nothing")).toBeNull();
  });
});
