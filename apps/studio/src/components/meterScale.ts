/** The level meters' dB scale (mixer strips, bus meters, stem rack): −48 dBFS at the bottom, +3 dBFS at the top. */
const FLOOR_DB = -48;
const CEILING_DB = 3;

/** Height share (0–1) of a linear peak on the meter's dB scale. */
export function meterShare(linear: number): number {
  if (linear <= 0) return 0;
  const db = 20 * Math.log10(linear);
  return Math.max(0, Math.min(1, (db - FLOOR_DB) / (CEILING_DB - FLOOR_DB)));
}

/** Where 0 dBFS sits on the scale, for the tick. */
export const ZERO_DB_SHARE = -FLOOR_DB / (CEILING_DB - FLOOR_DB);
