import { describe, expect, it } from "vitest";
import { placeMenu } from "./menu-position";

describe("placeMenu", () => {
  it("opens below and right of the pointer when it fits", () => {
    expect(placeMenu(100, 100, 200, 150, 1000, 800)).toEqual({ left: 100, top: 100 });
  });

  it("flips above the pointer near the bottom edge", () => {
    expect(placeMenu(100, 750, 200, 150, 1000, 800)).toEqual({ left: 100, top: 600 });
  });

  it("flips left of the pointer near the right edge", () => {
    expect(placeMenu(900, 100, 200, 150, 1000, 800)).toEqual({ left: 700, top: 100 });
  });

  it("stays inside a window too small to flip into", () => {
    expect(placeMenu(50, 100, 200, 150, 1000, 160)).toEqual({ left: 50, top: 4 });
    expect(placeMenu(50, 100, 300, 150, 250, 800)).toEqual({ left: 4, top: 100 });
  });
});
