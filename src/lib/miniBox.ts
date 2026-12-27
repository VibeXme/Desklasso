/** The small player, measured from the window's lower right corner. */
export interface MiniBox { right: number; bottom: number; width: number }

/** The height of the buttons under its picture. */
export const BAR = 40;

/** All of it stays in the window, whatever was dragged, saved or resized. */
export function keepInside(box: MiniBox, window: { width: number; height: number }): MiniBox {
  const between = (value: number, low: number, high: number) => Math.max(low, Math.min(high, Number.isFinite(value) ? value : low));
  const widest = Math.max(240, Math.min(960, window.width - 16, (window.height - BAR - 16) * 16 / 9));
  const width = between(box.width, 240, widest);
  return {
    width,
    right: between(box.right, 8, Math.max(8, window.width - width - 8)),
    bottom: between(box.bottom, 8, Math.max(8, window.height - width * 9 / 16 - BAR - 8)),
  };
}
