// @vitest-environment happy-dom
import { describe, expect, it } from "vitest";
import {
  isCopyKey,
  isNewlineKey,
  isShortcut,
  isTreeDelete,
  matchShortcut,
  SHORTCUTS,
  shortcutGroups,
  shortcutLabel,
} from "./shortcuts";

const press = (code: string, mac: boolean, extra: KeyboardEventInit = {}, type = "keydown") =>
  new KeyboardEvent(type, { code, ...(mac ? { metaKey: true } : { ctrlKey: true, shiftKey: true }), ...extra });

describe("shortcut table", () => {
  it("has unique ids and codes", () => {
    const ids = SHORTCUTS.map((s) => s.id);
    const codes = SHORTCUTS.flatMap((s) => s.codes);
    expect(new Set(ids).size).toBe(ids.length);
    expect(new Set(codes).size).toBe(codes.length);
  });

  for (const mac of [true, false]) {
    describe(mac ? "macOS" : "Linux/Windows", () => {
      it("matches every app shortcut, and xterm lets each of them through", () => {
        for (const s of SHORTCUTS) {
          if (mac && s.nativeOnMac) continue;
          for (const code of s.codes) {
            const e = press(code, mac);
            expect(matchShortcut(e, mac)).toBe(s.id);
            expect(isShortcut(e, mac)).toBe(true);
          }
        }
      });

      it("leaves other keys, key-ups and the other platform's modifier to the terminal", () => {
        expect(isShortcut(press("KeyX", mac), mac)).toBe(false);
        expect(isShortcut(press("Digit0", mac), mac)).toBe(false);
        expect(isShortcut(press("KeyT", mac, {}, "keyup"), mac)).toBe(false);
        expect(isShortcut(press("KeyT", !mac), mac)).toBe(false);
        expect(isShortcut(new KeyboardEvent("keydown", { code: "KeyT", ctrlKey: true }), mac)).toBe(false);
      });
    });
  }

  it("leaves ⌘, to the native menu on macOS and ⌃⌘ combinations to the terminal", () => {
    expect(matchShortcut(press("Comma", true), true)).toBeNull();
    expect(matchShortcut(press("Comma", false), false)).toBe("settings");
    expect(isShortcut(press("KeyT", true, { ctrlKey: true }), true)).toBe(false);
  });

  it("labels keys per platform", () => {
    expect(shortcutLabel("openFolder", true)).toBe("⌘O");
    expect(shortcutLabel("openFolder", false)).toBe("Ctrl+Shift+O");
    expect(shortcutLabel("switchSession", true)).toBe("⌘1 – ⌘9");
    expect(shortcutLabel("settings", true)).toBe("⌘,");
  });

  it("lists every app shortcut on the Shortcuts page", () => {
    for (const mac of [true, false]) {
      const shown = shortcutGroups(mac).flatMap((g) => g.keys.map(([k]) => k));
      for (const s of SHORTCUTS) expect(shown).toContain(shortcutLabel(s.id, mac));
      expect(shown.includes("⇧⌘N")).toBe(mac);
    }
  });

  it("deletes tree rows with ⌘⌫ on macOS and Delete elsewhere", () => {
    const k = (key: string, init: KeyboardEventInit = {}) => new KeyboardEvent("keydown", { key, ...init });
    expect(isTreeDelete(k("Backspace", { metaKey: true }), true)).toBe(true);
    expect(isTreeDelete(k("Backspace"), true)).toBe(false);
    expect(isTreeDelete(k("Backspace", { metaKey: true, shiftKey: true }), true)).toBe(false);
    expect(isTreeDelete(k("Delete"), false)).toBe(true);
    expect(isTreeDelete(k("Delete", { ctrlKey: true }), false)).toBe(false);
    expect(isTreeDelete(k("Delete", { altKey: true }), false)).toBe(false);
  });
});

describe("isCopyKey", () => {
  const key = (init: KeyboardEventInit, type = "keydown") => new KeyboardEvent(type, { code: "KeyC", ...init });
  it("is ⌘C on macOS and Ctrl+Shift+C elsewhere, never plain Ctrl+C", () => {
    expect(isCopyKey(key({ metaKey: true }), true)).toBe(true);
    expect(isCopyKey(key({ ctrlKey: true }), true)).toBe(false);
    expect(isCopyKey(key({ metaKey: true, shiftKey: true }), true)).toBe(false);
    expect(isCopyKey(key({ metaKey: true }, "keyup"), true)).toBe(false);
    expect(isCopyKey(key({ ctrlKey: true, shiftKey: true }), false)).toBe(true);
    expect(isCopyKey(key({ ctrlKey: true }), false)).toBe(false);
    expect(isCopyKey(key({ metaKey: true }), false)).toBe(false);
  });
});

describe("isNewlineKey", () => {
  const key = (init: KeyboardEventInit, type = "keydown") => new KeyboardEvent(type, { key: "Enter", ...init });
  it("is Shift+Enter alone, also when an input method was composing (xterm sends its text first)", () => {
    expect(isNewlineKey(key({ shiftKey: true }))).toBe(true);
    expect(isNewlineKey(key({}))).toBe(false);
    expect(isNewlineKey(key({ shiftKey: true }, "keyup"))).toBe(false);
    expect(isNewlineKey(key({ shiftKey: true, isComposing: true }))).toBe(true);
    for (const mod of ["ctrlKey", "altKey", "metaKey"])
      expect(isNewlineKey(key({ shiftKey: true, [mod]: true }))).toBe(false);
  });
});
