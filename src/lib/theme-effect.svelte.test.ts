// @vitest-environment happy-dom
import { flushSync } from "svelte";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

// One import, no module reset: a fresh copy would bring its own Svelte
// runtime, and effects here couldn't see its state.
let appearance: typeof import("./theme.svelte").appearance;
beforeAll(async () => {
  vi.stubGlobal("matchMedia", () => ({ matches: false, addEventListener: () => {} }));
  appearance = (await import("./theme.svelte")).appearance;
});

afterEach(() => appearance.set("system"));

const load = async () => appearance;

// The settings dialog previews its draft with `$effect(() => appearance.set(draft.theme))`.
describe("appearance inside effects", () => {
  it("doesn't make an effect depend on the theme it sets", async () => {
    const appearance = await load();
    const draft = $state({ theme: "nord" });
    let runs = 0;
    const stop = $effect.root(() => {
      $effect(() => {
        runs++;
        appearance.set(draft.theme);
      });
    });
    flushSync();
    expect(runs).toBe(1);
    expect(appearance.theme).toBe("nord");

    // Cancel restores the saved theme: the effect must not put the draft back.
    appearance.set("light");
    flushSync();
    expect(runs).toBe(1);
    expect(appearance.theme).toBe("light");
    expect(document.documentElement.style.getPropertyValue("--bg")).toBe("#ffffff");

    draft.theme = "mocha";
    flushSync();
    expect(runs).toBe(2);
    expect(appearance.theme).toBe("mocha");
    stop();
  });

  it("lets other effects follow the theme in effect", async () => {
    const appearance = await load();
    const seen: string[] = [];
    const stop = $effect.root(() => {
      $effect(() => {
        seen.push(appearance.current.terminal.background);
      });
    });
    flushSync();
    appearance.set("nord");
    flushSync();
    appearance.set("nord");
    flushSync();
    appearance.set("midnight");
    flushSync();
    expect(seen).toEqual(["#ffffff", "#2e3440", "#0d1117"]);
    stop();
  });
});
