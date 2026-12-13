/** A request to expand the tree down to `path` and scroll it into view. */
export class Reveal {
  path = $state<string | null>(null);
  tick = $state(0);

  show(path: string) {
    this.path = path;
    this.tick++;
  }
}

export const isInside = (path: string, dir: string) =>
  path.startsWith(dir.endsWith("/") || dir.endsWith("\\") ? dir : dir + (dir.includes("\\") ? "\\" : "/"));
