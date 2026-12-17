export type Rgb = readonly [number, number, number];
export type Hsl = readonly [h: number, s: number, l: number];

const HEX = /^#[0-9a-fA-F]{6}$/;

export const isHexColor = (value: unknown): value is string => typeof value === "string" && HEX.test(value);

export const parseHex = (color: string): Rgb => [1, 3, 5].map((at) => parseInt(color.slice(at, at + 2), 16)) as unknown as Rgb;

export const toHex = (rgb: readonly number[]): string =>
  `#${rgb.map((value) => Math.max(0, Math.min(255, Math.round(value))).toString(16).padStart(2, "0")).join("")}`;

/** `share` of the way from `from` to `to`, per channel in sRGB (Mint's mixColor). */
export function mixColor(from: string, to: string, share: number): string {
  const a = parseHex(from);
  const b = parseHex(to);
  return toHex(a.map((value, at) => value + (b[at]! - value) * share));
}

export function luminance(color: string): number {
  const [r, g, b] = parseHex(color).map((value) => {
    const part = value / 255;
    return part <= 0.04045 ? part / 12.92 : ((part + 0.055) / 1.055) ** 2.4;
  }) as [number, number, number];
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** WCAG contrast ratio from 1 (the same) to 21 (black on white). */
export function contrast(one: string, other: string): number {
  const [low, high] = [luminance(one), luminance(other)].sort((a, b) => a - b) as [number, number];
  return (high + 0.05) / (low + 0.05);
}

export function rgbToHsl([r, g, b]: Rgb): Hsl {
  const [rn, gn, bn] = [r / 255, g / 255, b / 255];
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const l = (max + min) / 2;
  if (max === min) return [0, 0, l];
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  const h = max === rn ? (gn - bn) / d + (gn < bn ? 6 : 0) : max === gn ? (bn - rn) / d + 2 : (rn - gn) / d + 4;
  return [h * 60, s, l];
}

export function hslToRgb([h, s, l]: Hsl): Rgb {
  const hue = (((h % 360) + 360) % 360) / 360;
  if (s === 0) return [l * 255, l * 255, l * 255];
  const q = l < 0.5 ? l * (1 + s) : l + s - l * s;
  const p = 2 * l - q;
  const channel = (t: number) => {
    const x = (t + 1) % 1;
    if (x < 1 / 6) return p + (q - p) * 6 * x;
    if (x < 1 / 2) return q;
    if (x < 2 / 3) return p + (q - p) * (2 / 3 - x) * 6;
    return p;
  };
  return [channel(hue + 1 / 3) * 255, channel(hue) * 255, channel(hue - 1 / 3) * 255];
}

/** Moves lightness (never hue) away from `against` until the pair reaches `ratio`, or as far as it can go. */
export function withContrast(color: string, against: string, ratio: number): string {
  if (contrast(color, against) >= ratio) return color;
  const [h, s, l] = rgbToHsl(parseHex(color));
  const direction = luminance(against) > 0.18 ? -1 : 1;
  let best = color;
  for (let step = 1; step <= 100; step += 1) {
    const lightness = l + direction * step * 0.01;
    if (lightness < 0 || lightness > 1) break;
    best = toHex(hslToRgb([h, s, lightness]));
    if (contrast(best, against) >= ratio) break;
  }
  return best;
}
