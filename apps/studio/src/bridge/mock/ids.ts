import { ulid } from "../uid";

/** Fresh ids for one mock bridge: time, then a per-bridge counter, so ids sort by creation and tests are repeatable. */
export function uidSource(clock: () => number = () => Date.now()): () => string {
  let counter = 0;
  return () => {
    counter += 1;
    const digits = Array.from({ length: 16 }, (_, at) => Math.floor(counter / 32 ** (15 - at)) % 32);
    return ulid(clock(), digits);
  };
}
