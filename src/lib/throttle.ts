/**
 * Leading + trailing throttle: the first call runs `fn` right away, calls
 * within the next `delay` ms are folded into one run when it ends, and so on
 * while they keep coming. `cancel` drops a pending run and makes the next
 * call leading again.
 */
export class Throttle {
  #timer: ReturnType<typeof setTimeout> | undefined;
  #pending = false;
  #fn: () => void;
  #delay: number;

  constructor(fn: () => void, delay: number) {
    this.#fn = fn;
    this.#delay = delay;
  }

  call() {
    if (this.#timer !== undefined) {
      this.#pending = true;
      return;
    }
    this.#fn();
    this.#arm();
  }

  cancel() {
    clearTimeout(this.#timer);
    this.#timer = undefined;
    this.#pending = false;
  }

  #arm() {
    this.#timer = setTimeout(() => {
      this.#timer = undefined;
      if (!this.#pending) return;
      this.#pending = false;
      this.#fn();
      this.#arm();
    }, this.#delay);
  }
}
