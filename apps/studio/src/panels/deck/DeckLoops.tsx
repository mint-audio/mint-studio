import type { DeckId } from "../../bridge/engine";
import { DECK_LETTER } from "../../components/format";
import { Icon } from "../../components/Icon";
import { useStudio } from "../../services";
import type { DeckSlot } from "../../state/studio";
import { DeckButton } from "./DeckButton";
import { JUMP_SIZES, LOOP_SIZES, beatsLabel, loopBeats } from "./deckModel";
import { useDeckView } from "./deckView";
import { useDeckRun } from "./useDeckData";

const step = (sizes: readonly number[], value: number, by: 1 | -1) => {
  const at = sizes.findIndex((size) => size >= value - 1e-9);
  const from = at < 0 ? sizes.length - 1 : at;
  return sizes[Math.max(0, Math.min(sizes.length - 1, from + by))]!;
};

/**
 * The loop strip, the same on every deck whatever the pad mode (DESIGN.md, Deck): loop halve, loop on/off with its size, double; then
 * beat jump back, its size, forward. Beat features need a grid.
 */
export function DeckLoopStrip({ deck, slot, gridless }: { deck: DeckId; slot: DeckSlot; gridless: string | null }) {
  const run = useDeckRun(deck);
  const [view, setView] = useDeckView(deck);
  const letter = DECK_LETTER[deck];
  const loop = slot.transport.loop;
  // The engine's `loop.beats` control holds the length asked for; the loop's beats can be clamped (a loop near the track's end).
  const asked = useStudio((state) => state.controls[`deck.${deck}.loop.beats`]);
  const length = loop ? (typeof asked === "number" && asked > 0 ? asked : loopBeats(loop.startBeat, loop.endBeat)) : view.loopBeats;
  const resize = (by: 1 | -1) => {
    setView({ loopBeats: step(LOOP_SIZES, length, by) });
    if (loop) void run(by === 1 ? "deck.loop.double" : "deck.loop.halve", { deck });
  };
  const jump = (sign: 1 | -1) => void run("deck.beat_jump", { deck, beats: sign * view.jumpBeats });

  return (
    <div className="deck-loopstrip">
      <div className="deck-cluster deck-loop" role="group" aria-label={`Loop, deck ${letter}`}>
        <DeckButton label={`Halve loop, deck ${letter}`} command="deck.loop.halve" params={{ deck }} reason={gridless} onClick={() => resize(-1)}>÷2</DeckButton>
        <DeckButton
          className="deck-loop-main"
          label={loop?.active ? `Exit the ${beatsLabel(length)} beat loop, deck ${letter}` : `Loop ${beatsLabel(length)} beats, deck ${letter}`}
          command="deck.loop.toggle"
          params={{ deck, beats: length }}
          pressed={loop?.active === true}
          reason={gridless}
          onClick={() => void run("deck.loop.toggle", { deck, beats: length })}
        >
          <Icon name="loop" size={15} />
          <span className="deck-num">{beatsLabel(length)}</span>
        </DeckButton>
        <DeckButton label={`Double loop, deck ${letter}`} command="deck.loop.double" params={{ deck }} reason={gridless} onClick={() => resize(1)}>×2</DeckButton>
      </div>
      <div className="deck-cluster deck-jump" role="group" aria-label={`Beat jump, deck ${letter}`}>
        <DeckButton label={`Jump back ${beatsLabel(view.jumpBeats)} beats, deck ${letter}`} command="deck.beat_jump" params={{ deck, beats: -view.jumpBeats }} reason={gridless} onClick={() => jump(-1)}>
          <Icon name="back" size={15} />
        </DeckButton>
        <select
          className="studio-input deck-select deck-num"
          aria-label={`Beat jump size, deck ${letter}`}
          data-hint={`Beat jump size, deck ${letter}`}
          value={view.jumpBeats}
          disabled={Boolean(gridless)}
          onChange={(event) => setView({ jumpBeats: Number(event.target.value) })}
        >
          {JUMP_SIZES.map((size) => <option key={size} value={size}>{beatsLabel(size)}</option>)}
        </select>
        <DeckButton label={`Jump forward ${beatsLabel(view.jumpBeats)} beats, deck ${letter}`} command="deck.beat_jump" params={{ deck, beats: view.jumpBeats }} reason={gridless} onClick={() => jump(1)}>
          <Icon name="forward" size={15} />
        </DeckButton>
      </div>
    </div>
  );
}
