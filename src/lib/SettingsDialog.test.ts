// @vitest-environment happy-dom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, render, screen, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Settings, type SettingsData } from "./settings.svelte";
import SettingsDialog from "./SettingsDialog.svelte";
import { THEMES } from "./themes";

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
  document.documentElement.style.removeProperty("--ui-scale");
});

function setup(initial?: "general" | "sessions" | "appearance" | "shortcuts", configure: (s: Settings) => void = () => {}) {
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

  it("turns vim keys on", async () => {
    const { settings, saveButton, onclose } = setup("appearance");
    const box = screen.getByText("Vim keys").closest("label")!.querySelector<HTMLInputElement>("input")!;
    expect(box.checked).toBe(false);
    await fireEvent.click(box);
    await fireEvent.click(saveButton());
    await vi.waitFor(() => expect(onclose).toHaveBeenCalled());
    expect(saved[0].editorVim).toBe(true);
    expect(settings.editorVim).toBe(true);
  });

  it("lists every shortcut, vim keys included", async () => {
    setup("shortcuts");
    expect(screen.getByRole("heading", { name: "Shortcuts" })).toBeTruthy();
    const rows = [...document.querySelectorAll(".keys dt")].map((dt) => [
      dt.textContent!.trim(),
      dt.nextElementSibling!.textContent!.trim(),
    ]);
    const has = (keys: string, what: RegExp) =>
      expect(rows.some(([k, w]) => k === keys && what.test(w)), `${keys} ${what}`).toBe(true);
    has("Ctrl+Shift+O", /Open a folder/);
    has("Ctrl+Shift+N", /New file/);
    has("Ctrl+Shift+E", /Edit the shown file/);
    has("Ctrl+Shift+T", /New session/);
    has("Ctrl+Shift+L", /Send the selected lines/);
    has("Ctrl+Shift+,", /Settings/);
    has("Ctrl+S", /Save/);
    has(":q  ·  :q!", /Close the file/);
    has(":wq  ·  :x  ·  ZZ", /Save and close/);
    // New Window is a macOS menu item; elsewhere it's in the folder menu.
    expect(rows.some(([, w]) => /New window/.test(w))).toBe(false);
    expect(screen.getByText("Vim keys (when on, under Appearance)")).toBeTruthy();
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

  it("shows plain commands with an MCP toggle for known agents only", async () => {
    const { settings, saveButton, onclose } = setup("sessions");
    const commands = screen.getAllByLabelText<HTMLInputElement>("Command").map((i) => i.value);
    expect(commands).toEqual(["claude", "codex", "opencode", "pi", ""]);
    const resumes = screen.getAllByLabelText<HTMLInputElement>("Resume command").map((i) => i.value);
    expect(resumes).toEqual(["claude --resume", "codex resume --last || codex", "opencode --continue || opencode", "pi --continue || pi", ""]);
    const toggles = screen.getAllByLabelText<HTMLInputElement>(/^Connect .* to Pitwall's MCP server$/);
    expect(toggles.map((t) => t.getAttribute("aria-label"))).toEqual([
      "Connect Claude to Pitwall's MCP server",
      "Connect Codex to Pitwall's MCP server",
      "Connect opencode to Pitwall's MCP server",
      "Connect pi to Pitwall's MCP server",
    ]);
    expect(toggles.every((t) => t.checked)).toBe(true);
    // Custom profiles get no toggle, but the note explains how to connect them.
    await fireEvent.click(screen.getByRole("button", { name: "+ Add profile" }));
    expect(screen.getAllByLabelText(/^Connect .* to Pitwall's MCP server$/)).toHaveLength(4);
    expect(screen.getByText(/Pitwall runs the server itself, on 127\.0\.0\.1/)).toBeTruthy();
    expect(screen.getByText("$PITWALL_MCP_URL")).toBeTruthy();

    await fireEvent.click(screen.getAllByTitle("Remove")[5]);
    await fireEvent.click(toggles[1]);
    await fireEvent.click(saveButton());
    await vi.waitFor(() => expect(onclose).toHaveBeenCalled());
    expect(saved[0].profiles.map((p) => p.mcp)).toEqual([true, false, true, true, false]);
    expect(settings.profile("codex")!.mcp).toBe(false);
  });

  it("expands a profile to show the full commands a tab runs, live", async () => {
    setup("sessions");
    const expand = () => screen.getAllByTitle<HTMLButtonElement>("Show what a new tab runs");
    expect(screen.queryByLabelText("What a new Claude tab runs")).toBeNull();
    expect(expand()[0].getAttribute("aria-expanded")).toBe("false");
    await fireEvent.click(expand()[0]);
    expect(expand()[0].getAttribute("aria-expanded")).toBe("true");
    const runs = () =>
      [...screen.getByLabelText("What a new Claude tab runs").querySelectorAll("code")].map((c) => c.textContent);
    expect(runs()).toEqual([
      'claude --mcp-config "$PITWALL_MCP_CONFIG" --session-id "$PITWALL_TAB_ID"',
      'claude --mcp-config "$PITWALL_MCP_CONFIG" --resume "$PITWALL_TAB_ID" || claude --mcp-config "$PITWALL_MCP_CONFIG" --session-id "$PITWALL_TAB_ID"',
    ]);
    // Follows the toggle and the fields as they change.
    await fireEvent.click(screen.getByLabelText("Connect Claude to Pitwall's MCP server"));
    expect(runs()[0]).toBe('claude --session-id "$PITWALL_TAB_ID"');
    await fireEvent.input(screen.getAllByLabelText("Command")[0], { target: { value: "claude --model opus" } });
    expect(runs()[0]).toBe('claude --session-id "$PITWALL_TAB_ID" --model opus');
    // The shell: a plain shell, also when resumed. Others stay closed.
    await fireEvent.click(expand()[4]);
    const shell = screen.getByLabelText("What a new Shell tab runs");
    expect([...shell.querySelectorAll("code")].map((c) => c.textContent)).toEqual(["(plain shell)", "(plain shell)"]);
    expect(screen.queryByLabelText("What a new Codex tab runs")).toBeNull();
    await fireEvent.click(expand()[0]);
    expect(screen.queryByLabelText("What a new Claude tab runs")).toBeNull();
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

  describe("appearance", () => {
    const html = document.documentElement;
    const radio = (name: string) =>
      within(screen.getByRole("radiogroup", { name: "Theme" })).getByRole("radio", { name });
    const scale = () => screen.getByLabelText<HTMLSelectElement>("Interface text size");
    const bg = () => html.style.getPropertyValue("--bg");
    /**
     * Picks an option the way a user does. happy-dom neither selects on
     * `select.value = …` nor matches `:checked` on options, which Svelte's
     * `bind:value` reads, so answer that one query like a browser would.
     */
    const choose = async (value: string) => {
      const select = scale();
      const query = select.querySelector.bind(select);
      vi.spyOn(select, "querySelector").mockImplementation((q: string) =>
        q === ":checked" ? select.selectedOptions[0] : query(q),
      );
      [...select.options].find((o) => o.value === value)!.selected = true;
      await fireEvent.change(select);
    };

    it("offers System and every theme, with the current one checked", () => {
      setup("appearance", (s) => (s.theme = "nord"));
      const group = screen.getByRole("radiogroup", { name: "Theme" });
      const radios = [...group.querySelectorAll('[role="radio"]')];
      expect(radios.map((r) => r.textContent!.trim())).toEqual(["System", ...THEMES.map((t) => t.label)]);
      expect(radios.filter((r) => r.getAttribute("aria-checked") === "true").map((r) => r.textContent!.trim())).toEqual([
        "Nord",
      ]);
    });

    it("draws each theme's swatch in its own colours", () => {
      setup("appearance");
      for (const t of THEMES) {
        const swatch = radio(t.label).querySelector<HTMLElement>(".swatch")!;
        expect(swatch.style.background, t.id).toBe(t.vars.bg);
        const marks = [...swatch.querySelectorAll<HTMLElement>("i")].map((i) => i.style.background);
        expect(marks, t.id).toEqual([t.vars.fg, t.vars.link]);
      }
      const system = [...radio("System").querySelectorAll<HTMLElement>(".swatch span")].map((s) => s.style.background);
      expect(system).toEqual(["#ffffff", "#1e1e1e"]);
    });

    it("previews a theme's colours live and checks only it", async () => {
      setup("appearance");
      await fireEvent.click(radio("Nord"));
      expect(html.dataset.theme).toBe("nord");
      expect(html.dataset.scheme).toBe("dark");
      expect(bg()).toBe("#2e3440");
      await fireEvent.click(radio("Paper"));
      expect(bg()).toBe("#f3efe6");
      expect(html.dataset.scheme).toBe("light");
      expect(radio("Paper").getAttribute("aria-checked")).toBe("true");
      expect(radio("Nord").getAttribute("aria-checked")).toBe("false");
      expect(radio("Paper").classList.contains("on")).toBe(true);
    });

    it("Cancel restores the saved theme's colours", async () => {
      const { onclose } = setup("appearance", (s) => (s.theme = "solarized-light"));
      await fireEvent.click(radio("Midnight"));
      expect(bg()).toBe("#0d1117");
      await fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
      expect(html.dataset.theme).toBe("solarized-light");
      expect(bg()).toBe("#fdf6e3");
      expect(onclose).toHaveBeenCalledOnce();
      expect(saved).toEqual([]);
    });

    it("saves a chosen theme", async () => {
      const { settings, saveButton, onclose } = setup("appearance");
      await fireEvent.click(radio("Mocha"));
      await fireEvent.click(saveButton());
      await vi.waitFor(() => expect(onclose).toHaveBeenCalledOnce());
      expect(saved[0].theme).toBe("mocha");
      expect(settings.theme).toBe("mocha");
      expect(html.dataset.theme).toBe("mocha");
    });

    it("can go back to System", async () => {
      const { settings, saveButton, onclose } = setup("appearance", (s) => (s.theme = "fog"));
      await fireEvent.click(radio("System"));
      expect("theme" in html.dataset).toBe(false);
      await fireEvent.click(saveButton());
      await vi.waitFor(() => expect(onclose).toHaveBeenCalledOnce());
      expect(settings.theme).toBe("system");
    });

    it("offers interface text sizes from 80% to 150%, showing the current one", () => {
      setup("appearance", (s) => (s.uiScale = 120));
      const options = [...scale().options].map((o) => o.textContent);
      expect(options).toEqual(["80%", "90%", "100%", "110%", "120%", "130%", "140%", "150%"]);
      expect(scale().selectedOptions[0].textContent).toBe("120%");
    });

    it("previews the text size live and Cancel restores it", async () => {
      const { onclose } = setup("appearance", (s) => (s.uiScale = 110));
      expect(html.style.getPropertyValue("--ui-scale")).toBe("1.1");
      await choose("140");
      expect(html.style.getPropertyValue("--ui-scale")).toBe("1.4");
      await fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
      expect(html.style.getPropertyValue("--ui-scale")).toBe("1.1");
      expect(onclose).toHaveBeenCalledOnce();
    });

    it("Escape restores the text size too", async () => {
      setup("appearance");
      await choose("80");
      screen.getByRole("dialog", { hidden: true }).dispatchEvent(new Event("cancel", { cancelable: true }));
      expect(html.style.getPropertyValue("--ui-scale")).toBe("1");
    });

    it("saves the text size as a number, separate from the terminal size", async () => {
      const { settings, saveButton, onclose } = setup("appearance");
      await choose("130");
      await fireEvent.click(saveButton());
      await vi.waitFor(() => expect(onclose).toHaveBeenCalledOnce());
      expect(saved[0].uiScale).toBe(130);
      expect(saved[0].terminalFontSize).toBe(13);
      expect(settings.uiScale).toBe(130);
      expect(html.style.getPropertyValue("--ui-scale")).toBe("1.3");
    });
  });
});
