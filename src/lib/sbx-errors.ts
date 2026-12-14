/**
 * sbx's errors, explained: what to do instead of what went wrong. Unknown
 * errors pass through (without sbx's "error:" prefix).
 */
export function explainSbx(error: unknown): string {
  const raw = String(error).trim();
  if (/not signed in to Docker/i.test(raw)) {
    return "Docker Sandboxes isn't signed in on this computer account. Run `sbx login` once in a terminal tab (it opens Docker's sign-in in your browser), then try again.";
  }
  if (/network policy has not been initialized/i.test(raw)) {
    return "Docker Sandboxes has no network policy yet. Run `sbx policy init balanced` once in a terminal tab, then try again.";
  }
  if (/isn't installed/i.test(raw)) {
    return "Docker Sandboxes (sbx) isn't installed. See Settings > Sandbox for the install command.";
  }
  if (/daemon|sandboxd|connection refused|cannot connect/i.test(raw)) {
    return `Docker Sandboxes' background service isn't answering. Run \`sbx ls\` in a terminal tab to start it, then try again. (${raw.replace(/^error:\s*/i, "")})`;
  }
  return raw.replace(/^error:\s*/i, "");
}

/** Whether an sbx error means "sign in first" (the Sandbox settings show it up top). */
export const needsSignIn = (error: unknown) => /not signed in to Docker/i.test(String(error));
