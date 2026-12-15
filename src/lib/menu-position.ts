/** Gap kept between a menu and the window's edges. */
export const MENU_MARGIN = 4;

/**
 * Where a `w`×`h` menu opened at the pointer (`x`, `y`) goes in a `vw`×`vh`
 * window: below and right of the pointer if it fits, else flipped above or
 * left of it, and never past the window's edges.
 */
export function placeMenu(x: number, y: number, w: number, h: number, vw: number, vh: number, margin = MENU_MARGIN) {
  const axis = (at: number, size: number, room: number) => {
    const start = at + size <= room - margin ? at : at - size;
    return Math.max(margin, Math.min(start, room - size - margin));
  };
  return { left: axis(x, w, vw), top: axis(y, h, vh) };
}
