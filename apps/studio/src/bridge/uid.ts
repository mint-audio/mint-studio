const CROCKFORD = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/** A ULID-shaped id (`library-track#/$defs/uid`): 10 Crockford characters of time, then one per entropy value (16 of them). */
export function ulid(time: number, entropy: ArrayLike<number>): string {
  let out = "";
  let t = Math.floor(time);
  for (let at = 0; at < 10; at += 1) {
    out = CROCKFORD[t % 32]! + out;
    t = Math.floor(t / 32);
  }
  for (let at = 0; at < 16; at += 1) out += CROCKFORD[(entropy[at] ?? 0) % 32]!;
  return out;
}

/** A fresh id for a record the UI creates (a pad preset, a set). */
export const newUid = (): string => ulid(Date.now(), crypto.getRandomValues(new Uint8Array(16)));
