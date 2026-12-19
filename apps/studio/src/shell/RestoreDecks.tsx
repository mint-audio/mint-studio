import { useEffect, useMemo } from "react";
import type { DeckId } from "../bridge/engine";
import { DECK_LETTER } from "../components/format";
import { Icon } from "../components/Icon";
import { useServices, useStore, useStudio } from "../services";
import { DeckRestore } from "./deckRestore";

const letters = (decks: readonly DeckId[]) => decks.map((deck) => DECK_LETTER[deck]).join(", ");

/**
 * While the engine is away, the hint bar says which decks come back when it returns (the DJ may decline); once it is back they are put
 * back by themselves, paused where they were, with the mixer as it was (DESIGN.md, Engine reconnect).
 */
export function RestoreDecks() {
  const { studio } = useServices();
  const restore = useMemo(() => new DeckRestore(studio, (failed, restored) => {
    if (failed.length > 0) studio.fail("Restore decks", `Deck ${letters(failed)} could not be put back where it was. Load it from the library.`);
    if (restored.length > 0) studio.announce(`Deck ${letters(restored)} restored, paused where ${restored.length === 1 ? "it was" : "they were"}. Press play to resume.`);
  }), [studio]);
  useEffect(() => restore.watch(), [restore]);
  const pending = useStore(restore.pending, (decks) => decks);
  const restoring = useStore(restore.restoring, (decks) => decks);
  const connected = useStudio((state) => state.connection === "connected");
  if (restoring.length > 0) {
    return (
      <span className="hint-restore" role="group" aria-label="Restore decks">
        <Icon name="warning" size={14} />
        <span className="hint-restore-text">Engine back · restoring deck {letters(restoring)}</span>
      </span>
    );
  }
  if (pending.length === 0) return null;
  const names = letters(pending.map((one) => one.deck));
  return (
    <span className="hint-restore" role="group" aria-label="Restore decks">
      <Icon name="warning" size={14} />
      <span className="hint-restore-text">{connected ? `Engine back · restoring deck ${names}` : `Engine away · deck ${names} come${pending.length === 1 ? "s" : ""} back paused when it returns`}</span>
      <button type="button" className="hint-dismiss" aria-label="Do not restore the decks" data-hint="Leave the decks empty when the engine returns" onClick={() => restore.dismiss()}><Icon name="x" size={12} /></button>
    </span>
  );
}
