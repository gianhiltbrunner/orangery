const SEP = /[\\/]/;

export const basename = (path: string) => path.split(SEP).filter(Boolean).pop() ?? path;

export function dirname(path: string) {
  const i = Math.max(path.lastIndexOf("/"), path.lastIndexOf("\\"));
  return i <= 0 ? path.slice(0, i + 1) : path.slice(0, i);
}

export function extname(path: string) {
  const name = basename(path);
  const i = name.lastIndexOf(".");
  return i > 0 ? name.slice(i + 1).toLowerCase() : "";
}

/** Resolves `rel` (with `.`/`..`) against directory `base`; keeps base's separator. */
export function resolvePath(base: string, rel: string) {
  const sep = base.includes("\\") && !base.includes("/") ? "\\" : "/";
  const parts = base.split(SEP);
  for (const part of rel.split(SEP)) {
    if (part === "" || part === ".") continue;
    if (part === "..") {
      if (parts.length > 1) parts.pop();
    } else parts.push(part);
  }
  return parts.join(sep);
}

export function relativeTo(root: string, path: string) {
  return path.startsWith(root) ? path.slice(root.length).replace(/^[\\/]/, "") : path;
}

export type Kind = "image" | "pdf" | "markdown" | "text";

const IMAGE = new Set(["png", "jpg", "jpeg", "gif", "webp", "avif", "bmp", "ico", "svg"]);

export function kindOf(path: string): Kind {
  const ext = extname(path);
  if (IMAGE.has(ext)) return "image";
  if (ext === "pdf") return "pdf";
  if (ext === "md" || ext === "markdown" || ext === "mdx") return "markdown";
  return "text";
}
