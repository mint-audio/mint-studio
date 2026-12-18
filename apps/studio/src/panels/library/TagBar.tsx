import { useLayoutEffect, useRef, useState, type FocusEvent, type KeyboardEvent, type WheelEvent } from "react";
import { TRACK_COLOURS, type FacetField, type FacetValue, type TagCatalog, type TrackColour, type Uid } from "../../bridge/library";
import { COLOUR_NAME, Swatch } from "./cells";
import { keyText, type KeyNotation } from "./keys";
import { NEXT_TAG_MODE, type TagMode } from "./model";
import { Popover } from "./Popover";
import { parseKey } from "./search";

const MODE_WORDS: Readonly<Record<TagMode, string>> = { any: "any", all: "all", none: "none" };
const MODE_MARK: Readonly<Record<TagMode, string>> = { any: "+", all: "&", none: "−" };

export interface FacetChoice {
  readonly bpms: readonly number[];
  readonly keys: readonly string[];
  readonly colours: readonly TrackColour[];
}

export interface TagBarProps {
  readonly catalog: TagCatalog | null;
  readonly tags: Readonly<Record<Uid, TagMode>>;
  readonly onTags: (tags: Readonly<Record<Uid, TagMode>>) => void;
  /** The master deck, for the key and tempo facets ("deck A"); null when no deck is loaded. */
  readonly against: string | null;
  /** Whether the master deck's key and tempo are known (a loaded deck may have neither yet). */
  readonly keyKnown: boolean;
  readonly bpmKnown: boolean;
  readonly keyFits: boolean;
  readonly bpmNear: boolean;
  readonly onKeyFits: (on: boolean) => void;
  readonly onBpmNear: (on: boolean) => void;
  /** The first page's facets (docs/library.md, Facets). */
  readonly facets: Partial<Readonly<Record<FacetField, readonly FacetValue[]>>>;
  readonly chosen: FacetChoice;
  readonly onChosen: (chosen: FacetChoice) => void;
  readonly notation: KeyNotation;
  /** Booth: the large variant. */
  readonly large?: boolean;
}

type FacetKind = "key" | "bpm" | "colour";
const FACET_LABEL: Readonly<Record<FacetKind, string>> = { key: "Key", bpm: "BPM", colour: "Colour" };

/** Camelot order: 1A, 1B, 2A, … */
const camelotOrder = (text: string) => Number.parseInt(text, 10) * 2 + (text.endsWith("B") ? 1 : 0);

/**
 * The filter line (DESIGN.md, Library: search and filters): chips for "key fits" and "tempo near" the master deck, facet choosers for key,
 * BPM and colour from the first page's facets, then tag chips by category, each cycling any → all → none → off on a click. Every chip
 * says its state in text, not colour alone. The strip scrolls sideways (the wheel scrolls it too); "Clear" keeps its place at the end.
 */
export function TagBar({ catalog, tags, onTags, against, keyKnown, bpmKnown, keyFits, bpmNear, onKeyFits, onBpmNear, facets, chosen, onChosen, notation, large }: TagBarProps) {
  const [open, setOpen] = useState<{ kind: FacetKind; anchor: HTMLElement } | null>(null);
  const strip = useRef<HTMLDivElement>(null);
  const categories = catalog?.categories.filter((category) => category.tags.length > 0) ?? [];
  const active = Object.keys(tags).length + (keyFits ? 1 : 0) + (bpmNear ? 1 : 0) + chosen.colours.length + chosen.bpms.length + chosen.keys.length;
  const count = (kind: FacetKind) => (kind === "key" ? chosen.keys : kind === "bpm" ? chosen.bpms : chosen.colours).length;
  const summary = (kind: FacetKind): string => {
    if (kind === "key") return chosen.keys.map((text) => keyText(parseKey(text), notation) || text).join(", ");
    if (kind === "bpm") return chosen.bpms.join(", ");
    return chosen.colours.map((colour) => COLOUR_NAME[colour]).join(", ");
  };

  const onWheel = (event: WheelEvent<HTMLDivElement>) => {
    if (Math.abs(event.deltaY) > Math.abs(event.deltaX) && strip.current) strip.current.scrollLeft += event.deltaY;
  };

  // One Tab stop for the whole strip (roving tabindex): arrows move between chips, Home and End go to the ends, Space toggles.
  const rove = useRef(0);
  const chips = () => [...(strip.current?.querySelectorAll<HTMLButtonElement>("button") ?? [])].filter((button) => !button.disabled);
  useLayoutEffect(() => {
    const list = chips();
    rove.current = Math.min(rove.current, Math.max(0, list.length - 1));
    list.forEach((button, at) => { button.tabIndex = at === rove.current ? 0 : -1; });
  });
  const onFocus = (event: FocusEvent<HTMLDivElement>) => {
    const list = chips();
    const target: EventTarget = event.target;
    const at = list.findIndex((button) => button === target);
    if (at < 0) return;
    rove.current = at;
    list.forEach((button, index) => { button.tabIndex = index === at ? 0 : -1; });
  };
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const list = chips();
    const at = list.indexOf(document.activeElement as HTMLButtonElement);
    if (at < 0) return;
    const to = event.key === "ArrowRight" ? at + 1 : event.key === "ArrowLeft" ? at - 1 : event.key === "Home" ? 0 : event.key === "End" ? list.length - 1 : null;
    if (to === null) return;
    event.preventDefault();
    const next = list[Math.max(0, Math.min(list.length - 1, to))]!;
    // Only the strip scrolls, and only as far as the chip needs: the others keep their place.
    next.focus({ preventScroll: true });
    // Home and End show the strip's ends (chips that cannot take focus included); an arrow scrolls just enough.
    if (strip.current && (event.key === "Home" || event.key === "End")) strip.current.scrollLeft = event.key === "Home" ? 0 : strip.current.scrollWidth;
    else next.scrollIntoView?.({ block: "nearest", inline: "nearest" });
  };

  const facetButton = (kind: FacetKind) => {
    const n = count(kind);
    return (
      <button
        type="button"
        className="lib-chip lib-chip-facet"
        aria-haspopup="true"
        aria-expanded={open?.kind === kind}
        data-chosen={n > 0 || undefined}
        aria-label={`${FACET_LABEL[kind]} filter: ${n > 0 ? summary(kind) : "any"}`}
        title={n > 0 ? `${FACET_LABEL[kind]}: ${summary(kind)}` : `Filter by ${FACET_LABEL[kind].toLowerCase()}`}
        onClick={(event) => setOpen(open?.kind === kind ? null : { kind, anchor: event.currentTarget })}
      >
        <span>{FACET_LABEL[kind]}</span>
        {n > 0 ? <span className="lib-chip-value">{n === 1 ? summary(kind) : n}</span> : null}
        <span className="lib-chip-caret" aria-hidden="true">▾</span>
      </button>
    );
  };

  return (
    <div className="lib-tagbar-wrap" data-large={large || undefined}>
      <div ref={strip} className="lib-tagbar" role="toolbar" aria-label="Filters" aria-orientation="horizontal" onWheel={onWheel} onFocus={onFocus} onKeyDown={onKeyDown}>
        <div className="lib-tagbar-group" role="group" aria-label="Fits the master deck">
          <FitChip mark="±" label="Key fits" against={against} known={keyKnown} on={keyFits} onToggle={onKeyFits}
            fits={`Keys that mix with ${against ?? "the master deck"}`} unknown={`${capital(against)} has no key yet`} empty="Load a deck to filter by its key" />
          <FitChip mark="≈" label="BPM near" against={against} known={bpmKnown} on={bpmNear} onToggle={onBpmNear}
            fits={`Within 6% of ${against ?? "the master deck"}'s tempo, or half or double`} unknown={`${capital(against)} has no tempo yet`} empty="Load a deck to filter by its tempo" />
        </div>
        <div className="lib-tagbar-group" role="group" aria-label="Facets">
          {facetButton("key")}
          {facetButton("bpm")}
          {facetButton("colour")}
        </div>
        {categories.map((category) => (
          <div key={category.uid} className="lib-tagbar-group" role="group" aria-label={category.name}>
            <span className="lib-tagbar-label" aria-hidden="true">{category.name}</span>
            {category.tags.map((tag) => {
              const mode = tags[tag.uid];
              return (
                <button
                  key={tag.uid}
                  type="button"
                  className="lib-chip"
                  data-mode={mode}
                  aria-label={`${category.name}: ${tag.name}, ${mode ? `filter ${MODE_WORDS[mode]}` : "off"}`}
                  title={`${tag.name}: click to cycle any, all, none, off`}
                  onClick={() => {
                    const next = NEXT_TAG_MODE[mode ?? "off"];
                    const rest = { ...tags };
                    delete rest[tag.uid];
                    onTags(next === "off" ? rest : { ...rest, [tag.uid]: next });
                  }}
                >
                  {mode ? <span className="lib-chip-mode" aria-hidden="true">{MODE_MARK[mode]}</span> : null}
                  {tag.name}
                </button>
              );
            })}
          </div>
        ))}
      </div>
      <button type="button" className="lib-chip lib-chip-clear" disabled={active === 0}
        aria-label={active > 0 ? `Clear ${active} ${active === 1 ? "filter" : "filters"}` : "Clear filters"}
        onClick={() => { onTags({}); onKeyFits(false); onBpmNear(false); onChosen({ bpms: [], keys: [], colours: [] }); }}>
        {active > 0 ? `Clear ${active}` : "Clear"}
      </button>
      {open ? (
        <Popover anchor={open.anchor} label={`${FACET_LABEL[open.kind]} filter`} onClose={() => setOpen(null)} className="lib-facet-popover">
          <FacetList kind={open.kind} facets={facets} chosen={chosen} onChosen={onChosen} notation={notation} large={large} />
        </Popover>
      ) : null}
    </div>
  );
}

const capital = (text: string | null) => (text ? `${text[0]!.toUpperCase()}${text.slice(1)}` : "The master deck");

/**
 * "Key fits deck A" or "BPM near deck A": a toggle while the deck's key or tempo is known. A loaded deck without one says so on the chip
 * (unavailable, not silently doing nothing); a chip left on keeps its place and can still be turned off.
 */
function FitChip({ mark, label, against, known, on, onToggle, fits, unknown, empty }: {
  mark: string; label: string; against: string | null; known: boolean; on: boolean; onToggle: (on: boolean) => void; fits: string; unknown: string; empty: string;
}) {
  const usable = against !== null && known;
  return (
    <button type="button" className="lib-chip" aria-pressed={on} disabled={!against && !on} aria-disabled={!usable && !on ? true : undefined}
      data-unknown={against !== null && !known ? true : undefined}
      aria-label={`${label} ${against ?? "deck"}${against && !known ? `: ${unknown}` : ""}`}
      title={!against ? empty : known ? fits : unknown}
      onClick={() => { if (usable || on) onToggle(!on); }}>
      <span aria-hidden="true">{mark}</span> {label} {against ?? "deck"}
      {against && !known ? <span className="lib-chip-note" aria-hidden="true">· no {label.startsWith("Key") ? "key" : "tempo"} yet</span> : null}
    </button>
  );
}

/** One choice in a facet list. */
interface FacetOption {
  readonly id: string;
  readonly name: string;
  readonly count: number;
  readonly label: string;
  readonly on: boolean;
  readonly toggle: () => void;
  readonly swatch?: TrackColour;
}

/**
 * A multi-select listbox laid out as a grid of `columns`: one Tab stop, arrows move (Up and Down by a row), Home and End go to the ends,
 * Space or Enter toggles. Each option says its value, its count and whether it is chosen.
 */
function FacetOptions({ label, kind, options, columns, large }: { label: string; kind: FacetKind; options: readonly FacetOption[]; columns: number; large: boolean | undefined }) {
  const first = Math.max(0, options.findIndex((option) => option.on));
  const [focus, setFocus] = useState(first);
  const box = useRef<HTMLDivElement>(null);
  const at = Math.min(focus, options.length - 1);
  const go = (to: number) => {
    const next = Math.max(0, Math.min(options.length - 1, to));
    setFocus(next);
    box.current?.querySelectorAll<HTMLElement>("[role=option]")[next]?.focus();
  };
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const moves: Readonly<Record<string, number>> = { ArrowRight: at + 1, ArrowLeft: at - 1, ArrowDown: at + columns, ArrowUp: at - columns, Home: 0, End: options.length - 1 };
    if (event.key in moves) {
      event.preventDefault();
      go(moves[event.key]!);
    } else if (event.key === " " || event.key === "Enter") {
      event.preventDefault();
      options[at]?.toggle();
    }
  };
  return (
    <div ref={box} className="lib-facet-grid" data-kind={kind} role="listbox" aria-label={label} aria-multiselectable="true" onKeyDown={onKeyDown}>
      {options.map((option, index) => (
        <div key={option.id} role="option" className="lib-facet" aria-selected={option.on} aria-label={option.label} data-large={large || undefined}
          aria-posinset={index + 1} aria-setsize={options.length} tabIndex={index === at ? 0 : -1}
          onFocus={() => setFocus(index)} onClick={() => { setFocus(index); option.toggle(); }}>
          {option.swatch ? <Swatch colour={option.swatch} /> : null}
          <span className="lib-facet-name">{option.name}</span>
          <span className="lib-facet-count">{option.count.toLocaleString()}</span>
        </div>
      ))}
    </div>
  );
}

/** One facet's values with their counts, in wheel order for key and tempo order for BPM; chosen values stay listed. */
function FacetList({ kind, facets, chosen, onChosen, notation, large }: {
  kind: FacetKind; facets: TagBarProps["facets"]; chosen: FacetChoice; onChosen: (chosen: FacetChoice) => void; notation: KeyNotation; large: boolean | undefined;
}) {
  const counts = new Map((facets[kind] ?? []).filter((facet) => facet.value !== null).map((facet) => [String(facet.value), facet.count]));
  const unknown = (facets[kind] ?? []).find((facet) => facet.value === null)?.count ?? 0;
  if (kind === "colour") {
    const values = TRACK_COLOURS.filter((colour) => counts.has(colour) || chosen.colours.includes(colour));
    if (values.length === 0) return <p className="lib-popover-note">No track in this view has a colour.</p>;
    const options = values.map((colour): FacetOption => {
      const on = chosen.colours.includes(colour);
      const count = counts.get(colour) ?? 0;
      return {
        id: colour, name: COLOUR_NAME[colour], count, label: `${COLOUR_NAME[colour]}, ${count.toLocaleString()} tracks`, on, swatch: colour,
        toggle: () => onChosen({ ...chosen, colours: on ? chosen.colours.filter((one) => one !== colour) : [...chosen.colours, colour] }),
      };
    });
    return <FacetOptions label="Colours" kind={kind} options={options} columns={2} large={large} />;
  }
  const raw = kind === "key" ? chosen.keys : chosen.bpms.map(String);
  const values = [...new Set([...counts.keys(), ...raw])];
  if (kind === "key") values.sort((a, b) => camelotOrder(a) - camelotOrder(b));
  else values.sort((a, b) => Number(a) - Number(b));
  if (values.length === 0) return <p className="lib-popover-note">No track in this view has {kind === "key" ? "a key" : "a tempo"} yet: analyse them first.</p>;
  const options = values.map((value): FacetOption => {
    const on = raw.includes(value);
    const name = kind === "key" ? keyText(parseKey(value), notation) || value : value;
    const count = counts.get(value) ?? 0;
    const toggle = () => {
      if (kind === "key") onChosen({ ...chosen, keys: on ? chosen.keys.filter((one) => one !== value) : [...chosen.keys, value] });
      else {
        const bpm = Number(value);
        onChosen({ ...chosen, bpms: on ? chosen.bpms.filter((one) => one !== bpm) : [...chosen.bpms, bpm] });
      }
    };
    return { id: value, name, count, label: `${kind === "key" ? `Key ${name}` : `${name} BPM`}, ${count.toLocaleString()} tracks`, on, toggle };
  });
  return (
    <div className="lib-facet-panel">
      <FacetOptions label={kind === "key" ? "Keys" : "Tempos"} kind={kind} options={options} columns={4} large={large} />
      {unknown > 0 ? <p className="lib-popover-note">{unknown.toLocaleString()} without {kind === "key" ? "a key" : "a tempo"}</p> : null}
      {raw.length > 0 ? (
        <button type="button" className="studio-button studio-button-ghost lib-facet-clear" onClick={() => onChosen(kind === "key" ? { ...chosen, keys: [] } : { ...chosen, bpms: [] })}>
          Any {kind === "key" ? "key" : "tempo"}
        </button>
      ) : null}
    </div>
  );
}
