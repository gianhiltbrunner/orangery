// @vitest-environment happy-dom
import { fireEvent, render, screen } from "@testing-library/svelte";
import { createRawSnippet } from "svelte";
import { describe, expect, it } from "vitest";
import Info from "./Info.svelte";

const text = createRawSnippet(() => ({ render: () => "<span>The long explanation.</span>" }));

describe("Info", () => {
  it("explains on hover and focus, and describes its button for screen readers", async () => {
    render(Info, { label: "About the thing", children: text });
    const button = screen.getByRole("button", { name: "About the thing" });
    const tip = screen.getByRole("tooltip", { hidden: true });
    expect(button.getAttribute("aria-describedby")).toBe(tip.id);
    expect(tip.textContent).toBe("The long explanation.");
    expect(tip.classList.contains("open")).toBe(false);
    await fireEvent.mouseEnter(button);
    expect(tip.classList.contains("open")).toBe(true);
    await fireEvent.mouseLeave(button);
    expect(tip.classList.contains("open")).toBe(false);
    await fireEvent.focus(button);
    expect(tip.classList.contains("open")).toBe(true);
    // Esc closes it without closing the dialog around it.
    const esc = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });
    let reached = false;
    document.body.addEventListener("keydown", () => (reached = true), { once: true });
    button.dispatchEvent(esc);
    await Promise.resolve();
    expect(tip.classList.contains("open")).toBe(false);
    expect(reached).toBe(false);
    // A click toggles it (touch screens), without submitting a form.
    await fireEvent.click(button);
    expect(tip.classList.contains("open")).toBe(true);
    await fireEvent.click(button);
    expect(tip.classList.contains("open")).toBe(false);
  });
});
