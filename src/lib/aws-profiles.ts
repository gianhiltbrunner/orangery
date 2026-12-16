/**
 * AWS for sandboxed agents: the host profiles a session profile lists, each
 * with its region, and the one used when the agent names none. Rust checks
 * the same (`aws::checked`, `aws::valid_profile`, `aws::valid_region`).
 */

/** A host AWS profile a sandbox may use, signed on this computer. */
export interface AwsProfile {
  profile: string;
  /** Its region; empty while the settings still need one. */
  region: string;
}

/** What a sandboxed tab gets: the complete profiles and the default's name. */
export interface AwsRun {
  profiles: AwsProfile[];
  default: string;
}

/** Most host profiles one session profile may list (Rust: `aws::MAX_PROFILES`). */
export const MAX_AWS_PROFILES = 8;

/** An AWS profile name Orangery passes to the aws CLI (same check as Rust). */
export const validAwsProfile = (p: string) => /^[A-Za-z0-9_.@+][A-Za-z0-9_.@+-]{0,127}$/.test(p);
/** An AWS region (`eu-central-2`). */
export const validAwsRegion = (r: string) => /^[a-z0-9-]{1,32}$/.test(r);

/**
 * A saved profile list, cleaned: valid names, each once, at most
 * `MAX_AWS_PROFILES`, regions valid or empty. Settings from before several
 * profiles (`awsProfile`, `awsRegion`) become a list of one.
 */
export function awsProfileList(raw: unknown, legacy?: { awsProfile?: unknown; awsRegion?: unknown }): AwsProfile[] {
  const entries: unknown[] = Array.isArray(raw)
    ? raw
    : legacy && typeof legacy.awsProfile === "string"
      ? [{ profile: legacy.awsProfile, region: legacy.awsRegion }]
      : [];
  const out: AwsProfile[] = [];
  for (const e of entries) {
    const { profile, region } = (e ?? {}) as Partial<Record<keyof AwsProfile, unknown>>;
    if (typeof profile !== "string" || !validAwsProfile(profile) || out.some((o) => o.profile === profile)) continue;
    out.push({ profile, region: typeof region === "string" && validAwsRegion(region) ? region : "" });
  }
  return out.slice(0, MAX_AWS_PROFILES);
}

/**
 * Which listed profile requests without `--profile` use: one named `default`
 * always (the sandbox has a single `[default]`), else `chosen` if listed, else
 * the first.
 */
export function awsDefaultOf(list: AwsProfile[], chosen: string): string {
  const named = (n: string) => list.some((p) => p.profile === n);
  return named("default") ? "default" : named(chosen) ? chosen : (list[0]?.profile ?? "");
}

/** A tab's AWS: the profiles with a region, or null if none has one. */
export function awsRun(list: AwsProfile[], chosen: string): AwsRun | null {
  const profiles = list.filter((p) => validAwsProfile(p.profile) && validAwsRegion(p.region)).map((p) => ({ ...p }));
  return profiles.length ? { profiles, default: awsDefaultOf(profiles, chosen) } : null;
}

/**
 * A saved tab's AWS, if well-formed: tabs saved before several profiles have
 * `{ profile, region }`, which becomes a list of one. `undefined` for anything
 * malformed (the tab's sandbox spec is then dropped), `null` for no AWS.
 */
export function savedAwsRun(v: unknown): AwsRun | null | undefined {
  if (v === undefined || v === null) return null;
  if (typeof v !== "object") return undefined;
  const r = v as { profile?: unknown; region?: unknown; profiles?: unknown; default?: unknown };
  const raw = Array.isArray(r.profiles)
    ? r.profiles
    : "profile" in r
      ? [{ profile: r.profile, region: r.region }]
      : null;
  if (!raw || raw.length === 0 || raw.length > MAX_AWS_PROFILES) return undefined;
  const ok = raw.every(
    (p: { profile?: unknown; region?: unknown }) =>
      !!p &&
      typeof p.profile === "string" &&
      validAwsProfile(p.profile) &&
      typeof p.region === "string" &&
      validAwsRegion(p.region),
  );
  const list = ok ? (raw as AwsProfile[]).map((p) => ({ profile: p.profile, region: p.region })) : [];
  if (!ok || new Set(list.map((p) => p.profile)).size !== list.length) return undefined;
  return { profiles: list, default: awsDefaultOf(list, typeof r.default === "string" ? r.default : "") };
}

/**
 * The AWS a tab may use when it starts. Its saved list (fixed when the tab
 * was made) is limited to the host profiles its profile still lists, with
 * their current regions: removing one in Settings revokes it for every tab at
 * its next start, restored tabs included. `profile`: the tab's profile now,
 * `null` if it was deleted (no AWS at all), `undefined` for tabs saved before
 * tabs kept their profile's id (they keep their saved list).
 */
export function stillAllowedAws(
  saved: AwsRun | null,
  profile: { awsProfiles: AwsProfile[]; awsDefault: string } | null | undefined,
): AwsRun | null {
  if (!saved || profile === undefined) return saved;
  if (profile === null) return null;
  const current = awsRun(profile.awsProfiles, profile.awsDefault);
  if (!current) return null;
  const kept = current.profiles.filter((p) => saved.profiles.some((s) => s.profile === p.profile));
  if (!kept.length) return null;
  const chosen = kept.some((p) => p.profile === current.default) ? current.default : saved.default;
  return { profiles: kept, default: awsDefaultOf(kept, chosen) };
}
