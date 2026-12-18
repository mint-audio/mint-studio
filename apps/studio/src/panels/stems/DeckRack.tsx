import { StateBlock } from "@mint-studio/ui";
import { useMemo, useState } from "react";
import { STEM_NAMES, type DeckId } from "../../bridge/engine";
import { DECK_LETTER, STEM_LABEL } from "../../components/format";
import { useServices, useStudio } from "../../services";
import { useFxSlot } from "../effects/useFxSlot";
import { etaText, providerLabel, rackView, runText, type RackSlot, type RackView, type SplitBlock, type SplitProgress } from "./rackModel";
import { StemRow } from "./StemRow";
import { useMixSplit, type MixSplit } from "./useMixSplit";

const percent = (fraction: number) => `${Math.round(fraction * 100)}%`;

/** The deck slot fields the rack reads, picked one by one so position updates do not redraw it. */
function useRackSlot(deck: DeckId): RackSlot {
  const stage = useStudio((state) => state.decks[deck].stage);
  const failure = useStudio((state) => state.decks[deck].failure);
  const run = useStudio((state) => state.decks[deck].run);
  const jobId = useStudio((state) => state.decks[deck].jobId);
  const splitStage = useStudio((state) => state.decks[deck].splitStage);
  const splitFraction = useStudio((state) => state.decks[deck].splitFraction);
  const etaSeconds = useStudio((state) => state.decks[deck].etaSeconds);
  const cached = useStudio((state) => state.decks[deck].cached);
  const hasStems = useStudio((state) => state.decks[deck].transport.stems !== null);
  return useMemo(
    () => ({ stage, failure, run, jobId, splitStage, splitFraction, etaSeconds, cached, hasStems }),
    [stage, failure, run, jobId, splitStage, splitFraction, etaSeconds, cached, hasStems],
  );
}

/** The header's status, in words with an icon (colour is never the only signal). */
function statusOf(view: RackView): { readonly text: string; readonly tone: "muted" | "accent" | "danger" | "busy" } {
  switch (view.kind) {
    case "empty": return { text: "Empty", tone: "muted" };
    case "loading": return { text: "Loading", tone: "busy" };
    case "splitting": return { text: `Splitting ${percent(view.split.fraction)}`, tone: "busy" };
    case "unavailable": return { text: "Unavailable", tone: "muted" };
    case "failed": return { text: "Failed", tone: "danger" };
    case "mix": return { text: view.split ? `Full mix · splitting ${percent(view.split.fraction)}` : "Full mix", tone: view.split ? "busy" : "muted" };
    case "stems": return { text: view.cached ? "Stems · cached" : view.run ? `Stems · ${providerLabel(view.run.provider)}` : "Stems", tone: "accent" };
  }
}

/** What screen readers hear when the deck's stems change state (not every percent). */
function announcementOf(view: RackView, letter: string): string {
  switch (view.kind) {
    case "empty": return "";
    case "loading": return `Deck ${letter}: loading.`;
    case "splitting": return `Deck ${letter}: splitting stems.`;
    case "unavailable": return `Deck ${letter}: stems unavailable.`;
    case "failed": return `Deck ${letter}: stems failed.`;
    case "mix": return `Deck ${letter} plays the full mix.`;
    case "stems": return `Deck ${letter} plays its stems.`;
  }
}

function SplitMeter({ split, title }: { split: SplitProgress; title: string }) {
  const details = [split.stage, etaText(split.etaSeconds), runText(split.run)].filter(Boolean).join(" · ");
  return (
    <div className="rack-split">
      <p className="rack-split-title">{title} <span className="rack-split-percent">{percent(split.fraction)}</span></p>
      <div className="studio-progress" role="progressbar" aria-label={title} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(split.fraction * 100)} aria-valuetext={`${percent(split.fraction)}, ${details}`}>
        <div className="studio-progress-bar" style={{ width: `${split.fraction * 100}%` }} />
      </div>
      <p className="rack-split-detail">{details}</p>
    </div>
  );
}

function SkeletonRows() {
  return (
    <ul className="rack-rows" aria-hidden="true">
      {STEM_NAMES.map((stem) => (
        <li key={stem} className="rack-row rack-row-skeleton" data-stem={stem}>
          <span className="rack-row-name"><span className="rack-row-label">{STEM_LABEL[stem]}</span></span>
          <span className="studio-skeleton studio-skeleton-line" />
        </li>
      ))}
    </ul>
  );
}

function OpenSetup() {
  const { commands } = useServices();
  return <button type="button" className="studio-button" onClick={() => void commands.run("view.panel.open", { panel: "setup" })}>Open Setup</button>;
}

/** The banner of a deck that plays its full mix: the split's progress, the switch to stems, or what keeps it from splitting. */
function MixBanner({ deck, view, split, block }: { deck: DeckId; view: Extract<RackView, { kind: "mix" }>; split: MixSplit; block: SplitBlock }) {
  const playing = useStudio((state) => state.decks[deck].transport.playing);
  const hasTrack = useStudio((state) => state.decks[deck].track !== null && state.decks[deck].pluginId !== null);
  const letter = DECK_LETTER[deck]!;
  if (view.split) {
    return (
      <div className="rack-banner" data-tone="busy">
        <p className="rack-banner-title">Playing the full mix while its stems split</p>
        <SplitMeter split={view.split} title={`Splitting stems for deck ${letter}`} />
      </div>
    );
  }
  if (split.done) {
    const why = playing ? `Pause deck ${letter} to switch: audio is never swapped under a playing deck.` : null;
    return (
      <div className="rack-banner" data-tone="accent">
        <p className="rack-banner-title">Stems are ready</p>
        <p className="rack-banner-detail">{why ?? `Deck ${letter} is paused: switching loads its stems now.`}</p>
        <button type="button" className="studio-button studio-button-primary" aria-disabled={why !== null || undefined} data-hint={why ?? `Load deck ${letter} again from its stems`} onClick={() => { if (!why) split.switchToStems(); }}>
          Switch to stems
        </button>
      </div>
    );
  }
  if (split.error) {
    return (
      <StateBlock kind="failed" title={`Deck ${letter} stems could not be split`} detail={`${split.error} The deck keeps playing its full mix.`}>
        <button type="button" className="studio-button" onClick={split.start}>Retry split</button>
      </StateBlock>
    );
  }
  if (block) {
    return (
      <StateBlock kind="unavailable" title="Playing the full mix: stems unavailable" detail={`${block} Install a model or choose an accelerator in Setup.`}>
        <OpenSetup />
      </StateBlock>
    );
  }
  return (
    <div className="rack-banner">
      <p className="rack-banner-title">Playing the full mix</p>
      <p className="rack-banner-detail">This song has no stems yet. Split it to control vocals, drums, bass and music apart; the deck keeps playing meanwhile.</p>
      <button type="button" className="studio-button" disabled={!hasTrack || block === null} data-hint={hasTrack ? "Split the song into stems" : "The deck has no source song to split"} onClick={split.start}>Split stems</button>
    </div>
  );
}

export function DeckRack({ deck, block }: { deck: DeckId; block: SplitBlock }) {
  const { studio } = useServices();
  const slot = useRackSlot(deck);
  const title = useStudio((state) => state.decks[deck].track?.title ?? null);
  const artist = useStudio((state) => state.decks[deck].track?.artist ?? null);
  const hasCatalog = useStudio((state) => state.fx.catalog !== null);
  const fxSupported = useStudio((state) => state.features.includes("fx_catalog"));
  const split = useMixSplit(deck);
  const slots = [useFxSlot({ kind: "deck", deck, slot: 1 }), useFxSlot({ kind: "deck", deck, slot: 2 }), useFxSlot({ kind: "deck", deck, slot: 3 }), useFxSlot({ kind: "deck", deck, slot: 4 })];
  const [refusal, setRefusal] = useState<string | null>(null);
  const letter = DECK_LETTER[deck]!;
  const view = rackView(slot, block, split.progress);
  const status = statusOf(view);

  const routeLock = !fxSupported ? "This engine does not support effects (no fx_catalog)"
    : !hasCatalog ? "Effects are still loading"
    : view.kind === "mix" ? "This deck plays its full mix, so effects take all of it"
    : null;

  const body = () => {
    switch (view.kind) {
      case "empty":
        return null;
      case "loading":
        return (
          <div role="status" aria-label={`Loading deck ${letter}`}>
            <SkeletonRows />
          </div>
        );
      case "splitting":
        return (
          <>
            <div className="rack-banner" data-tone="busy">
              <SplitMeter split={view.split} title={`Splitting stems for deck ${letter}`} />
            </div>
            <SkeletonRows />
          </>
        );
      case "unavailable":
        return (
          <StateBlock kind="unavailable" title="Stems unavailable" detail={`${view.reason} Install a model or choose an accelerator in Setup.`}>
            <OpenSetup />
          </StateBlock>
        );
      case "failed": {
        const accelerator = runText(view.run);
        return (
          <StateBlock kind="failed" title={`${view.failure.component} could not prepare deck ${letter}`} detail={`${view.failure.message}${accelerator ? ` Accelerator: ${accelerator}.` : ""}`}>
            <button type="button" className="studio-button" onClick={() => void studio.retryLoad(deck)}>Retry</button>
          </StateBlock>
        );
      }
      case "mix":
      case "stems":
        return (
          <>
            {view.kind === "mix" ? <MixBanner deck={deck} view={view} split={split} block={block} /> : null}
            <div className="rack-row rack-cols" aria-hidden="true">
              <span>Stem</span><span>Level</span><span className="rack-cols-toggles" /><span className="rack-cols-fx">Effect slots</span>
            </div>
            <ul className="rack-rows">
              {STEM_NAMES.map((stem) => (
                <StemRow
                  key={stem} deck={deck} stem={stem} slots={slots} routeLock={routeLock} onRefusal={setRefusal}
                  locked={view.kind === "mix" ? `Deck ${letter} plays its full mix: split its stems to control them` : null}
                />
              ))}
            </ul>
          </>
        );
    }
  };

  const accelerator = view.kind === "stems" && !view.cached ? runText(view.run) : null;
  const statusTitle = accelerator ? `Split on ${accelerator}` : undefined;
  return (
    <section className="rack-deck" aria-labelledby={`rack-deck-${deck}`} data-view={view.kind}>
      <header className="rack-head">
        <span className="deck-chip" data-deck={deck} aria-hidden="true">{letter}</span>
        <h3 className="rack-title" id={`rack-deck-${deck}`} title={title ? `${title}${artist ? ` · ${artist}` : ""}` : undefined}>
          <span className="visually-hidden">Deck {letter}: </span>
          <span className="rack-title-text">{title ?? `Load a song on deck ${letter}`}</span>
          {artist ? <span className="rack-title-artist">{artist}</span> : null}
        </h3>
        <span className="rack-status" data-tone={status.tone} title={statusTitle}>
          <span className="rack-status-icon" aria-hidden="true">{view.kind === "empty" ? "∅" : status.tone === "danger" ? "⚠" : status.tone === "busy" ? "◌" : status.tone === "accent" ? "●" : "○"}</span>
          {status.text}
          {statusTitle ? <span className="visually-hidden">, split on {accelerator}</span> : null}
        </span>
      </header>
      <p className="visually-hidden" aria-live="polite">{announcementOf(view, letter)}</p>
      {body()}
      {view.kind === "empty" ? null : <p className="rack-refusal" role={refusal ? "alert" : undefined}>{refusal ?? ""}</p>}
    </section>
  );
}
