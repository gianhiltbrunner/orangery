import type { Component } from "svelte";

/**
 * A module mock (for `vi.mock`) replacing a preview view with ViewStub, which
 * records its props under `name`.
 */
export async function stubView(name: string) {
  const { default: Stub } = await import("./ViewStub.svelte");
  const Named = ((anchor: unknown, props: Record<string, unknown>) =>
    (Stub as unknown as (a: unknown, p: unknown) => unknown)(
      anchor,
      new Proxy(props, { get: (t, k) => (k === "view" ? name : Reflect.get(t, k)) }),
    )) as unknown as Component;
  return { default: Named };
}
