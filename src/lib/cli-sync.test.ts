import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { AGENT_KINDS } from "./agents";
import { MAX_AWS_PROFILES } from "./aws-profiles";
import { BUILTIN_PROFILES, FONT_SIZE, UI_SCALE } from "./settings.svelte";
import { THEME_IDS } from "./themes";

// `orangery settings set` checks values in Rust (src-tauri/src/cli.rs) with
// copies of the app's lists and limits. Keep them in step, or the CLI would
// accept values the app drops (or refuse ones it takes).

const cli = readFileSync(join(__dirname, "../../src-tauri/src/cli/settings.rs"), "utf8");
// The agent adapters' lists live in agents.rs (cli.rs uses them from there).
const agents = readFileSync(join(__dirname, "../../src-tauri/src/agents.rs"), "utf8");

/** The strings in `pub const NAME: &[&str] = &[...]` in cli.rs or agents.rs. */
function strings(name: string) {
  const re = new RegExp(`pub const ${name}: &\\[&str\\] =\\s*&\\[([^\\]]*)\\]`);
  const m = cli.match(re) ?? agents.match(re);
  if (!m) throw new Error(`${name} not found in cli.rs or agents.rs`);
  return [...m[1].matchAll(/"([^"]*)"/g)].map((s) => s[1]);
}

/** `pub const NAME: (i64, i64) = (min, max);` */
function range(name: string) {
  const m = cli.match(new RegExp(`pub const ${name}: \\(i64, i64\\) = \\((\\d+), (\\d+)\\)`));
  if (!m) throw new Error(`${name} not found in cli.rs`);
  return { min: Number(m[1]), max: Number(m[2]) };
}

describe("CLI copies of settings limits", () => {
  it("knows every theme", () => {
    expect(strings("THEMES")).toEqual(["system", ...THEME_IDS]);
  });

  it("knows every interface font", () => {
    // UiFont is a type; normalize() accepts exactly these.
    expect(strings("UI_FONTS")).toEqual(["geist", "system", "mono"]);
  });

  it("uses the same size limits", () => {
    expect(range("UI_SCALE")).toEqual(UI_SCALE);
    expect(range("FONT_SIZE")).toEqual(FONT_SIZE);
  });

  it("knows the built-in profile ids", () => {
    expect(strings("BUILTIN_PROFILES")).toEqual(BUILTIN_PROFILES.map((p) => p.id));
  });

  it("knows the agents a profile's `agent` field can name", () => {
    expect(strings("AGENTS")).toEqual([...AGENT_KINDS]);
  });

  it("allows as many AWS profiles per session profile", () => {
    const aws = readFileSync(join(__dirname, "../../src-tauri/src/aws/config.rs"), "utf8");
    expect(aws.match(/pub const MAX_PROFILES: usize = (\d+);/)?.[1]).toBe(String(MAX_AWS_PROFILES));
  });
});
