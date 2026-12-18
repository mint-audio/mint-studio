import type { DeckId } from "../../bridge/engine";
import { DECK_LETTER } from "../../components/format";
import { Icon } from "../../components/Icon";
import type { DeckSlot } from "../../state/studio";
import { DeckButton } from "./DeckButton";
import { JUMP_SIZES, LOOP_SIZES, beatsLabel } from "./deckModel";
import { useDeckView } from "./deckView";
import { useDeckRun } from "./useDeckData";

const step = (sizes: readonly number[], value: number, by: 1 | -1) => {
  const at = sizes.findIndex((size) => size >= value - 1e-9);
  const from = at < 0 ? sizes.length - 1 : at;
  return sizes[Math.max(0, Math.min(sizes.length - 1, from + by))]!;
};

/** Loop (size, on, halve, double, move) and beat jump with its size (DESIGN.md, Deck). Beat features need a grid. */
export function DeckLoops({ deck, slot, gridless }: { deck: DeckId; slot: DeckSlot; gridless: string | null }) {
  const run = useDeckRun(deck);
  const [view, setView] = useDeckView(deck);
  const letter = DECK_LETTER[deck];
  const loop = slot.transport.loop;
  const length = loop ? loop.endBeat - loop.startBeat : view.loopBeats;
  const resize = (by: 1 | -1) => {
    setView({ loopBeats: step(LOOP_SIZES, length, by) });
    if (loop) void run(by === 1 ? "deck.loop.double" : "deck.loop.halve", { deck });
  };
  const jump = (sign: 1 | -1) => void run("deck.beat_jump", { deck, beats: sign * view.jumpBeats });

  return (
    <>
      <div className="deck-cluster" role="group" aria-label={`Loop, deck ${letter}`}>
        <DeckButton label={`Halve loop, deck ${letter}`} command="deck.loop.halve" reason={gridless} onClick={() => resize(-1)}>½</DeckButton>
        <DeckButton
          className="deck-loop-main"
          label={loop?.active ? `Exit the ${beatsLabel(length)} beat loop, deck ${letter}` : `Loop ${beatsLabel(length)} beats, deck ${letter}`}
          command="deck.loop.toggle"
          pressed={loop?.active === true}
          reason={gridless}
          onClick={() => void run("deck.loop.toggle", { deck, beats: length })}
        >
          <Icon name="loop" size={15} />
          <span className="deck-num">{beatsLabel(length)}</span>
        </DeckButton>
        <DeckButton label={`Double loop, deck ${letter}`} command="deck.loop.double" reason={gridless} onClick={() => resize(1)}>×2</DeckButton>
      </div>
      <div className="deck-cluster" role="group" aria-label={`Beat jump, deck ${letter}`}>
        <DeckButton label={`Jump back ${beatsLabel(view.jumpBeats)} beats, deck ${letter}`} command="deck.beat_jump" reason={gridless} onClick={() => jump(-1)}>
          <Icon name="back" size={15} />
        </DeckButton>
        <label className="deck-select" data-hint={`Beat jump size, deck ${letter}`}>
          <span className="visually-hidden">Beat jump size, deck {letter}</span>
          <select
            className="studio-input deck-num"
            value={view.jumpBeats}
            disabled={Boolean(gridless)}
            onChange={(event) => setView({ jumpBeats: Number(event.target.value) })}
          >
            {JUMP_SIZES.map((size) => <option key={size} value={size}>{beatsLabel(size)}</option>)}
          </select>
        </label>
        <DeckButton label={`Jump forward ${beatsLabel(view.jumpBeats)} beats, deck ${letter}`} command="deck.beat_jump" reason={gridless} onClick={() => jump(1)}>
          <Icon name="forward" size={15} />
        </DeckButton>
      </div>
    </>
  );
}
