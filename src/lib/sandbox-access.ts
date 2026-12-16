import { basename } from "./paths";
import type { AwsRun } from "./aws-profiles";
import type { Session } from "./session-store.svelte";

/** What a sandboxed tab can reach beyond itself: its folders and the hosts it may contact. */
export interface SandboxAccess {
  /** The session's folder first, then the profile's extra folders. */
  folders: { path: string; write: boolean }[];
  /** The profile's allowed hosts, then those allowed for this tab alone. */
  hosts: { host: string; tab: boolean }[];
  /** The host AWS profiles it may use, signed on this computer; one is the default. */
  aws: { profile: string; region: string; default: boolean }[];
}

/** `aws`: what the tab may use now (see `stillAllowedAws`), if not its saved list. */
export function sandboxAccess(
  s: Pick<Session, "folder" | "profile" | "allowedHosts">,
  aws: AwsRun | null = s.profile.sandbox?.aws ?? null,
): SandboxAccess | null {
  const run = s.profile.sandbox;
  if (!run || run.error) return null;
  const own = run.allow ?? [];
  return {
    folders: [{ path: s.folder ?? "~", write: true }, ...(run.mounts ?? []).map((m) => ({ ...m }))],
    hosts: [
      ...own.map((host) => ({ host, tab: false })),
      ...s.allowedHosts.filter((h) => !own.includes(h)).map((host) => ({ host, tab: true })),
    ],
    aws: (aws?.profiles ?? []).map((p) => ({ ...p, default: p.profile === aws!.default })),
  };
}

/** For a tooltip: one line for folders, one for hosts, with full paths. */
export function accessLines(a: SandboxAccess): string[] {
  const folders = a.folders.map((f) => `${f.path} (${f.write ? "read and write" : "read-only"})`);
  const hosts = a.hosts.map((h) => (h.tab ? `${h.host} (this tab)` : h.host));
  const aws = a.aws.map((p) => `${p.profile} (${p.region}${p.default && a.aws.length > 1 ? ", default" : ""})`);
  return [
    `Folders: ${folders.join(", ")}`,
    `Hosts: ${hosts.length ? hosts.join(", ") : "only sbx's global rules"}`,
    ...(aws.length ? [`AWS: ${aws.join(", ")}`] : []),
  ];
}

/** For the label above the terminal: extra folders by name and the hosts, short. */
export function accessShort(a: SandboxAccess): string {
  const parts = ["Docker Sandbox"];
  const extra = a.folders.slice(1).map((f) => `${basename(f.path)}${f.write ? "" : " (ro)"}`);
  if (extra.length) parts.push(`+ ${extra.join(", ")}`);
  if (a.hosts.length) parts.push(a.hosts.map((h) => (h.tab ? `${h.host} (tab)` : h.host)).join(", "));
  if (a.aws.length) parts.push(`AWS ${a.aws.map((p) => p.profile).join(", ")}`);
  return parts.join(" · ");
}
