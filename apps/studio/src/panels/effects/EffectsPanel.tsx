import { StateBlock } from "@mint-studio/ui";
import { useEffect, useState, type KeyboardEvent, type ReactNode } from "react";
import type { DeckId } from "../../bridge/engine";
import { EngineGate } from "../../components/EngineGate";
import { DECK_LETTER } from "../../components/format";
import { Icon } from "../../components/Icon";
import { PanelBody } from "../../components/PanelBody";
import { useServices, useStore, useStudio } from "../../services";
import { FX_SLOTS, fxPrefix, MASTER_FX_SLOTS } from "../../state/fx";
import { useVisibleDecks, useWorkspaceMode } from "../../workspace/useProfile";
import { boothDeck, boothFocusStore, type ShownSlot } from "./boothFocus";
import { SlotCard, SlotChooser, useRoving } from "./FxSlot";
import { slotKey, useFxSlot, type SlotModel, type SlotTarget } from "./useFxSlot";

/** Layout-matching skeleton while the catalog is on its way: one slot card per slot of the first deck. */
function CatalogPending() {
  return (
    <div className="fx-pending">
      <StateBlock kind="pending" title="Asking the engine for its effects" detail="The slots appear when the effect catalog arrives." />
      <div className="fx-slots" aria-hidden="true">
        {FX_SLOTS.map((slot) => (
          <div key={slot} className="fx-slot fx-slot-skeleton">
            <span className="studio-skeleton studio-skeleton-line" />
            <span className="studio-skeleton studio-skeleton-line" />
            <span className="studio-skeleton studio-skeleton-line" />
          </div>
        ))}
      </div>
    </div>
  );
}

/** Pending until `fx.catalog`, unavailable without feature `fx_catalog`, empty when the catalog lists no unit (DESIGN.md, Effects). */
function CatalogGate({ children }: { children: ReactNode }) {
  const supported = useStudio((state) => state.features.includes("fx_catalog"));
  const catalog = useStudio((state) => state.fx.catalog);
  if (!supported) {
    return <StateBlock kind="unavailable" title="This engine does not support effects" detail="It lists no effect catalog (feature fx_catalog). An engine with protocol 1.2 or later brings the effect slots." />;
  }
  if (catalog === null) return <CatalogPending />;
  if (catalog.length === 0) return <StateBlock kind="empty" title="The engine has no effect units" detail="Its effect catalog is empty. Install an effect plugin, then reconnect the engine." />;
  return <>{children}</>;
}

function StudioSlotFor({ target }: { target: SlotTarget }) {
  return <SlotCard model={useFxSlot(target)} booth={false} />;
}

function DeckSection({ deck }: { deck: DeckId }) {
  const title = useStudio((state) => state.decks[deck].track?.title ?? null);
  const letter = DECK_LETTER[deck]!;
  return (
    <section className="fx-group" aria-label={`Deck ${letter} effects`}>
      <h3 className="fx-group-title">
        <span className="deck-chip" data-deck={deck}>{letter}</span>
        <span>Deck {letter}</span>
        <span className="fx-group-track" title={title ?? undefined}>{title ?? "No song"}</span>
      </h3>
      <div className="fx-slots">{FX_SLOTS.map((slot) => <StudioSlotFor key={slot} target={{ kind: "deck", deck, slot }} />)}</div>
    </section>
  );
}

function MasterUnavailable() {
  return <StateBlock kind="unavailable" title="No master effects" detail="This engine has no master effects bus (feature fx_master)." />;
}

function MasterSection() {
  const supported = useStudio((state) => state.features.includes("fx_master"));
  return (
    <section className="fx-group" aria-label="Master effects">
      <h3 className="fx-group-title">
        <span className="fx-master-chip" aria-hidden="true"><Icon name="bolt" size={14} /></span>
        <span>Master</span>
        <span className="fx-group-track">All decks and pads</span>
      </h3>
      {supported ? <div className="fx-slots">{MASTER_FX_SLOTS.map((slot) => <StudioSlotFor key={slot} target={{ kind: "master", slot }} />)}</div> : <MasterUnavailable />}
    </section>
  );
}

/** Studio: every visible deck's four slots, then the two master slots. */
function StudioEffects() {
  const decks = useVisibleDecks();
  return (
    <div className="fx-studio">
      {decks.map((deck) => <DeckSection key={deck} deck={deck} />)}
      <MasterSection />
    </div>
  );
}

const sameShown = (a: ShownSlot, b: SlotTarget) => a.kind === b.kind && a.slot === b.slot;

/** The focused deck's four slots and the two master slots as choosers; the shown slot's card, the same as Studio's but larger, beside them. */
function BoothStrip({ deck }: { deck: DeckId }) {
  const { view } = useServices();
  const focus = boothFocusStore(view);
  const shown = useStore(focus, (state) => state.shown[deck]);
  const master = useStudio((state) => state.features.includes("fx_master"));
  const models: readonly SlotModel[] = [
    useFxSlot({ kind: "deck", deck, slot: 1 }),
    useFxSlot({ kind: "deck", deck, slot: 2 }),
    useFxSlot({ kind: "deck", deck, slot: 3 }),
    useFxSlot({ kind: "deck", deck, slot: 4 }),
    useFxSlot({ kind: "master", slot: 1 }),
    useFxSlot({ kind: "master", slot: 2 }),
  ];
  const rows = master ? models : models.slice(0, 4);
  const roving = useRoving(rows.length, "vertical");
  const current = rows.find((model) => sameShown(shown, model.target)) ?? rows[0]!;
  const show = (target: SlotTarget) => focus.update((state) => ({
    ...state,
    shown: { ...state.shown, [deck]: target.kind === "deck" ? { kind: "deck", slot: target.slot } : { kind: "master", slot: target.slot } },
  }));
  return (
    <div className="fx-booth-body">
      <div className="fx-rows" role="toolbar" aria-orientation="vertical" aria-label={`Slots of deck ${DECK_LETTER[deck]}${master ? " and the master" : ""}`} onKeyDown={roving.onKeyDown}>
        {rows.map((model, index) => <SlotChooser key={slotKey(model.target)} model={model} shown={model === current} onShow={() => show(model.target)} roving={roving.item(index)} />)}
        {master ? null : <p className="fx-booth-note">No master effects: this engine has no master bus.</p>}
      </div>
      <SlotCard model={current} booth />
    </div>
  );
}

const ALL_DECKS: readonly DeckId[] = [1, 2, 3, 4];

/** Keys that only move focus; any other key, or a pointer press, inside the strip is the DJ using that deck's effects. */
const PASSING_KEYS = new Set(["Tab", "Shift", "Control", "Alt", "Meta"]);

/**
 * Booth: deck chips choose whose slots show and focus that deck; until one is chosen the strip follows the master deck. Loading or playing
 * another deck never moves it, and neither does the master moving on while the shown deck has a slot on (an echo-out tail rings there) or
 * once the DJ has used the strip: both keep the strip on that deck as if its chip were chosen. Targets stay 44 px and positions fixed.
 */
function BoothEffects() {
  const { view } = useServices();
  const focus = boothFocusStore(view);
  const decks = useVisibleDecks();
  const chosen = useStore(focus, (state) => state.deck);
  const master = useStudio((state) => state.clock?.masterDeck ?? null);
  const playing = useStudio((state) => ALL_DECKS.filter((one) => state.decks[one].transport.playing).join());
  const sounding = useStudio((state) => ALL_DECKS.filter((one) => FX_SLOTS.some((slot) => state.controls[`${fxPrefix({ deck: one, slot })}.on`] === true)).join());
  const followed = boothDeck(chosen, master, ALL_DECKS.filter((one) => playing.includes(String(one))), decks);
  const [shownBefore, setShownBefore] = useState<DeckId | null>(null);
  const keep = chosen === null && shownBefore !== null && shownBefore !== followed && decks.includes(shownBefore) && sounding.includes(String(shownBefore));
  const deck = keep ? shownBefore : followed;
  const pin = (one: DeckId) => focus.update((state) => (state.deck === null ? { ...state, deck: one } : state));
  useEffect(() => {
    if (keep) focus.update((state) => (state.deck === null ? { ...state, deck } : state));
    setShownBefore(deck);
  }, [keep, deck, focus]);
  const choose = (one: DeckId) => {
    focus.update((state) => ({ ...state, deck: one }));
    view.update((state) => ({ ...state, focusDeck: one }));
  };
  const onKey = (event: KeyboardEvent<HTMLDivElement>) => {
    const step = event.key === "ArrowRight" || event.key === "ArrowDown" ? 1 : event.key === "ArrowLeft" || event.key === "ArrowUp" ? -1 : 0;
    if (step === 0) return;
    event.preventDefault();
    const next = decks[(decks.indexOf(deck) + step + decks.length) % decks.length]!;
    choose(next);
    event.currentTarget.querySelector<HTMLElement>(`[data-deck="${next}"]`)?.focus();
  };
  return (
    <div className="fx-booth">
      <div className="fx-booth-decks" aria-orientation="vertical" role="radiogroup" aria-label="Effects of deck" onKeyDown={onKey}>
        {decks.map((one) => (
          <button
            key={one}
            type="button"
            role="radio"
            className="fx-deck-chip"
            data-deck={one}
            aria-checked={one === deck}
            tabIndex={one === deck ? 0 : -1}
            aria-label={`Deck ${DECK_LETTER[one]}${one === master ? ", master" : ""}`}
            data-hint={`Show deck ${DECK_LETTER[one]}'s effects${chosen === null && one === deck ? " (following the master deck)" : ""}`}
            onClick={() => choose(one)}
          >
            {DECK_LETTER[one]}
            {one === master ? <span className="fx-deck-master" aria-hidden="true">M</span> : null}
          </button>
        ))}
      </div>
      <div
        className="fx-booth-strip"
        onPointerDownCapture={() => pin(deck)}
        onKeyDownCapture={(event) => {
          if (!PASSING_KEYS.has(event.key)) pin(deck);
        }}
      >
        <BoothStrip key={deck} deck={deck} />
      </div>
    </div>
  );
}

export function EffectsPanel() {
  const workspace = useWorkspaceMode();
  return (
    <PanelBody label="Effects" className={`fx fx-in-${workspace}`}>
      <EngineGate what="Effects" needsOutput={false}>
        <CatalogGate>{workspace === "booth" ? <BoothEffects /> : <StudioEffects />}</CatalogGate>
      </EngineGate>
    </PanelBody>
  );
}
