import { Slider } from "@mint-studio/ui";
import type { DeckId, StemName } from "../bridge/engine";
import { useServices, useStudio } from "../services";
import { stemControl } from "../state/studio";
import { DECK_LETTER, STEM_LABEL, gainDb } from "./format";

export function useStemControl(deck: DeckId, stem: StemName) {
  const { studio } = useServices();
  const gain = useStudio((state) => Number(stemControl(state, deck, stem, "gain") ?? 1));
  const kill = useStudio((state) => stemControl(state, deck, stem, "kill") === true);
  const solo = useStudio((state) => stemControl(state, deck, stem, "solo") === true);
  return {
    gain, kill, solo,
    setGain: (value: number) => void studio.command({ cmd: "deck.stem.gain", deck, stem, gain: value }),
    setKill: (on: boolean) => void studio.command({ cmd: "deck.stem.kill", deck, stem, on }),
    setSolo: (on: boolean) => void studio.command({ cmd: "deck.stem.solo", deck, stem, on }),
  };
}

export const stemFaderLabel = (deck: DeckId, stem: StemName) => `${STEM_LABEL[stem]}, deck ${DECK_LETTER[deck]}`;

export function StemFader({ deck, stem, orientation, disabled }: { deck: DeckId; stem: StemName; orientation: "horizontal" | "vertical"; disabled: boolean }) {
  const { gain, kill, setGain } = useStemControl(deck, stem);
  return (
    <Slider
      label={stemFaderLabel(deck, stem)}
      value={gain}
      min={0}
      max={1.5}
      step={0.01}
      valueText={`${STEM_LABEL[stem]}, ${kill ? "killed, " : ""}${gainDb(gain)}`}
      onChange={setGain}
      orientation={orientation}
      disabled={disabled}
      color={`--studio-stem-${stem}`}
    />
  );
}

export function KillButton({ deck, stem, disabled }: { deck: DeckId; stem: StemName; disabled: boolean }) {
  const { kill, setKill } = useStemControl(deck, stem);
  return (
    <button type="button" className="studio-button stem-kill" aria-pressed={kill} disabled={disabled} aria-label={`Kill ${STEM_LABEL[stem]}, deck ${DECK_LETTER[deck]}`} onClick={() => setKill(!kill)}>
      Kill
    </button>
  );
}
