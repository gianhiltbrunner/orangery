/**
 * Every app-wide keyboard shortcut, in one table: the app's key handler
 * dispatches on it, xterm lets exactly these through (`isShortcut`), and
 * Settings › Shortcuts lists them. App shortcuts use ⌘ on macOS and
 * Ctrl+Shift elsewhere, so the terminal keeps plain Ctrl keys.
 */

export type ShortcutId =
  "openFolder" | "toggleTree" | "newFile" | "newSession" | "switchSession" | "sendSelection" | "editFile" | "settings";

export interface Shortcut {
  id: ShortcutId;
  /** `KeyboardEvent.code`s it answers to. */
  codes: string[];
  /** The key shown after the modifier ("O", "1 – 9"). */
  key: string;
  description: string;
  group: string;
  /** On macOS the native menu has it (⌘,): the web view never handles it there. */
  nativeOnMac?: boolean;
}

const DIGITS = ["1", "2", "3", "4", "5", "6", "7", "8", "9"].map((d) => `Digit${d}`);

export const SHORTCUTS: Shortcut[] = [
  { id: "openFolder", codes: ["KeyO"], key: "O", description: "Open a folder", group: "Folders and windows" },
  {
    id: "toggleTree",
    codes: ["KeyB"],
    key: "B",
    description: "Show or hide the file tree",
    group: "Folders and windows",
  },
  {
    id: "newFile",
    codes: ["KeyN"],
    key: "N",
    description: "New file (in the shown file's folder)",
    group: "Folders and windows",
  },
  { id: "newSession", codes: ["KeyT"], key: "T", description: "New session from the first profile", group: "Sessions" },
  {
    id: "switchSession",
    codes: DIGITS,
    key: "1 – 9",
    description: "Switch to session 1 to 9 (the number on its tab)",
    group: "Sessions",
  },
  {
    id: "sendSelection",
    codes: ["KeyL"],
    key: "L",
    description: "Send the selected lines to the active session",
    group: "Sessions",
  },
  { id: "editFile", codes: ["KeyE"], key: "E", description: "Edit the shown file", group: "Preview and editor" },
  { id: "settings", codes: ["Comma"], key: ",", description: "Settings", group: "App", nativeOnMac: true },
];

export const isMacPlatform = () => typeof navigator !== "undefined" && navigator.userAgent.includes("Mac");

/** The app shortcut a keydown is, or null. */
export function matchShortcut(e: KeyboardEvent, mac = isMacPlatform()): ShortcutId | null {
  if (e.type !== "keydown") return null;
  const mod = mac ? e.metaKey && !e.ctrlKey : e.ctrlKey && e.shiftKey;
  if (!mod) return null;
  const s = SHORTCUTS.find((s) => s.codes.includes(e.code) && !(mac && s.nativeOnMac));
  return s?.id ?? null;
}

/** For xterm: true for the keys the app handles, so the terminal lets them through. */
export const isShortcut = (e: KeyboardEvent, mac = isMacPlatform()) => matchShortcut(e, mac) !== null;

/**
 * Copy in a terminal: ⌘C on macOS, Ctrl+Shift+C elsewhere (Ctrl+C belongs to
 * the program). The terminal handles it itself: it draws its own selection,
 * so WebKit sees nothing selected and the Edit menu's Copy does nothing.
 */
export const isCopyKey = (e: KeyboardEvent, mac = isMacPlatform()) =>
  e.type === "keydown" &&
  e.code === "KeyC" &&
  !e.altKey &&
  (mac ? e.metaKey && !e.ctrlKey && !e.shiftKey : e.ctrlKey && e.shiftKey && !e.metaKey);

/**
 * Shift+Enter in a terminal: a new line in the agent's prompt. Terminals send
 * the same byte for it as for Enter, so the terminal sends a line feed
 * (Ctrl+J) instead: agents take it as a new line, shells still as Enter.
 * Not while an input method is composing: there Enter picks its suggestion.
 */
export const isNewlineKey = (e: KeyboardEvent) =>
  e.type === "keydown" &&
  e.key === "Enter" &&
  e.shiftKey &&
  !e.ctrlKey &&
  !e.altKey &&
  !e.metaKey &&
  !e.isComposing &&
  e.keyCode !== 229;

/** The modifier prefix shown before a key: `⌘` or `Ctrl+Shift+`. */
export const modLabel = (mac = isMacPlatform()) => (mac ? "⌘" : "Ctrl+Shift+");

/** How a shortcut is written on this platform (`⌘O`, `Ctrl+Shift+1 – Ctrl+Shift+9`). */
export function shortcutLabel(id: ShortcutId, mac = isMacPlatform()) {
  const s = SHORTCUTS.find((s) => s.id === id)!;
  const mod = modLabel(mac);
  if (id === "switchSession") return `${mod}1 – ${mod}9`;
  return `${mod}${s.key}`;
}

/** The Shortcuts page: the table above plus keys other parts handle (editor, native menu, mouse). */
export function shortcutGroups(mac = isMacPlatform()): { group: string; keys: [string, string][] }[] {
  const app = (group: string) =>
    SHORTCUTS.filter((s) => s.group === group).map((s): [string, string] => [shortcutLabel(s.id, mac), s.description]);
  return [
    {
      group: "Folders and windows",
      keys: [...app("Folders and windows"), ...(mac ? ([["⇧⌘N", "New window"]] as [string, string][]) : [])],
    },
    {
      group: "Sessions",
      keys: [
        ...app("Sessions"),
        [mac ? "⌘C" : "Ctrl+Shift+C", "Copy the terminal's selection"],
        [mac ? "⇧↩" : "Shift+Enter", "New line in an agent's prompt"],
        ["Double-click a tab", "Rename it"],
      ],
    },
    {
      group: "Preview and editor",
      keys: [
        ...app("Preview and editor"),
        [mac ? "⌘S" : "Ctrl+S", "Save"],
        [mac ? "⌘Z / ⇧⌘Z" : "Ctrl+Z / Ctrl+Y", "Undo / redo"],
        [mac ? "⌘F" : "Ctrl+F", "Find in the file while editing"],
        ["Esc", "Stop editing, or close the preview"],
      ],
    },
    {
      group: "Vim keys (when on, under Appearance)",
      keys: [
        ["i  or  e", "Edit the shown file"],
        ["j / k", "Scroll down / up"],
        ["gg / G", "Top / bottom"],
        ["Ctrl+d / Ctrl+u", "Half a page down / up"],
        [":w", "Save"],
        [":q  ·  :q!", "Close the file  ·  without saving"],
        [":wq  ·  :x  ·  ZZ", "Save and close"],
      ],
    },
    { group: "App", keys: app("App") },
  ];
}

/** ⌘⌫ (Delete elsewhere, without modifiers): delete the focused tree row. */
export function isTreeDelete(e: KeyboardEvent, mac = isMacPlatform()) {
  if (e.altKey || e.shiftKey) return false;
  return mac ? e.metaKey && e.key === "Backspace" : e.key === "Delete" && !e.ctrlKey && !e.metaKey;
}
