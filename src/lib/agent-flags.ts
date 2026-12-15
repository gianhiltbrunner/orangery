// The options Orangery adds to each agent's launch command (see agents.ts).
// Kept free of imports: scripts/agent-compat.ts reads it too, to check every
// week that the latest agents still accept them.

export const ORANGERY_FLAGS = {
  claude: ["--settings", "--session-id", "--mcp-config"],
  codex: ["-c"],
  opencode: [],
  pi: ["-e"],
} as const satisfies Record<string, readonly string[]>;
