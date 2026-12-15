/**
 * Errors from the Rust commands (src-tauri/src/error.rs): a kind to branch on
 * and a message to show. `ipc.ts` turns every rejected command into an
 * `IpcError`; `String(e)` and `${e}` still give just the message.
 */
export type ErrorKind =
  | "no_folder"
  | "not_found"
  | "exists"
  | "outside_root"
  | "is_directory"
  | "invalid"
  | "sandbox"
  | "git"
  | "io"
  | "other";

const KINDS: ReadonlySet<string> = new Set<ErrorKind>([
  "no_folder",
  "not_found",
  "exists",
  "outside_root",
  "is_directory",
  "invalid",
  "sandbox",
  "git",
  "io",
  "other",
]);

export class IpcError extends Error {
  readonly kind: ErrorKind;

  constructor(kind: ErrorKind, message: string) {
    super(message);
    this.name = "IpcError";
    this.kind = kind;
  }

  override toString() {
    return this.message;
  }
}

const isKind = (k: unknown): k is ErrorKind => typeof k === "string" && KINDS.has(k);

/**
 * What a command rejected with, as an `IpcError`: the backend's `{ kind,
 * message }`, or a plain string (plugins' errors) as kind `other`. Anything
 * else is passed through.
 */
export function toIpcError(e: unknown): unknown {
  if (e instanceof IpcError) return e;
  if (typeof e === "string") return new IpcError("other", e);
  if (typeof e === "object" && e !== null && !(e instanceof Error)) {
    const { kind, message } = e as { kind?: unknown; message?: unknown };
    if (isKind(kind) && typeof message === "string") return new IpcError(kind, message);
  }
  return e;
}

/** The kind of a command's error, or null for anything else. */
export function errorKind(e: unknown): ErrorKind | null {
  if (e instanceof IpcError) return e.kind;
  if (typeof e === "object" && e !== null && "kind" in e && isKind(e.kind)) return e.kind;
  return null;
}
