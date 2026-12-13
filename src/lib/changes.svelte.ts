import { dirname } from "./paths";

/** Latest batch of file-system changes from the watcher, shared via props. */
export class Changes {
  tick = $state(0);
  paths = new Set<string>();
  dirs = new Set<string>();

  apply(paths: string[]) {
    this.paths = new Set(paths);
    this.dirs = new Set(paths.map(dirname));
    this.tick++;
  }
}
