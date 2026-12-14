import { describe, expect, it } from "vitest";
import type { Session } from "./session-store.svelte";
import { orderWorktrees, worktreeLabel, worktreeSummary, type Worktree } from "./worktree-list";

const wt = (path: string, branch: string | null = path.slice(1), main = false): Worktree => ({ path, branch, main });

const session = (folder: string | null, status: Session["status"] = "idle", started = true) =>
  ({ folder, status, started }) as Session;

const LIST = [wt("/repo", "main", true), wt("/repo-a"), wt("/repo-b"), wt("/repo-c", null)];

describe("orderWorktrees", () => {
  it("keeps git's order when no worktree has sessions", () => {
    const out = orderWorktrees(LIST, [], "/repo");
    expect(out.map((w) => w.path)).toEqual(["/repo", "/repo-a", "/repo-b", "/repo-c"]);
    expect(out.every((w) => w.sessions === 0)).toBe(true);
  });

  it("puts worktrees with sessions first, each group in git's order", () => {
    const out = orderWorktrees(LIST, [session("/repo-c"), session("/repo-a"), session("/repo-a")], "/repo");
    expect(out.map((w) => w.path)).toEqual(["/repo-a", "/repo-c", "/repo", "/repo-b"]);
    expect(out.map((w) => w.sessions)).toEqual([2, 1, 0, 0]);
  });

  it("marks the open folder as current, wherever it sorts", () => {
    const out = orderWorktrees(LIST, [session("/repo-b")], "/repo-b");
    expect(out.filter((w) => w.current).map((w) => w.path)).toEqual(["/repo-b"]);
    expect(out[0].path).toBe("/repo-b");
    expect(orderWorktrees(LIST, [], null).some((w) => w.current)).toBe(false);
  });

  it("counts working and waiting sessions of started tabs only", () => {
    const out = orderWorktrees(
      LIST,
      [
        session("/repo-a", "busy"),
        session("/repo-a", "attention"),
        session("/repo-a", "attention"),
        session("/repo-a", "busy", false),
        session("/repo-a", "idle"),
      ],
      "/repo",
    );
    expect(out[0]).toMatchObject({ path: "/repo-a", sessions: 5, busy: 1, attention: 2 });
  });

  it("counts restored (not yet started) tabs as sessions", () => {
    const out = orderWorktrees(LIST, [session("/repo-b", "idle", false)], "/repo");
    expect(out[0]).toMatchObject({ path: "/repo-b", sessions: 1, busy: 0, attention: 0 });
  });

  it("ignores exited sessions and sessions in other folders, even nested ones", () => {
    const out = orderWorktrees(
      LIST,
      [session("/repo-a", "exited"), session("/elsewhere"), session(null), session("/repo-a/sub")],
      "/repo",
    );
    expect(out.every((w) => w.sessions === 0)).toBe(true);
    expect(out.map((w) => w.path)).toEqual(LIST.map((w) => w.path));
  });

  it("keeps the worktree fields", () => {
    const [main] = orderWorktrees(LIST, [], "/repo");
    expect(main).toMatchObject({ path: "/repo", branch: "main", main: true, current: true });
  });

  it("handles an empty list", () => {
    expect(orderWorktrees([], [session("/repo")], "/repo")).toEqual([]);
  });
});

describe("labels", () => {
  it("shows the branch, or detached", () => {
    expect(worktreeLabel(wt("/r", "feat/x"))).toBe("feat/x");
    expect(worktreeLabel(wt("/r", null))).toBe("detached");
  });

  it.each([
    [0, 0, 0, "no sessions"],
    [1, 0, 0, "1 session"],
    [3, 0, 0, "3 sessions"],
    [3, 2, 0, "3 sessions · 2 working"],
    [2, 0, 1, "2 sessions · 1 needs you"],
    [4, 1, 2, "4 sessions · 1 working · 2 need you"],
  ])("summarises %i sessions, %i working, %i waiting", (sessions, busy, attention, text) => {
    const entry = { ...wt("/r"), current: false, sessions, busy, attention };
    expect(worktreeSummary(entry)).toBe(text);
  });
});
