// Desktop notifications and Dock/taskbar attention for sessions that need the
// user. The plugin loads on first use.
import { getCurrentWindow, UserAttentionType } from "@tauri-apps/api/window";

let permitted: Promise<boolean> | null = null;

async function canNotify() {
  permitted ??= import("@tauri-apps/plugin-notification").then(async (n) => {
    if (await n.isPermissionGranted()) return true;
    return (await n.requestPermission()) === "granted";
  });
  return permitted.catch(() => false);
}

export async function notifyUser(title: string, body: string) {
  getCurrentWindow()
    .requestUserAttention(UserAttentionType.Informational)
    .catch(() => {});
  if (!(await canNotify())) return;
  const n = await import("@tauri-apps/plugin-notification");
  n.sendNotification({ title, body });
}

export function setBadge(count: number) {
  getCurrentWindow()
    .setBadgeCount(count > 0 ? count : undefined)
    .catch(() => {});
}
