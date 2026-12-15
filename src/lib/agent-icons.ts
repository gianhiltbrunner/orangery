// Icons for session profiles, picked from the command a profile runs.
// Brand marks: Simple Icons 16.41.0 (CC0-1.0, simpleicons.org); the logos are
// trademarks of their owners and only identify the tool a tab runs. Agents
// without a mark there (Codex: OpenAI asked Simple Icons to remove its logos)
// and any third-party agent get the generic agent icon.

export type IconId = "claude" | "opencode" | "pi" | "gemini" | "agent" | "shell";

export interface Icon {
  title: string;
  path: string;
  /** Brand colour; omitted marks use the text colour (they're black on light). */
  color?: string;
}

export const ICONS: Record<IconId, Icon> = {
  claude: {
    title: "Claude Code",
    color: "#D97757",
    path: "M21 10.5h3v3h-3v3h-1.5v3H18v-3h-1.5v3H15v-3H9v3H7.5v-3H6v3H4.5v-3H3v-3H0v-3h3v-6h18Zm-15 0h1.5v-3H6Zm10.5 0H18v-3h-1.5z",
  },
  opencode: { title: "opencode", path: "M22 24H2V0h20zM17 4.8H7v14.4h10z" },
  pi: { title: "pi", path: "M0 0v24h6v-6h6v-6H6V6h6v6h6V0Zm18 12v12h6V12Z" },
  gemini: {
    title: "Gemini",
    color: "#8E75B2",
    path: "M11.04 19.32Q12 21.51 12 24q0-2.49.93-4.68.96-2.19 2.58-3.81t3.81-2.55Q21.51 12 24 12q-2.49 0-4.68-.93a12.3 12.3 0 0 1-3.81-2.58 12.3 12.3 0 0 1-2.58-3.81Q12 2.49 12 0q0 2.49-.96 4.68-.93 2.19-2.55 3.81a12.3 12.3 0 0 1-3.81 2.58Q2.49 12 0 12q2.49 0 4.68.96 2.19.93 3.81 2.55t2.55 3.81",
  },
  // A small robot face: any agent without its own mark.
  agent: {
    title: "Agent",
    path: "M11 1h2v4h-2zM5 6h14a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2Zm3.5 5a1.75 1.75 0 1 0 0 3.5 1.75 1.75 0 0 0 0-3.5Zm7 0a1.75 1.75 0 1 0 0 3.5 1.75 1.75 0 0 0 0-3.5ZM8 16.5v1.5h8v-1.5z",
  },
  // A shell prompt: ">_".
  shell: {
    title: "Shell",
    path: "M2.6 4.4 4 3l7.5 7.5L4 18l-1.4-1.4 6.1-6.1Zm9.4 13.1h9.5v2H12z",
  },
};

const BY_PROGRAM: Record<string, IconId> = {
  claude: "claude",
  opencode: "opencode",
  pi: "pi",
  gemini: "gemini",
};

/**
 * The program a command starts: the first word after any `VAR=value` (POSIX)
 * or `$env:VAR=…;` (PowerShell) prefix, without its folder, quotes or `.exe`.
 */
export function programOf(command: string): string {
  const words = command.trim().split(/\s+/).filter(Boolean);
  let i = 0;
  while (i < words.length && (/^[A-Za-z_][A-Za-z0-9_]*=/.test(words[i]) || /^\$env:/i.test(words[i]))) {
    // `VAR="a b" cmd` splits the quoted value; skip to the word that closes it.
    if (/="[^"]*$/.test(words[i])) while (i + 1 < words.length && !words[i].endsWith('"')) i++;
    i++;
  }
  const word = (words[i] ?? "").replace(/^["']|["']$/g, "");
  return word
    .split(/[\\/]/)
    .pop()!
    .replace(/\.exe$/i, "")
    .toLowerCase();
}

export function iconFor(profile: { command: string }): IconId {
  if (!profile.command.trim()) return "shell";
  return BY_PROGRAM[programOf(profile.command)] ?? "agent";
}
