// @vitest-environment happy-dom
import { clearMocks, mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, render, screen, within } from "@testing-library/svelte";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Settings, type SettingsData } from "./settings.svelte";
import SettingsDialog from "./SettingsDialog.svelte";
import { THEMES } from "./themes";

let saved: SettingsData[];
let failSave: string | null;
let sbx: { sbx: string | null; sbxVersion: string | null };
let policyCalls: [string, unknown][];
let policyError: string | null;
let policyText: string;
// What `sbx policy ls --json` gives (trimmed): one rule of the user's, a built-in group, the fallback.
const RULES_JSON = JSON.stringify({
  rules: [
    {
      id: "default-ai-services",
      scope: "global",
      resource_type: "network",
      decision: "allow",
      resources: ["api.anthropic.com:443", "**.chatgpt.com:443"],
      status: "active",
      provenance: { created_via: "default" },
    },
    {
      id: "f51f",
      scope: "global",
      resource_type: "network",
      decision: "deny",
      resources: ["ads.example.com"],
      status: "active",
      provenance: { created_via: "added" },
    },
    {
      id: "default-deny-all",
      scope: "global",
      resource_type: "network",
      decision: "deny",
      resources: ["**"],
      status: "active",
    },
  ],
});
let claudeLogin: boolean;
let loginCalls: [string, unknown][];
let picked: string | null;
/** What `load_state` reads, as if `orangery profile …` had written the file. */
let onDisk: unknown;

beforeEach(() => {
  saved = [];
  failSave = null;
  sbx = { sbx: null, sbxVersion: null };
  policyCalls = [];
  policyError = null;
  policyText = RULES_JSON;
  claudeLogin = false;
  loginCalls = [];
  picked = null;
  onDisk = null;
  mockIPC((cmd, args) => {
    if (cmd === "load_state") return onDisk;
    if (cmd === "plugin:dialog|open") return picked;
    if (cmd === "agent_login_status") return claudeLogin;
    if (cmd === "agent_login_set" || cmd === "agent_login_remove") {
      loginCalls.push([cmd, args]);
      const token = (args as { token?: string }).token;
      if (cmd === "agent_login_set" && !token?.startsWith("sk-ant-"))
        throw "that isn't a token from `claude setup-token`";
      return;
    }
    if (cmd === "sandbox_status") return sbx;
    if (cmd === "aws_profiles") return ["bafu-agent-test", "DeveloperAccess-1"];
    if (cmd === "sandbox_policy") {
      if (policyError) throw policyError;
      return policyText;
    }
    if (cmd === "sandbox_policy_set" || cmd === "sandbox_policy_remove") {
      policyCalls.push([cmd, args]);
      return "ok";
    }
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

function setup(
  initial?: "general" | "sessions" | "sandbox" | "appearance" | "shortcuts",
  configure: (s: Settings) => void = () => {},
) {
  const settings = new Settings();
  configure(settings);
  const onclose = vi.fn();
  const r = render(SettingsDialog, { settings, initial, onclose });
  const saveButton = () => screen.getByRole<HTMLButtonElement>("button", { name: "Save" });
  /** Profile names in the list, in order. */
  const names = () => [...document.querySelectorAll(".plist .pname")].map((n) => n.textContent);
  /** Shows a profile's page by its name in the list. */
  const pick = async (name: string) =>
    fireEvent.click(
      [...document.querySelectorAll<HTMLElement>(".plist .pick")].find((b) => b.textContent!.includes(name))!,
    );
  const field = (label: string) => screen.getByLabelText<HTMLInputElement>(label);
  return { settings, onclose, saveButton, names, pick, field, ...r };
}

const runsIn = (name: string) =>
  within(screen.getByRole("radiogroup", { name: "Runs in" })).getByRole<HTMLButtonElement>("radio", { name });

describe("SettingsDialog", () => {
  it("opens modally at the requested section", () => {
    setup("sessions");
    expect(screen.getByRole("dialog", { hidden: true }).hasAttribute("open")).toBe(true);
    expect(screen.getByRole("heading", { name: /^Session profiles/ })).toBeTruthy();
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
      expect(
        rows.some(([k, w]) => k === keys && what.test(w)),
        `${keys} ${what}`,
      ).toBe(true);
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
    await fireEvent.click(screen.getByRole("checkbox", { name: /^Notify me when a session I can't see needs me/ }));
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

  it("lists profiles and shows one page at a time, the first by default", async () => {
    const { names, pick, field } = setup("sessions");
    expect(names()).toEqual(["Claude", "Codex", "opencode", "pi", "Shell"]);
    expect(screen.getAllByLabelText("Profile name")).toHaveLength(1);
    expect([field("Profile name").value, field("Command").value, field("Resume command").value]).toEqual([
      "Claude",
      "claude",
      "claude --resume",
    ]);
    await pick("Codex");
    expect([field("Command").value, field("Resume command").value]).toEqual(["codex", "codex resume --last || codex"]);
    await pick("Shell");
    expect(field("Command").value).toBe("");
    expect(document.querySelector(".plist li.on .pname")!.textContent).toBe("Shell");
  });

  it("offers the MCP toggle for known agents only, and saves it", async () => {
    const { settings, saveButton, onclose, pick } = setup("sessions");
    for (const name of ["Claude", "Codex", "opencode", "pi"]) {
      await pick(name);
      expect(screen.getByLabelText<HTMLInputElement>(`Connect ${name} to Orangery's MCP server`).checked).toBe(true);
    }
    await pick("Shell");
    expect(screen.queryByLabelText(/^Connect .* to Orangery's MCP server$/)).toBeNull();
    expect(screen.queryByLabelText("About MCP for this agent")).toBeNull();
    await pick("Codex");
    await fireEvent.click(screen.getByLabelText("Connect Codex to Orangery's MCP server"));
    await fireEvent.click(saveButton());
    await vi.waitFor(() => expect(onclose).toHaveBeenCalled());
    expect(saved[0].profiles.map((p) => p.mcp)).toEqual([true, false, true, true, false]);
    expect(settings.profile("codex")!.mcp).toBe(false);
  });

  it("shows what a new tab runs, live", async () => {
    const { pick, field } = setup("sessions");
    const runs = (name: string) =>
      [...screen.getByLabelText(`What a new ${name} tab runs`).querySelectorAll("code")].map((c) => c.textContent);
    expect(runs("Claude")).toEqual([
      'claude --mcp-config "$ORANGERY_MCP_CONFIG" --settings "$ORANGERY_CLAUDE_SETTINGS" --session-id "$ORANGERY_TAB_ID"',
      'claude --mcp-config "$ORANGERY_MCP_CONFIG" --settings "$ORANGERY_CLAUDE_SETTINGS" --resume "$ORANGERY_CLAUDE_SESSION" || claude --mcp-config "$ORANGERY_MCP_CONFIG" --settings "$ORANGERY_CLAUDE_SETTINGS" --session-id "$ORANGERY_TAB_ID"',
    ]);
    await fireEvent.click(screen.getByLabelText("Connect Claude to Orangery's MCP server"));
    expect(runs("Claude")[0]).toBe('claude --settings "$ORANGERY_CLAUDE_SETTINGS" --session-id "$ORANGERY_TAB_ID"');
    await fireEvent.input(field("Command"), { target: { value: "claude --model opus" } });
    expect(runs("Claude")[0]).toBe(
      'claude --settings "$ORANGERY_CLAUDE_SETTINGS" --session-id "$ORANGERY_TAB_ID" --model opus',
    );
    await pick("Shell");
    expect(runs("Shell")).toEqual(["(plain shell)", "(plain shell)"]);
  });

  describe("sandbox per profile", () => {
    it("runs a profile in a Docker Sandbox with Orangery along, showing the sbx command", async () => {
      const { pick } = setup("sessions");
      await pick("Codex");
      expect(runsIn("This computer").getAttribute("aria-checked")).toBe("true");
      await fireEvent.click(runsIn("Docker Sandbox"));
      expect(runsIn("Docker Sandbox").getAttribute("aria-checked")).toBe("true");
      const codes = () =>
        [...screen.getByLabelText("What a new Codex tab runs").querySelectorAll("code")].map((c) => c.textContent);
      expect(codes()).toEqual([
        "sbx run --name orangery-<tab id> codex <folder> <Orangery's files>:ro -- <Orangery's MCP config>",
        "sbx run --name orangery-<tab id> codex <folder> <Orangery's files>:ro -- <Orangery's MCP config> resume --last",
      ]);
      expect(screen.getByText(/Orangery comes along/)).toBeTruthy();
      // The agent's own MCP connection can be turned off; Orangery's files stay.
      await fireEvent.click(screen.getByLabelText("Connect Codex to Orangery's MCP server"));
      expect(codes()[0]).toBe("sbx run --name orangery-<tab id> codex <folder> <Orangery's files>:ro");
      expect(document.querySelector(".plist li.on .boxed")).toBeTruthy();
    });

    it("brings nothing of Orangery into the sandbox while its MCP server is off", async () => {
      const { pick } = setup("sessions", (s) => (s.mcpServer = false));
      await pick("Claude");
      await fireEvent.click(runsIn("Docker Sandbox"));
      expect(screen.getByText("Orangery's MCP server is off (General)")).toBeTruthy();
      expect(screen.getByText("needs Orangery's MCP server")).toBeTruthy();
      const codes = [...screen.getByLabelText("What a new Claude tab runs").querySelectorAll("code")].map(
        (c) => c.textContent,
      );
      expect(codes[0]).toBe("sbx run --name orangery-<tab id> claude <folder>");
      expect(screen.getByLabelText<HTMLInputElement>("Connect Claude to Orangery's MCP server").disabled).toBe(true);
    });

    it("explains what can't run in a sandbox", async () => {
      const { pick } = setup("sessions");
      await pick("pi");
      await fireEvent.click(runsIn("Docker Sandbox"));
      expect(screen.getByLabelText("What a new pi tab runs").textContent).toMatch(
        /can run claude, codex, opencode or a plain shell, not pi/,
      );
    });

    it("adds and removes the agent's own allowed and blocked hosts, refusing bad ones", async () => {
      const { pick, saveButton, settings, onclose } = setup("sessions");
      await pick("Claude");
      await fireEvent.click(runsIn("Docker Sandbox"));
      const add = async (label: string, host: string) => {
        const input = screen.getByLabelText<HTMLInputElement>(label);
        input.value = host;
        await fireEvent.keyDown(input, { key: "Enter" });
      };
      await add("Allowed hosts", "registry.npmjs.org");
      await add("Allowed hosts", "192.168.1.10:1234");
      await add("Allowed hosts", "registry.npmjs.org"); // no duplicates
      await add("Blocked hosts", "*.example.com");
      await add("Blocked hosts", "--evil");
      expect(screen.getByText("Not a host name or address: --evil")).toBeTruthy();
      await fireEvent.click(screen.getByTitle("Remove 192.168.1.10:1234"));
      await fireEvent.click(saveButton());
      await vi.waitFor(() => expect(onclose).toHaveBeenCalled());
      expect(settings.profile("claude")).toMatchObject({
        sandbox: "sbx",
        sandboxAllow: ["registry.npmjs.org"],
        sandboxDeny: ["*.example.com"],
      });
    });

    it("signs AWS for the sandbox as chosen host profiles, one the default", async () => {
      const { pick, saveButton, settings, onclose } = setup("sessions");
      await pick("Claude");
      await fireEvent.click(runsIn("Docker Sandbox"));
      const add = await vi.waitFor(() => {
        const b = screen.getByRole<HTMLButtonElement>("button", { name: "Add AWS profile" });
        expect(b.disabled).toBe(false);
        return b;
      });
      expect(screen.queryByText(/widens what the sandboxed agent can do/)).toBeNull();
      await fireEvent.click(add);
      const first = screen.getByLabelText<HTMLSelectElement>("AWS profile 1");
      expect(first.value).toBe("bafu-agent-test");
      expect(screen.getByText("Set a region for bafu-agent-test.")).toBeTruthy();
      expect(screen.getByText(/widens what the sandboxed agent can do in AWS/)).toBeTruthy();
      // Credentials open for the missing region, and stay open once it's typed.
      const creds = document.querySelector<HTMLDetailsElement>("details.creds")!;
      await vi.waitFor(() => expect(creds.open).toBe(true));
      await fireEvent.input(screen.getByLabelText("Region for bafu-agent-test"), { target: { value: "e" } });
      await fireEvent.input(screen.getByLabelText("Region for bafu-agent-test"), { target: { value: "eu-central-2" } });
      expect(creds.open).toBe(true);
      expect(creds.querySelector("summary")!.textContent).toContain("1 AWS profile");
      // The second row takes the next free host profile and the region so far; then none is left.
      await fireEvent.click(add);
      expect(screen.getByLabelText<HTMLSelectElement>("AWS profile 2").value).toBe("DeveloperAccess-1");
      expect(screen.getByLabelText<HTMLInputElement>("Region for DeveloperAccess-1").value).toBe("eu-central-2");
      expect(add.disabled).toBe(true);
      expect(screen.getByLabelText<HTMLInputElement>("Default: bafu-agent-test").checked).toBe(true);
      await fireEvent.input(screen.getByLabelText("Region for DeveloperAccess-1"), { target: { value: "us-east-1" } });
      await fireEvent.click(screen.getByLabelText("Default: DeveloperAccess-1"));
      expect(screen.getByLabelText("What a new Claude tab runs").textContent).toContain(
        "bafu-agent-test (eu-central-2), DeveloperAccess-1 (us-east-1, default)",
      );
      await fireEvent.click(saveButton());
      await vi.waitFor(() => expect(onclose).toHaveBeenCalled());
      expect(settings.profile("claude")).toMatchObject({
        awsProfiles: [
          { profile: "bafu-agent-test", region: "eu-central-2" },
          { profile: "DeveloperAccess-1", region: "us-east-1" },
        ],
        awsDefault: "DeveloperAccess-1",
      });
    });

    it("removes AWS profiles; removing the default makes the first one it", async () => {
      const { pick, saveButton, settings, onclose } = setup("sessions", (s) => {
        const c = s.profiles.find((p) => p.id === "claude")!;
        c.sandbox = "sbx";
        c.awsProfiles = [
          { profile: "bafu-agent-test", region: "eu-central-2" },
          { profile: "DeveloperAccess-1", region: "us-east-1" },
        ];
        c.awsDefault = "DeveloperAccess-1";
      });
      await pick("Claude");
      await fireEvent.click(screen.getByTitle("Remove DeveloperAccess-1"));
      expect(screen.queryByLabelText("AWS profile 2")).toBeNull();
      expect(screen.getByLabelText<HTMLInputElement>("Default: bafu-agent-test").checked).toBe(true);
      await fireEvent.click(saveButton());
      await vi.waitFor(() => expect(onclose).toHaveBeenCalled());
      expect(settings.profile("claude")).toMatchObject({
        awsProfiles: [{ profile: "bafu-agent-test", region: "eu-central-2" }],
        awsDefault: "",
      });
    });

    it("keeps AWS off while Orangery's MCP server is", async () => {
      const { pick } = setup("sessions", (s) => {
        s.mcpServer = false;
        const c = s.profiles.find((p) => p.id === "claude")!;
        c.sandbox = "sbx";
        c.awsProfiles = [{ profile: "bafu-agent-test", region: "eu-central-2" }];
      });
      await pick("Claude");
      expect(screen.getByRole<HTMLButtonElement>("button", { name: "Add AWS profile" }).disabled).toBe(true);
      expect(screen.getByLabelText<HTMLSelectElement>("AWS profile 1").disabled).toBe(true);
      expect(screen.getByText("needs Orangery's MCP server")).toBeTruthy();
      expect(screen.getByLabelText("What a new Claude tab runs").textContent).not.toContain("signed on this computer");
    });

    it("forces agents into the sandbox when required, but not plain shells", async () => {
      const { pick } = setup("sessions", (s) => (s.requireSandbox = true));
      await pick("Codex");
      expect(runsIn("This computer").disabled).toBe(true);
      expect(runsIn("Docker Sandbox").getAttribute("aria-checked")).toBe("true");
      await pick("Shell");
      expect(runsIn("This computer").disabled).toBe(false);
      expect(runsIn("This computer").getAttribute("aria-checked")).toBe("true");
    });
  });

  describe("sandbox permissions per profile", () => {
    it("adds folders read-only, can allow writing, and shows them in the sbx command", async () => {
      const { pick, saveButton, settings, onclose } = setup("sessions");
      await pick("Claude");
      await fireEvent.click(runsIn("Docker Sandbox"));
      picked = "/Users/me/docs";
      await fireEvent.click(screen.getByRole("button", { name: "Add folder…" }));
      await vi.waitFor(() => expect(screen.getByText("/Users/me/docs")).toBeTruthy());
      picked = "/Users/me/out";
      await fireEvent.click(screen.getByRole("button", { name: "Add folder…" }));
      await vi.waitFor(() => expect(screen.getByText("/Users/me/out")).toBeTruthy());
      const access = within(screen.getByRole("radiogroup", { name: "Access to /Users/me/out" }));
      await fireEvent.click(access.getByRole("radio", { name: "Read and write" }));
      // Same folder twice, or one sbx can't take: not added.
      picked = "/Users/me/docs";
      await fireEvent.click(screen.getByRole("button", { name: "Add folder…" }));
      picked = "/Users/me/a,b";
      await fireEvent.click(screen.getByRole("button", { name: "Add folder…" }));
      await vi.waitFor(() => expect(screen.getByText(/can't take this path: \/Users\/me\/a,b/)).toBeTruthy());
      expect(screen.getByLabelText("What a new Claude tab runs").textContent).toContain(
        "<folder> /Users/me/docs:ro /Users/me/out",
      );
      await fireEvent.click(screen.getByTitle("Remove /Users/me/docs"));
      await fireEvent.click(saveButton());
      await vi.waitFor(() => expect(onclose).toHaveBeenCalled());
      expect(settings.profile("claude")!.sandboxMounts).toEqual([{ path: "/Users/me/out", write: true }]);
    });

    it("points a sandboxed Claude at the stored login", async () => {
      const { pick } = setup("sessions");
      await pick("Claude");
      await fireEvent.click(runsIn("Docker Sandbox"));
      await vi.waitFor(() => expect(screen.getByText("Set up under Sandbox")).toBeTruthy());
      await fireEvent.click(screen.getByText("Set up under Sandbox"));
      expect(screen.getByRole("heading", { name: /^Sandbox/ })).toBeTruthy();
    });
  });

  describe("sandbox section", () => {
    const steps = () =>
      [...screen.getByRole("list", { name: "Setup steps" }).querySelectorAll("li")].map(
        (li) =>
          `${li.classList.contains("done") ? "done" : li.classList.contains("current") ? "now" : "todo"}: ${li.querySelector("strong")!.textContent}`,
      );

    it("shows only the setup steps while sbx is missing, and never installs it", async () => {
      setup("sandbox");
      await vi.waitFor(() =>
        expect(steps()).toEqual([
          "now: Install sbx",
          "todo: Sign in to Docker",
          "todo: Choose the Balanced network policy",
        ]),
      );
      expect(screen.getByText("brew trust docker/tap && brew install docker/tap/sbx")).toBeTruthy();
      expect(screen.queryByLabelText("Current network rules")).toBeNull();
      expect(screen.queryByText("Agents must run in a sandbox")).toBeNull();
    });

    it("walks through signing in and the network policy, then checks again", async () => {
      sbx = { sbx: "/opt/homebrew/bin/sbx", sbxVersion: "sbx version v0.56.0 2b95432640d3 (build 48145090917.1)" };
      policyError = "error: not signed in to Docker\n  try: sbx login";
      setup("sandbox");
      await vi.waitFor(() =>
        expect(steps()).toEqual([
          "done: Install sbx",
          "now: Sign in to Docker",
          "todo: Choose the Balanced network policy",
        ]),
      );
      expect(screen.getByText(/v0\.56\.0, \/opt\/homebrew\/bin\/sbx/)).toBeTruthy();
      expect(screen.getByText("sbx login")).toBeTruthy();
      expect(screen.queryByText(/try: sbx login/)).toBeNull();
      policyError =
        "error: global network policy has not been initialized\n  try: sbx policy init <allow-all|balanced|deny-all>";
      await fireEvent.click(screen.getByRole("button", { name: "Check again" }));
      await vi.waitFor(() =>
        expect(steps()).toEqual([
          "done: Install sbx",
          "done: Sign in to Docker",
          "now: Choose the Balanced network policy",
        ]),
      );
      expect(screen.getByText("sbx policy init balanced")).toBeTruthy();
      policyError = null;
      await fireEvent.click(screen.getByRole("button", { name: "Check again" }));
      await vi.waitFor(() => expect(screen.getByRole("list", { name: "Your network rules" })).toBeTruthy());
      expect(screen.queryByRole("list", { name: "Setup steps" })).toBeNull();
    });

    it("keeps a way to turn off 'agents must run in a sandbox' during setup", async () => {
      // Turned on earlier (or through the CLI), and sbx isn't there.
      const { saveButton, onclose } = setup("sandbox", (s) => (s.requireSandbox = true));
      await vi.waitFor(() => expect(screen.getByText(/agent tabs won't start until the setup is done/)).toBeTruthy());
      const box = screen.getByText("Agents must run in a sandbox").closest("label")!.querySelector("input")!;
      await fireEvent.click(box);
      await fireEvent.click(saveButton());
      await vi.waitFor(() => expect(onclose).toHaveBeenCalled());
      expect(saved[0]).toMatchObject({ requireSandbox: false });
    });

    it("stores Claude's subscription login right away, and removes it", async () => {
      sbx = { sbx: "/opt/homebrew/bin/sbx", sbxVersion: "sbx v0.56.0" };
      setup("sandbox");
      const token = await vi.waitFor(() => screen.getByLabelText<HTMLInputElement>("Claude token"));
      expect(token.type).toBe("password");
      await fireEvent.input(token, { target: { value: "oops" } });
      await fireEvent.click(screen.getByRole("button", { name: "Store" }));
      await vi.waitFor(() => expect(screen.getByText(/isn't a token from `claude setup-token`/)).toBeTruthy());
      await fireEvent.input(token, { target: { value: "  sk-ant-oat01-abc  " } });
      await fireEvent.click(screen.getByRole("button", { name: "Store" }));
      await vi.waitFor(() => expect(screen.getByText("Stored")).toBeTruthy());
      expect(screen.queryByLabelText("Claude token")).toBeNull();
      await fireEvent.click(screen.getByRole("button", { name: "Remove" }));
      await vi.waitFor(() => expect(screen.getByLabelText("Claude token")).toBeTruthy());
      expect(loginCalls).toEqual([
        ["agent_login_set", { agent: "claude", token: "oops" }],
        ["agent_login_set", { agent: "claude", token: "sk-ant-oat01-abc" }],
        ["agent_login_remove", { agent: "claude" }],
      ]);
    });

    it("shows the installed version and sbx's global rules, and changes them through sbx", async () => {
      sbx = { sbx: "/opt/homebrew/bin/sbx", sbxVersion: "sbx v0.60.1" };
      setup("sandbox");
      await vi.waitFor(() => expect(screen.getByText(/v0\.60\.1/)).toBeTruthy());
      const own = await vi.waitFor(() => screen.getByRole("list", { name: "Your network rules" }));
      expect([...own.querySelectorAll("li")].map((li) => li.textContent!.replace(/\s+/g, " ").trim())).toEqual([
        "Blocked ads.example.com ×",
      ]);
      // The built-in group, folded, with its hosts (":443" dropped), and what happens to the rest.
      const builtIn = screen.getByLabelText("Built-in network rules");
      expect(builtIn.querySelector("summary")!.textContent!.replace(/\s+/g, " ").trim()).toBe(
        "Allowed AI services 2 hosts",
      );
      expect([...builtIn.querySelectorAll("li")].map((li) => li.textContent)).toEqual([
        "api.anthropic.com",
        "**.chatgpt.com",
      ]);
      expect(builtIn.querySelector(".fallback")!.textContent!.replace(/\s+/g, " ").trim()).toBe(
        "Blocked Everything else",
      );
      const host = screen.getByLabelText<HTMLInputElement>("Host for a network rule");
      await fireEvent.input(host, { target: { value: "192.168.1.10" } });
      await fireEvent.click(screen.getByRole("button", { name: "Allow" }));
      await vi.waitFor(() => expect(policyCalls).toHaveLength(1));
      await fireEvent.input(host, { target: { value: "ads.example.com" } });
      await fireEvent.click(screen.getByRole("button", { name: "Block" }));
      await vi.waitFor(() => expect(policyCalls).toHaveLength(2));
      await fireEvent.click(screen.getByRole("button", { name: "Remove the rule for ads.example.com" }));
      await vi.waitFor(() => expect(policyCalls).toHaveLength(3));
      expect(policyCalls).toEqual([
        ["sandbox_policy_set", { provider: "sbx", allow: true, host: "192.168.1.10" }],
        ["sandbox_policy_set", { provider: "sbx", allow: false, host: "ads.example.com" }],
        ["sandbox_policy_remove", { provider: "sbx", host: "ads.example.com" }],
      ]);
      // Bad input never reaches sbx.
      await fireEvent.input(host, { target: { value: "-x" } });
      await fireEvent.click(screen.getByRole("button", { name: "Allow" }));
      expect(screen.getByText("Not a host name or address: -x")).toBeTruthy();
      expect(policyCalls).toHaveLength(3);
      // Enter allows, like the button.
      await fireEvent.input(host, { target: { value: "intranet.example" } });
      await fireEvent.keyDown(host, { key: "Enter" });
      await vi.waitFor(() => expect(policyCalls).toHaveLength(4));
      expect(policyCalls[3]).toEqual([
        "sandbox_policy_set",
        { provider: "sbx", allow: true, host: "intranet.example" },
      ]);
    });

    it("shows an older sbx's table as it is", async () => {
      sbx = { sbx: "/opt/homebrew/bin/sbx", sbxVersion: "sbx v0.50.0" };
      policyText = "SOURCE  DECISION  RESOURCES\nlocal   allow     api.anthropic.com:443";
      setup("sandbox");
      await vi.waitFor(() => expect(screen.getByLabelText("Current network rules").textContent).toBe(policyText));
      expect(screen.queryByRole("list", { name: "Your network rules" })).toBeNull();
      expect(screen.getByLabelText("Host for a network rule")).toBeTruthy();
    });

    it("saves 'agents must run in a sandbox' (sandbox) and the MCP server switch (general)", async () => {
      sbx = { sbx: "/opt/homebrew/bin/sbx", sbxVersion: "sbx v0.56.0" };
      const { settings, saveButton, onclose } = setup("sandbox");
      await vi.waitFor(() => expect(screen.getByText("Agents must run in a sandbox")).toBeTruthy());
      const box = (text: string) => screen.getByText(text).closest("label")!.querySelector<HTMLInputElement>("input")!;
      expect(box("Agents must run in a sandbox").checked).toBe(false);
      await fireEvent.click(box("Agents must run in a sandbox"));
      await fireEvent.click(screen.getByRole("button", { name: "General" }));
      await fireEvent.click(box("Orangery's MCP server"));
      expect(screen.getByText("applies after a restart")).toBeTruthy();
      await fireEvent.click(saveButton());
      await vi.waitFor(() => expect(onclose).toHaveBeenCalled());
      expect(saved[0]).toMatchObject({ requireSandbox: true, mcpServer: false });
      expect([settings.requireSandbox, settings.mcpServer]).toEqual([true, false]);
    });
  });

  it("shows changes made outside while it's open, and Save keeps them", async () => {
    const { pick, saveButton, settings, onclose } = setup("sessions");
    await pick("Codex");
    await fireEvent.input(screen.getByLabelText("Profile name"), { target: { value: "Codex (mine)" } });
    // An agent runs `orangery profile edit claude --allow-host …` and `profile add`.
    const file = settings.snapshot();
    const claude = file.profiles.find((p) => p.id === "claude")!;
    Object.assign(claude, { sandbox: "sbx", sandboxAllow: ["registry.opentofu.org"] });
    file.profiles.push({ ...claude, id: "claude-sbx", name: "Claude (sbx)" });
    onDisk = file;
    await settings.reload();
    await vi.waitFor(() => expect(document.querySelectorAll(".plist .pname")).toHaveLength(6));
    await pick("Claude");
    expect(screen.getByText("registry.opentofu.org")).toBeTruthy();
    await fireEvent.click(saveButton());
    await vi.waitFor(() => expect(onclose).toHaveBeenCalled());
    expect(settings.profile("claude")).toMatchObject({ sandbox: "sbx", sandboxAllow: ["registry.opentofu.org"] });
    expect(settings.profile("claude-sbx")?.name).toBe("Claude (sbx)");
    expect(settings.profile("codex")?.name).toBe("Codex (mine)");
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
    const { settings, saveButton, names, field, onclose } = setup("sessions");
    await fireEvent.click(screen.getByRole("button", { name: "+ Add profile" }));
    expect(names()).toHaveLength(6);
    await vi.waitFor(() => expect(field("Profile name").value).toBe(""));
    expect(saveButton().disabled).toBe(true);
    await fireEvent.input(field("Profile name"), { target: { value: "   " } });
    expect(saveButton().disabled).toBe(true);
    await fireEvent.input(field("Profile name"), { target: { value: " Aider " } });
    await fireEvent.input(field("Command"), { target: { value: " aider  " } });
    await fireEvent.input(field("Resume command"), { target: { value: " aider --restore " } });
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
      expect(radios.filter((r) => r.getAttribute("aria-checked") === "true").map((r) => r.textContent!.trim())).toEqual(
        ["Nord"],
      );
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
