import { describe, expect, it } from "vitest";
import { errorKind, IpcError, toIpcError } from "./errors";

describe("IpcError", () => {
  it("reads as its message, so String(e) and `${e}` keep working", () => {
    const e = new IpcError("exists", "File exists (os error 17)");
    expect(String(e)).toBe("File exists (os error 17)");
    expect(`${e}`).toBe("File exists (os error 17)");
    expect(e.message).toBe("File exists (os error 17)");
    expect(e).toBeInstanceOf(Error);
    expect(e.kind).toBe("exists");
  });
});

describe("toIpcError", () => {
  it("turns the backend's { kind, message } into an IpcError", () => {
    const e = toIpcError({ kind: "outside_root", message: "path outside opened folder" });
    expect(e).toBeInstanceOf(IpcError);
    expect(errorKind(e)).toBe("outside_root");
    expect(String(e)).toBe("path outside opened folder");
  });

  it("makes plain strings kind other and passes anything else through", () => {
    const s = toIpcError("plugin failed");
    expect(errorKind(s)).toBe("other");
    expect(String(s)).toBe("plugin failed");
    const err = new Error("boom");
    expect(toIpcError(err)).toBe(err);
    expect(toIpcError({ kind: "nonsense", message: "x" })).toEqual({ kind: "nonsense", message: "x" });
    expect(toIpcError(null)).toBeNull();
  });
});

describe("errorKind", () => {
  it("is the kind of a command's error, else null", () => {
    expect(errorKind(new IpcError("not_found", "gone"))).toBe("not_found");
    expect(errorKind({ kind: "no_folder", message: "no folder open" })).toBe("no_folder");
    for (const other of ["exists", new Error("exists"), null, undefined, 42, { kind: "bogus" }]) {
      expect(errorKind(other)).toBeNull();
    }
  });
});
