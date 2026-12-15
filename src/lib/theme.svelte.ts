import { untrack } from "svelte";
import type { Theme, UiFont } from "./settings.svelte";
import { load, save } from "./storage";
import { themeById, type ThemeDef } from "./themes";

/** localStorage key of the last theme, applied before the first paint (main.ts). */
const CACHE_KEY = "theme";

/** The theme the last run used, so a non-system theme doesn't flash system colours. */
export function cachedTheme(): Theme {
  const id = load<unknown>(CACHE_KEY, "system");
  return typeof id === "string" && themeById(id) ? (id as Theme) : "system";
}

const media = matchMedia("(prefers-color-scheme: dark)");

/** Follows the OS scheme, overridden by the user's theme setting. */
class Appearance {
  osDark = $state(media.matches);
  theme = $state<Theme>("system");
  /** The theme in effect: System resolves to Light or Dark. */
  current: ThemeDef = $derived(themeById(this.theme === "system" ? (this.osDark ? "dark" : "light") : this.theme)!);
  dark = $derived(this.current.dark);

  constructor() {
    media.addEventListener("change", () => {
      this.osDark = media.matches;
      this.apply();
    });
    this.apply();
  }

  setFont(font: UiFont) {
    if (font === "geist") delete document.documentElement.dataset.font;
    else document.documentElement.dataset.font = font;
  }

  /** Scales interface text (not the terminal, which has its own size). */
  setScale(percent: number) {
    document.documentElement.style.setProperty("--ui-scale", String(percent / 100));
  }

  set(theme: Theme) {
    const id = themeById(theme) ? theme : "system";
    this.theme = id;
    save(CACHE_KEY, id === "system" ? null : id);
    if (id === "system") delete document.documentElement.dataset.theme;
    else document.documentElement.dataset.theme = id;
    this.apply();
  }

  /** Writes the theme's colours onto <html> as CSS variables. */
  private apply() {
    // Untracked, so an effect that calls set() doesn't depend on the theme it sets.
    const t = untrack(() => this.current);
    const html = document.documentElement;
    for (const [name, value] of Object.entries(t.vars)) html.style.setProperty(`--${name}`, value);
    html.style.colorScheme = t.dark ? "dark" : "light";
    html.dataset.scheme = t.dark ? "dark" : "light";
  }
}

export const appearance = new Appearance();
