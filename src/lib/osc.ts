// Terminal escape sequences that coding agents use to say they need you or
// are working. Vendor neutral: whichever an agent emits is understood.
//
//   OSC 9 ; <message>            iTerm2-style notification
//   OSC 9 ; 4 ; <state> ; <pct>  progress (ConEmu / Windows Terminal / Ghostty)
//   OSC 777 ; notify ; <title> ; <body>   rxvt/Ghostty-style notification
//   OSC 99 ; <metadata> ; <payload>       kitty notification

export type Signal =
  | { kind: "notify"; message: string }
  | { kind: "progress"; busy: boolean; error: boolean };

export function parseOsc9(data: string): Signal | null {
  const progress = /^4;(\d)(?:;\d*)?$/.exec(data);
  if (progress) {
    const state = Number(progress[1]);
    // 0 = cleared, 1 = value, 2 = error, 3 = indeterminate, 4 = paused.
    if (state === 0) return { kind: "progress", busy: false, error: false };
    if (state === 2) return { kind: "progress", busy: false, error: true };
    if (state === 4) return { kind: "progress", busy: false, error: false };
    return { kind: "progress", busy: true, error: false };
  }
  // Other numeric subcommands (e.g. 9;9 cwd reports) are not notifications.
  if (/^\d+;/.test(data)) return null;
  return { kind: "notify", message: data.trim() };
}

export function parseOsc777(data: string): Signal | null {
  const [cmd, title = "", ...body] = data.split(";");
  if (cmd !== "notify") return null;
  const message = [title, body.join(";")].filter((s) => s.trim()).join(": ");
  return { kind: "notify", message: message.trim() };
}

export function parseOsc99(data: string): Signal | null {
  const i = data.indexOf(";");
  if (i < 0) return null;
  const meta = data.slice(0, i);
  // p=close / p=alive are control messages, not notifications.
  if (/(^|:)p=(close|alive|\?)/.test(meta)) return null;
  return { kind: "notify", message: data.slice(i + 1).trim() };
}
