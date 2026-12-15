// Sandbox providers: what runs an agent outside the host. Orangery doesn't
// ship any; it starts one the user installed. The Rust side routes by the
// same ids (`sandbox::Provider` in src-tauri/src/sandbox/mod.rs). The only
// provider so far is Docker Sandboxes (`sbx`).
import { SANDBOX_AGENTS } from "./agents";
import { explainSbx, needsSignIn as sbxNeedsSignIn } from "./sbx-errors";
import { parseRules } from "./sbx-rules";

export const PROVIDER_IDS = ["sbx"] as const;
export type ProviderId = (typeof PROVIDER_IDS)[number];
/** What profiles and saved tabs without a provider use. */
export const DEFAULT_PROVIDER: ProviderId = "sbx";

export interface SandboxProvider {
  id: ProviderId;
  /** For the UI: "Docker Sandboxes". */
  name: string;
  /** Agents it can run, by their sandbox names, plus `shell` for a plain shell. */
  agents: string[];
  /** Its error, explained: what to do instead of what went wrong. */
  explainError: (error: unknown) => string;
  /** Whether an error means "sign in first" (the settings show that step). */
  needsSignIn: (error: unknown) => boolean;
  /** Its global network rules (`sandbox_policy`'s answer), laid out; null if it can't be. */
  parseRules: typeof parseRules;
}

export const PROVIDERS: Record<ProviderId, SandboxProvider> = {
  sbx: {
    id: "sbx",
    name: "Docker Sandboxes",
    agents: [...SANDBOX_AGENTS, "shell"],
    explainError: explainSbx,
    needsSignIn: sbxNeedsSignIn,
    parseRules,
  },
};

export const isProvider = (id: unknown): id is ProviderId => PROVIDER_IDS.includes(id as ProviderId);

/** The provider `id` names; none (missing in older files) is the default one. Unknown ids: null. */
export function providerOf(id?: string | null): SandboxProvider | null {
  if (id === undefined || id === null || id === "") return PROVIDERS[DEFAULT_PROVIDER];
  return isProvider(id) ? PROVIDERS[id] : null;
}
