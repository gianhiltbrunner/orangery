// @vitest-environment happy-dom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, render, screen } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Settings, type SettingsData } from "./settings.svelte";
import SettingsDialog from "./SettingsDialog.svelte";

let saved: SettingsData[];
let failSave: string | null;

beforeEach(() => {
  saved = [];
  failSave = null;
  mockIPC((cmd, args) => {
    if (cmd !== "save_state") return;
    if (failSave) throw failSave;
    saved.push((args as { value: SettingsData }).value);
  });
});

afterEach(() => {
  clearMocks();
  delete document.documentElement.dataset.theme;
  delete document.documentElement.dataset.font;
});

function setup(initial?: "general" | "sessions" | "appearance", configure: (s: Settings) => void = () => {}) {
  const settings = new Settings();
  configure(settings);
  const onclose = vi.fn();
  const r = render(SettingsDialog, { settings, initial, onclose });
  const saveButton = () => screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
  const names = () => screen.getAllByLabelText<HTMLInputElement>("Profile name").map((i) => i.value);
  return { settings, onclose, saveButton, names, ...r };
}

describe("SettingsDialog", () => {
  it("opens modally at the requested section", () => {
    setup("sessions");
    expect(screen.getByRole("dialog", { hidden: true }).hasAttribute("open")).toBe(true);
    expect(screen.getByRole("heading", { name: "Session profiles" })).toBeTruthy();
  });

  it("defaults to General and switches sections", async () => {
    setup();
    expect(screen.getByRole("heading", { name: "General" })).toBeTruthy();
    await fireEvent.click(screen.getByRole("button", { name: "Appearance" }));
    expect(screen.getByRole("heading", { name: "Appearance" })).toBeTruthy();
  });

  it("previews theme and font live and restores them on Cancel", async () => {
    const { settings, onclose } = setup("appearance");
    const html = document.documentElement;
    await fireEvent.click(screen.getByRole("radio", { name: "Dark" }));
    await fireEvent.click(screen.getByRole("radio", { name: "JetBrains Mono" }));
    expect(html.dataset.theme).toBe("dark");
    expect(html.dataset.font).toBe("mono");
    expect(screen.getByRole("radio", { name: "Dark" }).getAttribute("aria-checked")).toBe("true");
    expect(settings.theme).toBe("system");
    await fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect("theme" in html.dataset).toBe(false);
    expect("font" in html.dataset).toBe(false);
    expect(onclose).toHaveBeenCalledOnce();
    expect(saved).toEqual([]);
  });

  it("treats Escape (the dialog's cancel event) as Cancel", async () => {
    const { onclose } = setup("appearance", (s) => (s.theme = "light"));
    await fireEvent.click(screen.getByRole("radio", { name: "Dark" }));
    const cancel = new Event("cancel", { cancelable: true });
    screen.getByRole("dialog", { hidden: true }).dispatchEvent(cancel);
    expect(cancel.defaultPrevented).toBe(true);
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(onclose).toHaveBeenCalledOnce();
  });

  it("applies edits only on Save", async () => {
    const { settings, onclose, saveButton } = setup("appearance");
    const size = screen.getByRole<HTMLInputElement>("spinbutton");
    await fireEvent.input(size, { target: { value: "16" } });
    await fireEvent.click(screen.getByRole("radio", { name: "Light" }));
    expect(settings.terminalFontSize).toBe(13);
    await fireEvent.click(saveButton());
    await vi.waitFor(() => expect(onclose).toHaveBeenCalledOnce());
    expect(saved).toHaveLength(1);
    expect(saved[0]).toMatchObject({ terminalFontSize: 16, theme: "light" });
    expect(settings.terminalFontSize).toBe(16);
    expect(settings.theme).toBe("light");
  });

  it("saves general toggles", async () => {
    const { settings, saveButton, onclose } = setup("general");
    await fireEvent.click(screen.getByLabelText("Reopen the last folder on launch"));
    await fireEvent.click(screen.getByLabelText("Notify me when a session I can't see needs me"));
    await fireEvent.click(saveButton());
    await vi.waitFor(() => expect(onclose).toHaveBeenCalled());
    expect(settings.reopenLastFolder).toBe(false);
    expect(settings.notifications).toBe(false);
  });

  it("shows save errors and stays open", async () => {
    failSave = "read-only file system";
    const { onclose, saveButton } = setup("general");
    await fireEvent.click(saveButton());
    await vi.waitFor(() => expect(screen.getByText("read-only file system")).toBeTruthy());
    expect(onclose).not.toHaveBeenCalled();
    expect(saveButton().disabled).toBe(false);
  });

  it("lists only enabled profiles as startup choices", () => {
    setup("general", (s) => {
      s.profiles[0].enabled = true; // Claude
      s.profiles[4].enabled = true; // Shell
      s.startup = "shell";
    });
    const select = screen.getByRole<HTMLSelectElement>("combobox");
    expect([...select.options].map((o) => o.textContent)).toEqual(["Nothing", "Claude", "Shell"]);
    expect(select.selectedOptions[0].textContent).toBe("Shell");
  });

  it("clears 'Open on start' when its profile is disabled", async () => {
    const { settings, saveButton, onclose } = setup("sessions", (s) => {
      s.profiles[0].enabled = true;
      s.startup = "claude";
    });
    await fireEvent.click(screen.getByLabelText("Enable Claude"));
    await fireEvent.click(saveButton());
    await vi.waitFor(() => expect(onclose).toHaveBeenCalled());
    expect(saved[0].startup).toBeNull();
    expect(settings.startup).toBeNull();
    expect(settings.profiles[0].enabled).toBe(false);
  });

  it("clears 'Open on start' when its profile is removed", async () => {
    const { settings, saveButton, names, onclose } = setup("sessions", (s) => {
      s.profiles[1].enabled = true;
      s.startup = "codex";
    });
    await fireEvent.click(screen.getAllByTitle("Remove")[1]);
    expect(names()).toEqual(["Claude", "opencode", "pi", "Shell"]);
    await fireEvent.click(saveButton());
    await vi.waitFor(() => expect(onclose).toHaveBeenCalled());
    expect(settings.startup).toBeNull();
    expect(settings.profiles.map((p) => p.id)).not.toContain("codex");
  });

  it("reorders profiles, keeping the ends fixed", async () => {
    const { names } = setup("sessions");
    const up = () => screen.getAllByTitle<HTMLButtonElement>("Move up");
    const down = () => screen.getAllByTitle<HTMLButtonElement>("Move down");
    expect(up()[0].disabled).toBe(true);
    expect(down().at(-1)!.disabled).toBe(true);
    await fireEvent.click(down()[0]);
    expect(names()).toEqual(["Codex", "Claude", "opencode", "pi", "Shell"]);
    await fireEvent.click(up()[4]);
    expect(names()).toEqual(["Codex", "Claude", "opencode", "Shell", "pi"]);
  });

  it("adds a profile, blocking Save until it has a name, and trims fields", async () => {
    const { settings, saveButton, names, onclose } = setup("sessions");
    await fireEvent.click(screen.getByRole("button", { name: "+ Add profile" }));
    expect(names()).toHaveLength(6);
    expect(saveButton().disabled).toBe(true);
    const name = screen.getAllByLabelText<HTMLInputElement>("Profile name")[5];
    await fireEvent.input(name, { target: { value: "   " } });
    expect(saveButton().disabled).toBe(true);
    await fireEvent.input(name, { target: { value: " Aider " } });
    await fireEvent.input(screen.getAllByLabelText("Command")[5], { target: { value: " aider  " } });
    await fireEvent.input(screen.getAllByLabelText("Resume command")[5], { target: { value: " aider --restore " } });
    expect(saveButton().disabled).toBe(false);
    await fireEvent.click(saveButton());
    await vi.waitFor(() => expect(onclose).toHaveBeenCalled());
    const added = settings.profiles[5];
    expect(added).toMatchObject({ name: "Aider", command: "aider", resume: "aider --restore", enabled: true });
    expect(added.id).toMatch(/^[a-z0-9]+$/);
  });
});
