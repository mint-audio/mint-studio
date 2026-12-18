import { Skeleton, StateBlock } from "@mint-studio/ui";
import { useEffect, useState } from "react";
import { STEM_NAMES, type DeckId } from "../../bridge/engine";
import type { Accelerator } from "../../bridge/host";
import { DECK_LETTER, STEM_LABEL } from "../../components/format";
import { Meter } from "../../components/Meter";
import { PanelBody } from "../../components/PanelBody";
import { KillButton, StemFader, useStemControl } from "../../components/StemControls";
import { useServices, useStore, useStudio } from "../../services";
import { useVisibleDecks } from "../../workspace/useProfile";

function useAccelerators(): readonly Accelerator[] | null {
  const { host } = useServices();
  const [list, setList] = useState<readonly Accelerator[] | null>(null);
  useEffect(() => {
    let live = true;
    host.accelerators().then((next) => live && setList(next), () => live && setList([]));
    return () => { live = false; };
  }, [host]);
  return list;
}

function StemRow({ deck, stem }: { deck: DeckId; stem: (typeof STEM_NAMES)[number] }) {
  const { studio } = useServices();
  const { solo, setSolo } = useStemControl(deck, stem);
  const peak = useStore(studio.meter, (frame) => frame?.decks[deck]?.stems[stem]);
  const letter = DECK_LETTER[deck]!;
  return (
    <li className="stem-row" style={{ borderLeftColor: `var(--studio-stem-${stem})` }}>
      <span className="stem-name">{STEM_LABEL[stem]}</span>
      <StemFader deck={deck} stem={stem} orientation="horizontal" disabled={false} />
      <Meter peak={peak} color={`--studio-stem-${stem}`} vertical={false} />
      <KillButton deck={deck} stem={stem} disabled={false} />
      <button type="button" className="studio-button" aria-pressed={solo} aria-label={`Solo ${STEM_LABEL[stem]}, deck ${letter}`} onClick={() => setSolo(!solo)}>Solo</button>
      <button type="button" className="studio-button" disabled aria-label={`Effect slot for ${STEM_LABEL[stem]}, deck ${letter}: unavailable, no effect plugin is running`}>FX</button>
    </li>
  );
}

function DeckRack({ deck, accelerators }: { deck: DeckId; accelerators: readonly Accelerator[] | null }) {
  const { studio } = useServices();
  const slot = useStudio((state) => state.decks[deck]);
  const letter = DECK_LETTER[deck]!;
  const noAccelerator = accelerators !== null && !accelerators.some((one) => one.state !== "unavailable");
  const body = () => {
    if (noAccelerator && slot.stage !== "ready") return <StateBlock kind="unavailable" title="No stem accelerator" detail="Neither a GPU nor the CPU runtime can run the stem model. See Settings, Stem acceleration." />;
    switch (slot.stage) {
      case "empty":
        return <StateBlock kind="empty" title="No stems yet" detail="Load a song on this deck. Its stems are split once and kept in the cache." />;
      case "preparing":
        return (
          <div>
            <StateBlock kind="pending" title={`Splitting stems for ${slot.track?.title ?? "the song"}`} progress={slot.jobId ? slot.splitFraction * 100 : undefined} detail={slot.run ? `${slot.run.provider.toUpperCase()} · ${slot.run.device}${slot.run.fallbackFrom ? ` (fell back: ${slot.run.fallbackFrom})` : ""}` : undefined} />
            <ul className="stem-rows" aria-hidden="true">{STEM_NAMES.map((stem) => <li key={stem} className="stem-row"><span className="studio-skeleton studio-skeleton-line" /></li>)}</ul>
          </div>
        );
      case "loading":
        return <Skeleton label={`Loading deck ${letter}`} lines={4} />;
      case "failed":
        return (
          <StateBlock kind="failed" title={`${slot.failure?.component ?? "Stems"} could not split the song`} detail={`${slot.failure?.message ?? ""}${slot.run ? ` Accelerator: ${slot.run.provider.toUpperCase()}.` : ""}`.trim()}>
            <button type="button" className="studio-button" onClick={() => void studio.retryLoad(deck)}>Retry</button>
          </StateBlock>
        );
      case "ready":
        return <ul className="stem-rows">{STEM_NAMES.map((stem) => <StemRow key={stem} deck={deck} stem={stem} />)}</ul>;
    }
  };
  return (
    <section className="rack-deck" aria-label={`Deck ${letter} stems`}>
      <h3 className="rack-title">Deck {letter}{slot.track ? ` · ${slot.track.title}` : ""}</h3>
      {body()}
    </section>
  );
}

export function StemRackPanel() {
  const accelerators = useAccelerators();
  const decks = useVisibleDecks();
  return (
    <PanelBody label="Stem rack" className="rack">
      {decks.map((deck) => <DeckRack key={deck} deck={deck} accelerators={accelerators} />)}
    </PanelBody>
  );
}
