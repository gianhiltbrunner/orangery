// Loaded on the first edit only (see preview/EditView.svelte), so CodeMirror
// stays out of the startup bundle.
import { Compartment, EditorState } from "@codemirror/state";
import {
  bracketMatching,
  HighlightStyle,
  indentOnInput,
  LanguageDescription,
  syntaxHighlighting,
} from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { tags as t } from "@lezer/highlight";
import {
  drawSelection,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  highlightSpecialChars,
  keymap,
  lineNumbers,
} from "@codemirror/view";
import {
  defaultKeymap,
  history,
  historyKeymap,
  indentWithTab,
  redo,
  redoDepth,
  undo,
  undoDepth,
} from "@codemirror/commands";

export { redo, undo };
import { highlightSelectionMatches, searchKeymap } from "@codemirror/search";

const mono = 'Menlo, "SF Mono", Consolas, "DejaVu Sans Mono", monospace';

// Colours come from the app's CSS tokens, so light and dark both follow the theme.
const theme = EditorView.theme({
  "&": { height: "100%", color: "var(--fg)", backgroundColor: "transparent", fontSize: "calc(12.5px * var(--ui-scale))" },
  "&.cm-focused": { outline: "none" },
  ".cm-scroller": { fontFamily: mono, lineHeight: "1.5" },
  ".cm-content": { padding: "12px 0", caretColor: "var(--fg)" },
  ".cm-cursor, .cm-dropCursor": { borderLeftColor: "var(--fg)" },
  ".cm-gutters": { backgroundColor: "var(--bg)", color: "var(--muted)", border: "none" },
  ".cm-activeLine, .cm-activeLineGutter": { backgroundColor: "var(--hover)" },
  "&.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground, .cm-selectionBackground": {
    backgroundColor: "var(--selected)",
  },
  ".cm-panels": { backgroundColor: "var(--panel)", color: "var(--fg)" },
  ".cm-panels.cm-panels-bottom": { borderTop: "1px solid var(--border)" },
});

// Syntax colours: CSS variables set per light/dark scheme in app.css, the
// same GitHub palettes the read-only preview gets from Shiki.
const syntax = HighlightStyle.define([
  { tag: [t.keyword, t.controlKeyword, t.operatorKeyword, t.definitionKeyword, t.moduleKeyword, t.modifier], color: "var(--syn-keyword)" },
  { tag: [t.string, t.special(t.string), t.regexp, t.character], color: "var(--syn-string)" },
  { tag: [t.comment, t.lineComment, t.blockComment, t.docComment, t.meta], color: "var(--syn-comment)" },
  { tag: [t.number, t.bool, t.null, t.atom, t.unit, t.constant(t.variableName), t.escape], color: "var(--syn-constant)" },
  { tag: [t.function(t.variableName), t.function(t.propertyName), t.macroName], color: "var(--syn-function)" },
  { tag: [t.typeName, t.className, t.namespace, t.definition(t.typeName)], color: "var(--syn-type)" },
  { tag: [t.propertyName, t.attributeName, t.labelName], color: "var(--syn-property)" },
  { tag: [t.tagName, t.self], color: "var(--syn-tag)" },
  { tag: t.heading, color: "var(--syn-keyword)", fontWeight: "600" },
  { tag: t.strong, fontWeight: "600" },
  { tag: t.emphasis, fontStyle: "italic" },
  { tag: t.strikethrough, textDecoration: "line-through" },
  { tag: [t.link, t.url], color: "var(--link)" },
  { tag: [t.inserted], color: "var(--git-added)" },
  { tag: [t.deleted, t.invalid], color: "var(--git-deleted)" },
]);

/** The language for a file, from its name (`a.ts`, `Dockerfile`); null for plain text. */
export const languageFor = (path: string) =>
  LanguageDescription.matchFilename(languages, path.split(/[\\/]/).pop() ?? path);

/** What `:w` / `:q` do in an editor; set by its owner. */
export interface EditorActions {
  save: () => Promise<void> | void;
  /** `force`: `:q!`, leave without asking about unsaved edits. */
  quit: (force: boolean) => Promise<void> | void;
}

const actions = new WeakMap<EditorView, EditorActions>();
let vimLoaded: Promise<typeof import("@replit/codemirror-vim")> | null = null;

/** The vim keymap, loaded on first use, with `:w`, `:q`, `:wq`, `:x` and `ZZ` wired to the editor's owner. */
function loadVim() {
  vimLoaded ??= import("@replit/codemirror-vim").then((m) => {
    const of = (cm: { cm6: EditorView }) => actions.get(cm.cm6);
    // Ex commands are global in the vim engine; each call names its editor.
    m.Vim.defineEx("write", "w", (cm) => void of(cm)?.save());
    m.Vim.defineEx("quit", "q", (cm, p) => of(cm)?.quit(p.input.includes("!")));
    m.Vim.defineEx("wq", "wq", async (cm) => {
      const a = of(cm);
      await a?.save();
      a?.quit(false);
    });
    m.Vim.defineEx("xit", "x", async (cm) => {
      const a = of(cm);
      await a?.save();
      a?.quit(false);
    });
    m.Vim.map("ZZ", ":x<CR>", "normal");
    m.Vim.map("ZQ", ":q!<CR>", "normal");
    return m;
  });
  return vimLoaded;
}

export function createEditor(
  parent: HTMLElement,
  doc: string,
  onChange: (text: string) => void,
  path = "",
  opts: {
    vim?: boolean;
    actions?: EditorActions;
    /** Called with how many steps can be undone and redone, after each change. */
    onHistory?: (undo: number, redo: number) => void;
  } = {},
) {
  const language = new Compartment();
  const keys = new Compartment();
  const view = new EditorView({
    parent,
    state: EditorState.create({
      doc,
      extensions: [
        // Vim goes first so its keys win over the default keymap.
        keys.of([]),
        language.of([]),
        syntaxHighlighting(syntax),
        bracketMatching(),
        indentOnInput(),
        lineNumbers(),
        highlightActiveLineGutter(),
        highlightSpecialChars(),
        history(),
        drawSelection(),
        highlightActiveLine(),
        highlightSelectionMatches(),
        keymap.of([
          ...defaultKeymap,
          ...historyKeymap,
          ...searchKeymap,
          indentWithTab,
        ]),
        EditorView.updateListener.of((u) => {
          if (u.docChanged) onChange(u.state.doc.toString());
          if (u.transactions.length) opts.onHistory?.(undoDepth(u.state), redoDepth(u.state));
        }),
        theme,
      ],
    }),
  });
  if (opts.actions) actions.set(view, opts.actions);
  if (opts.vim) {
    loadVim()
      .then((m) => {
        if (!view.dom.isConnected) return;
        view.dispatch({ effects: keys.reconfigure(m.vim({ status: true })) });
        view.focus();
      })
      .catch(() => {}); // stays a plain editor
  }
  // Each grammar is its own chunk, loaded with the first file that needs it.
  languageFor(path)
    ?.load()
    .then((support) => {
      if (!view.dom.isConnected) return;
      view.dispatch({ effects: language.reconfigure(support) });
    })
    .catch(() => {}); // stays plain text
  return view;
}
