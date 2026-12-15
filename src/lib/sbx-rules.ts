// sbx's global network rules (`sbx policy ls --json`), laid out for the
// settings: the user's own rules, the Balanced policy's built-in groups, and
// what happens to everything else.

/** One host rule the user added (Orangery's Allow/Block, or `sbx policy` directly). */
export type OwnRule = { host: string; allow: boolean; active: boolean };
/** One of the policy's built-in groups, e.g. "Package managers". */
export type RuleGroup = { id: string; title: string; allow: boolean; hosts: string[]; active: boolean };
export type Rules = {
  own: OwnRule[];
  groups: RuleGroup[];
  /** What the policy does with hosts no rule names; null when it doesn't say. */
  fallback: "allow" | "deny" | null;
};

type Raw = {
  id?: unknown;
  scope?: unknown;
  resource_type?: unknown;
  decision?: unknown;
  resources?: unknown;
  status?: unknown;
  provenance?: { created_via?: unknown } | null;
};

const TITLES: Record<string, string> = {
  "default-ai-services": "AI services",
  "default-package-managers": "Package managers",
  "default-code-and-containers": "Code hosting and containers",
  "default-cloud-infrastructure": "Cloud infrastructure",
  "default-os-packages": "OS packages",
  "default-cert-validation": "Certificate checks",
};

/** `default-some-thing` → "Some thing", for groups a newer sbx adds. */
function title(id: string) {
  if (TITLES[id]) return TITLES[id];
  const words = id
    .replace(/^default-/, "")
    .replace(/[-_]+/g, " ")
    .trim();
  return words ? words[0].toUpperCase() + words.slice(1) : id;
}

/** `**.github.com:443` → `**.github.com` (443 is what agents use anyway). */
export const shortHost = (h: string) => h.replace(/:443$/, "");

/** sbx's JSON, laid out; null when it isn't JSON in that shape (an older sbx's table). */
export function parseRules(text: string): Rules | null {
  let data: unknown;
  try {
    data = JSON.parse(text);
  } catch {
    return null;
  }
  const list = (data as { rules?: unknown } | null)?.rules;
  if (!Array.isArray(list)) return null;
  const rules: Rules = { own: [], groups: [], fallback: null };
  for (const r of list as Raw[]) {
    if (r?.resource_type !== "network" || (r.scope !== undefined && r.scope !== "global")) continue;
    if (r.decision !== "allow" && r.decision !== "deny") continue;
    const allow = r.decision === "allow";
    const hosts = Array.isArray(r.resources) ? r.resources.filter((h): h is string => typeof h === "string") : [];
    const id = typeof r.id === "string" ? r.id : "";
    const active = r.status === undefined || r.status === "active";
    if (hosts.length === 1 && hosts[0] === "**") {
      if (active) rules.fallback = allow ? "allow" : "deny";
    } else if (r.provenance?.created_via === "default" || (!r.provenance && id.startsWith("default-"))) {
      rules.groups.push({ id, title: title(id), allow, hosts, active });
    } else {
      for (const host of hosts) rules.own.push({ host, allow, active });
    }
  }
  rules.own.sort((a, b) => a.host.localeCompare(b.host));
  return rules;
}
