// @vitest-environment happy-dom
import { fireEvent, render, screen } from "@testing-library/svelte";
import { describe, expect, it, vi } from "vitest";
import Splitter from "./Splitter.svelte";

describe("Splitter", () => {
  it("reports deltas along its axis only while captured", async () => {
    const ondrag = vi.fn();
    const ondone = vi.fn();
    render(Splitter, { axis: "x", ondrag, ondone });
    const el = screen.getByRole("separator");
    expect(el.getAttribute("aria-orientation")).toBe("vertical");
    await fireEvent.pointerMove(el, { pointerId: 1, clientX: 50 });
    expect(ondrag).not.toHaveBeenCalled();
    await fireEvent.pointerDown(el, { pointerId: 1, clientX: 10, clientY: 0 });
    await fireEvent.pointerMove(el, { pointerId: 1, clientX: 25, clientY: 99 });
    await fireEvent.pointerMove(el, { pointerId: 1, clientX: 20, clientY: 0 });
    expect(ondrag.mock.calls).toEqual([[15], [-5]]);
    await fireEvent.pointerUp(el, { pointerId: 1 });
    expect(ondone).toHaveBeenCalledOnce();
    await fireEvent.pointerMove(el, { pointerId: 1, clientX: 90 });
    expect(ondrag).toHaveBeenCalledTimes(2);
  });

  it("uses clientY for a horizontal splitter and tolerates no ondone", async () => {
    const ondrag = vi.fn();
    render(Splitter, { axis: "y", ondrag });
    const el = screen.getByRole("separator");
    expect(el.getAttribute("aria-orientation")).toBe("horizontal");
    await fireEvent.pointerDown(el, { pointerId: 2, clientX: 0, clientY: 100 });
    await fireEvent.pointerMove(el, { pointerId: 2, clientX: 500, clientY: 130 });
    await fireEvent.pointerUp(el, { pointerId: 2 });
    expect(ondrag.mock.calls).toEqual([[30]]);
  });
});
