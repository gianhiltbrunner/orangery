/** Colour themes: the app's CSS tokens plus the terminal's colours. Pure data. */

export type ThemeVars = {
  bg: string;
  fg: string;
  muted: string;
  border: string;
  panel: string;
  hover: string;
  selected: string;
  "term-bg": string;
  link: string;
  "git-modified": string;
  "git-added": string;
  "git-deleted": string;
  "diff-added-bg": string;
  "diff-removed-bg": string;
};

export interface TerminalColors {
  background: string;
  foreground: string;
  cursor: string;
  selectionBackground: string;
}

export interface ThemeDef {
  id: string;
  label: string;
  /** Picks the dark syntax colours, scrollbars and form controls. */
  dark: boolean;
  vars: ThemeVars;
  terminal: TerminalColors;
}

const LIGHT: ThemeVars = {
  bg: "#ffffff",
  fg: "#1f2328",
  muted: "#656d76",
  border: "#d0d7de",
  panel: "#f6f8fa",
  hover: "rgba(0, 0, 0, 0.05)",
  selected: "rgba(9, 105, 218, 0.15)",
  "term-bg": "#ffffff",
  link: "#0969da",
  "git-modified": "#9a6700",
  "git-added": "#1a7f37",
  "git-deleted": "#cf222e",
  "diff-added-bg": "rgba(46, 160, 67, 0.15)",
  "diff-removed-bg": "rgba(248, 81, 73, 0.15)",
};

const DARK: ThemeVars = {
  bg: "#1e1e1e",
  fg: "#d4d4d4",
  muted: "#8b949e",
  border: "#333333",
  panel: "#252526",
  hover: "rgba(255, 255, 255, 0.05)",
  selected: "rgba(55, 148, 255, 0.25)",
  "term-bg": "#1e1e1e",
  link: "#4493f8",
  "git-modified": "#d29922",
  "git-added": "#3fb950",
  "git-deleted": "#f85149",
  "diff-added-bg": "rgba(46, 160, 67, 0.2)",
  "diff-removed-bg": "rgba(248, 81, 73, 0.2)",
};

/** A theme from a light or dark base, a few colours and its selection colour. */
function theme(
  id: string,
  label: string,
  dark: boolean,
  vars: Partial<ThemeVars> & Pick<ThemeVars, "bg" | "fg">,
  selection: string,
): ThemeDef {
  const all = { ...(dark ? DARK : LIGHT), "term-bg": vars.bg, ...vars };
  return {
    id,
    label,
    dark,
    vars: all,
    terminal: { background: all["term-bg"], foreground: all.fg, cursor: all.fg, selectionBackground: selection },
  };
}

export const THEMES: ThemeDef[] = [
  theme("light", "Light", false, LIGHT, "#add6ff"),
  theme(
    "paper",
    "Paper",
    false,
    {
      bg: "#f3efe6",
      fg: "#2f2b25",
      muted: "#776f62",
      border: "#dcd5c6",
      panel: "#e9e4d8",
      hover: "rgba(60, 45, 20, 0.06)",
      selected: "rgba(160, 110, 30, 0.18)",
      link: "#8a5a12",
    },
    "#e3d3ae",
  ),
  theme(
    "fog",
    "Fog",
    false,
    {
      bg: "#e6e9ed",
      fg: "#1f2933",
      muted: "#5f6b78",
      border: "#c9cfd6",
      panel: "#dce0e5",
      hover: "rgba(0, 20, 40, 0.06)",
      selected: "rgba(40, 100, 170, 0.18)",
      link: "#1d5fa8",
    },
    "#bcd0e6",
  ),
  theme(
    "solarized-light",
    "Solarized Light",
    false,
    {
      bg: "#fdf6e3",
      fg: "#4d6168",
      muted: "#839496",
      border: "#e4dcc4",
      panel: "#eee8d5",
      hover: "rgba(88, 110, 117, 0.08)",
      selected: "rgba(38, 139, 210, 0.18)",
      link: "#268bd2",
      "git-modified": "#b58900",
      "git-added": "#859900",
      "git-deleted": "#dc322f",
    },
    "#e6dfc8",
  ),
  theme("dark", "Dark", true, DARK, "#264f78"),
  theme(
    "midnight",
    "Midnight",
    true,
    {
      bg: "#0d1117",
      fg: "#c9d1d9",
      muted: "#7d8590",
      border: "#262c36",
      panel: "#151b23",
      selected: "rgba(56, 139, 253, 0.25)",
      link: "#58a6ff",
    },
    "#1f3a5f",
  ),
  theme(
    "nord",
    "Nord",
    true,
    {
      bg: "#2e3440",
      fg: "#d8dee9",
      muted: "#8891a3",
      border: "#434c5e",
      panel: "#3b4252",
      hover: "rgba(216, 222, 233, 0.06)",
      selected: "rgba(136, 192, 208, 0.22)",
      link: "#88c0d0",
      "git-modified": "#ebcb8b",
      "git-added": "#a3be8c",
      "git-deleted": "#bf616a",
    },
    "#4c566a",
  ),
  theme(
    "solarized-dark",
    "Solarized Dark",
    true,
    {
      bg: "#002b36",
      fg: "#93a1a1",
      muted: "#657b83",
      border: "#0e4250",
      panel: "#073642",
      hover: "rgba(147, 161, 161, 0.07)",
      selected: "rgba(38, 139, 210, 0.25)",
      link: "#268bd2",
      "git-modified": "#b58900",
      "git-added": "#859900",
      "git-deleted": "#dc322f",
    },
    "#0f4a5a",
  ),
  theme(
    "mocha",
    "Mocha",
    true,
    {
      bg: "#1e1e2e",
      fg: "#cdd6f4",
      muted: "#9399b2",
      border: "#313244",
      panel: "#181825",
      hover: "rgba(205, 214, 244, 0.06)",
      selected: "rgba(137, 180, 250, 0.22)",
      link: "#89b4fa",
      "git-modified": "#f9e2af",
      "git-added": "#a6e3a1",
      "git-deleted": "#f38ba8",
    },
    "#45475a",
  ),
];

export const THEME_IDS = THEMES.map((t) => t.id);

export const themeById = (id: string) => THEMES.find((t) => t.id === id);
