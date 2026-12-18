import { useEffect, useMemo, useState } from "react";
import { DECK_LETTER } from "../components/format";
import { Icon } from "../components/Icon";
import { useServices, useStore, useStudio } from "../services";
import { DeckRestore } from "./deckRestore";

const letters = (decks: readonly number[]) => decks.map((deck) => DECK_LETTER[deck as 1 | 2 | 3 | 4]).join(", ");

/**
 * After the engine connection drops and comes back, the hint bar offers the decks back: "Restore decks A, B" loads them paused at
 * their positions. While the engine is still away it says what it will offer.
 */
export function RestoreDecks() {
  const { studio } = useServices();
  const restore = useMemo(() => new DeckRestore(studio), [studio]);
  useEffect(() => restore.watch(), [restore]);
  const pending = useStore(restore.pending, (decks) => decks);
  const connected = useStudio((state) => state.connection === "connected");
  const [busy, setBusy] = useState(false);
  if (pending.length === 0) return null;
  const names = letters(pending.map((one) => one.deck));
  const run = () => {
    setBusy(true);
    void restore.restore().then((failed) => {
      setBusy(false);
      if (failed.length > 0) studio.fail("Restore decks", `Deck ${letters(failed)} could not be put back where it was. Load it from the library.`);
      else studio.announce(`Deck ${names} restored, paused where ${pending.length === 1 ? "it was" : "they were"}.`);
    });
  };
  return (
    <span className="hint-restore" role="group" aria-label="Restore decks">
      <Icon name="warning" size={14} />
      <span className="hint-restore-text">{connected ? `Engine back · deck ${names} lost ${pending.length === 1 ? "its track" : "their tracks"}` : `Engine away · deck ${names} will be offered back`}</span>
      {connected ? (
        <>
          <button
            type="button" className="hint-restore-button" disabled={busy} data-hint={`Load deck ${names} again, paused where ${pending.length === 1 ? "it was" : "they were"}`}
            onClick={run}
          >{busy ? "Restoring" : "Restore decks"}</button>
          <button type="button" className="hint-dismiss" aria-label="Do not restore the decks" disabled={busy} onClick={() => restore.dismiss()}><Icon name="x" size={12} /></button>
        </>
      ) : null}
    </span>
  );
}
