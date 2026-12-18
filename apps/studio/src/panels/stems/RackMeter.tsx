import { useRef } from "react";
import type { DeckId, StemName } from "../../bridge/engine";
import { meterShare } from "../../components/meterScale";
import { useFrame } from "../../components/useFrame";
import { useServices } from "../../services";

/**
 * One stem's level as a thin bar on the dB scale of the mixer meters, written on the shared frame loop (never React state) and paused
 * while off screen. Meters are data: hidden from screen readers.
 */
export function RackMeter({ deck, stem }: { deck: DeckId; stem: StemName }) {
  const { studio } = useServices();
  const root = useRef<HTMLSpanElement>(null);
  const fill = useRef<HTMLSpanElement>(null);
  const last = useRef(-1);
  useFrame(() => {
    const peak = studio.meter.get()?.decks[deck]?.stems[stem];
    const level = Math.max(peak?.[0] ?? 0, peak?.[1] ?? 0);
    const share = meterShare(level);
    if (Math.abs(share - last.current) < 0.002) return;
    last.current = share;
    if (fill.current) fill.current.style.transform = `scaleX(${share.toFixed(3)})`;
    if (root.current) root.current.toggleAttribute("data-clip", level > 1);
  }, root);
  return (
    <span ref={root} className="rack-meter" aria-hidden="true">
      <span ref={fill} className="rack-meter-fill" />
    </span>
  );
}
