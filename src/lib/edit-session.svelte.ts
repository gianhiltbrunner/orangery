import type { TextFile, WriteResult } from "./ipc";

/** The version on disk that our edits would clobber, or that is gone. */
export type Conflict = { text: string; token: string } | "deleted";

type Write = (path: string, text: string, expected: string | null) => Promise<WriteResult>;

/**
 * Edits to one file in the preview: the buffer, the disk version it is based
 * on, and what happens when either side changes. The UI is in Preview.svelte.
 */
export class EditSession {
  readonly path: string;
  /** Text of the disk version the edits are based on, and its token. */
  base = $state("");
  token = "";
  text = $state("");
  dirty = $derived(this.text !== this.base);
  /** Bumped when the buffer is replaced from disk, so the editor reloads it. */
  generation = $state(0);
  conflict = $state<Conflict | null>(null);
  saving = $state(false);
  #saved: Promise<unknown> = Promise.resolve();

  constructor(path: string, file: Pick<TextFile, "text" | "token">) {
    this.path = path;
    this.base = this.text = file.text;
    this.token = file.token;
  }

  /** Takes the disk version, dropping any edits. */
  reset(file: { text: string; token: string }) {
    this.base = this.text = file.text;
    this.token = file.token;
    this.conflict = null;
    this.generation++;
  }

  /**
   * The watcher saw the file change. Without edits the buffer follows the
   * disk; with edits neither side is clobbered and a conflict is flagged.
   * Our own saves come back with our token and are ignored.
   */
  async diskChanged(file: { text: string; token: string } | "deleted") {
    await this.#saved;
    if (file === "deleted") {
      this.conflict = "deleted";
    } else if (file.token === this.token) {
      return;
    } else if (file.text === this.text) {
      // Same content (e.g. a formatter that changed nothing): adopt it.
      this.base = file.text;
      this.token = file.token;
      this.conflict = null;
    } else if (!this.dirty) {
      this.reset(file);
    } else {
      this.conflict = file;
    }
  }

  /** Drops our edits in favour of the conflicting disk version. */
  reload() {
    if (this.conflict && this.conflict !== "deleted") this.reset(this.conflict);
  }

  /**
   * Writes the buffer. Refuses if the disk changed since it was loaded, unless
   * `overwrite` (then only the conflicting version we have seen is replaced).
   * Returns false on a conflict; the caller reads the disk and reports it.
   */
  save(write: Write, overwrite = false): Promise<boolean> {
    const text = this.text;
    const expected = !overwrite
      ? this.token
      : this.conflict === "deleted"
        ? null
        : (this.conflict?.token ?? this.token);
    this.saving = true;
    const done = write(this.path, text, expected).then((r) => {
      if (r.status === "conflict") return false;
      this.base = text;
      this.token = r.token;
      this.conflict = null;
      return true;
    });
    this.#saved = done.catch(() => {});
    return done.finally(() => (this.saving = false));
  }
}
