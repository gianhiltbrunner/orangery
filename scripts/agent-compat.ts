// Weekly check (.github/workflows/agent-compat.yml): the latest Claude Code,
// Codex and pi still list every option Orangery adds to their launch
// commands (src/lib/agent-flags.ts). If one is gone, Orangery's tabs for that
// agent would stop at "unknown option" until Orangery is updated.
//
//   node scripts/agent-compat.ts            (agents on PATH)
import { execFileSync } from "node:child_process";
import { ORANGERY_FLAGS } from "../src/lib/agent-flags.ts";

/** The options a help text declares: the comma-separated list each option line starts with. */
export function declaredOptions(help: string): Set<string> {
  const found = new Set<string>();
  for (const line of help.split("\n")) {
    const lead = /^\s*((?:-{1,2}[A-Za-z][\w-]*(?:,\s*)?)+)/.exec(line);
    for (const opt of lead?.[1].split(/,\s*/) ?? []) if (opt) found.add(opt.trim());
  }
  return found;
}

function help(program: string): string | null {
  try {
    return execFileSync(program, ["--help"], { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"], timeout: 60_000 });
  } catch (e) {
    const out = e as { stdout?: string; stderr?: string };
    // Some CLIs print help and exit non-zero.
    return out.stdout || out.stderr || null;
  }
}

function main() {
  let failed = false;
  for (const [agent, flags] of Object.entries(ORANGERY_FLAGS)) {
    if (flags.length === 0) {
      console.log(`${agent}: Orangery adds no options`);
      continue;
    }
    const text = help(agent);
    if (text === null) {
      console.log(`::error::${agent}: not installed or \`${agent} --help\` failed`);
      failed = true;
      continue;
    }
    const declared = declaredOptions(text);
    const missing = flags.filter((f) => !declared.has(f));
    if (missing.length) {
      console.log(`::error::${agent} no longer lists ${missing.join(", ")}: Orangery's launch command needs updating`);
      failed = true;
    } else {
      console.log(`${agent}: ok (${flags.join(", ")})`);
    }
  }
  process.exit(failed ? 1 : 0);
}

if (import.meta.url === `file://${process.argv[1]}`) main();
