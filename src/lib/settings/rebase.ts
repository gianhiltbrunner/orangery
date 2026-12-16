import type { Profile, SettingsData } from "../settings.svelte";

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

/**
 * Brings changes made outside the open Settings dialog (`orangery settings`,
 * `orangery profile`, a hand edit) into its draft: a field the user hasn't
 * touched since `base` (what the dialog started from) takes the new value
 * from `theirs`; one they edited keeps their edit. Profiles added outside are
 * appended, and ones removed outside go too unless the user edited them.
 * Without this, Save wrote the stale copy back over those changes.
 */
export function rebaseDraft(base: SettingsData, mine: SettingsData, theirs: SettingsData): SettingsData {
  const out = { ...mine } as Record<string, unknown>;
  for (const key of Object.keys(theirs) as (keyof SettingsData)[]) {
    if (key !== "profiles" && same(mine[key], base[key])) out[key] = theirs[key];
  }
  const byId = (list: Profile[], id: string) => list.find((p) => p.id === id);
  const profiles: Profile[] = [];
  for (const p of mine.profiles) {
    const was = byId(base.profiles, p.id);
    const now = byId(theirs.profiles, p.id);
    if (!was)
      profiles.push(p); // added in the dialog
    else if (!now) {
      if (!same(p, was)) profiles.push(p); // removed outside, but edited here
    } else {
      const merged = { ...p } as Record<string, unknown>;
      for (const key of new Set([...Object.keys(was), ...Object.keys(now)]) as Set<keyof Profile>) {
        if (same(p[key], was[key])) merged[key] = now[key];
      }
      profiles.push(merged as unknown as Profile);
    }
  }
  for (const p of theirs.profiles) {
    if (!byId(base.profiles, p.id) && !byId(mine.profiles, p.id)) profiles.push(p);
  }
  out.profiles = profiles;
  return out as unknown as SettingsData;
}
