import type { Theme, UiFont } from "./settings.svelte";

const media = matchMedia("(prefers-color-scheme: dark)");

/** Follows the OS scheme, overridden by the user's theme setting. */
class Appearance {
  osDark = $state(media.matches);
  theme = $state<Theme>("system");
  dark = $derived(this.theme === "system" ? this.osDark : this.theme === "dark");

  constructor() {
    media.addEventListener("change", () => (this.osDark = media.matches));
  }

  setFont(font: UiFont) {
    if (font === "geist") delete document.documentElement.dataset.font;
    else document.documentElement.dataset.font = font;
  }

  set(theme: Theme) {
    this.theme = theme;
    if (theme === "system") delete document.documentElement.dataset.theme;
    else document.documentElement.dataset.theme = theme;
  }
}

export const appearance = new Appearance();
