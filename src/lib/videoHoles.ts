/**
 * The Windows native video window has holes cut where the WebView's controls sit.
 * The WebView shows black wherever a hole is not covered by a control, so each hole
 * follows its control's rounded corners instead of being a plain rectangle.
 */

export interface CornerRadius {
  rx: number;
  ry: number;
}

/** One length of a computed border-radius: "12px" or "30%". */
function length(value: string | undefined, size: number): number {
  if (!value) return 0;
  const number = Number.parseFloat(value);
  if (!Number.isFinite(number) || number <= 0) return 0;
  return value.trim().endsWith("%") ? (number / 100) * size : number;
}

/**
 * Turns a computed border-top-left-radius ("28px", "50%", "30% 50%") into the corner
 * ellipse's radii in CSS pixels, capped the way a browser caps them: at half the box.
 */
export function cornerRadius(computed: string, width: number, height: number): CornerRadius {
  const [horizontal, vertical = horizontal] = computed.trim().split(/\s+/);
  return {
    rx: Math.min(length(horizontal, width), width / 2),
    ry: Math.min(length(vertical, height), height / 2),
  };
}
