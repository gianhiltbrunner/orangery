// @vitest-environment happy-dom
import { clearMocks, mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const plugin = vi.hoisted(() => ({
  isPermissionGranted: vi.fn<() => Promise<boolean>>(),
  requestPermission: vi.fn<() => Promise<string>>(),
  sendNotification: vi.fn(),
}));
vi.mock("@tauri-apps/plugin-notification", () => plugin);

let calls: [string, unknown][];

beforeEach(() => {
  // notify.ts caches the permission answer per module instance.
  vi.resetModules();
  calls = [];
  mockWindows("main");
  mockIPC((cmd, args) => {
    calls.push([cmd, args]);
  });
  plugin.isPermissionGranted.mockReset();
  plugin.requestPermission.mockReset();
  plugin.sendNotification.mockReset();
});

afterEach(() => clearMocks());

const load = () => import("./notify");

describe("notifyUser", () => {
  it("sends when permission was already granted, asking only once", async () => {
    plugin.isPermissionGranted.mockResolvedValue(true);
    const { notifyUser } = await load();
    await notifyUser("Claude", "Finished");
    await notifyUser("Codex", "Needs you");
    expect(plugin.isPermissionGranted).toHaveBeenCalledOnce();
    expect(plugin.requestPermission).not.toHaveBeenCalled();
    expect(plugin.sendNotification.mock.calls).toEqual([
      [{ title: "Claude", body: "Finished" }],
      [{ title: "Codex", body: "Needs you" }],
    ]);
    expect(calls.filter(([c]) => c === "plugin:window|request_user_attention")).toHaveLength(2);
  });

  it("requests permission and sends when granted", async () => {
    plugin.isPermissionGranted.mockResolvedValue(false);
    plugin.requestPermission.mockResolvedValue("granted");
    const { notifyUser } = await load();
    await notifyUser("t", "b");
    expect(plugin.sendNotification).toHaveBeenCalledOnce();
  });

  it("only requests attention when permission is denied", async () => {
    plugin.isPermissionGranted.mockResolvedValue(false);
    plugin.requestPermission.mockResolvedValue("denied");
    const { notifyUser } = await load();
    await notifyUser("t", "b");
    expect(plugin.sendNotification).not.toHaveBeenCalled();
    expect(calls.map(([c]) => c)).toContain("plugin:window|request_user_attention");
  });

  it("treats a failing permission check as denied and ignores attention errors", async () => {
    plugin.isPermissionGranted.mockRejectedValue(new Error("no plugin"));
    mockIPC(() => {
      throw new Error("no window");
    });
    const { notifyUser } = await load();
    await expect(notifyUser("t", "b")).resolves.toBeUndefined();
    expect(plugin.sendNotification).not.toHaveBeenCalled();
  });
});

describe("setBadge", () => {
  it("shows a count and clears it at zero", async () => {
    const { setBadge } = await load();
    setBadge(3);
    setBadge(0);
    await vi.waitFor(() => expect(calls).toHaveLength(2));
    expect(calls).toEqual([
      ["plugin:window|set_badge_count", { label: "main", value: 3 }],
      ["plugin:window|set_badge_count", { label: "main", value: undefined }],
    ]);
  });

  it("swallows errors", async () => {
    mockIPC(() => Promise.reject(new Error("unsupported")));
    const { setBadge } = await load();
    expect(() => setBadge(1)).not.toThrow();
  });
});
