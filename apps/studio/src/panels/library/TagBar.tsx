import type { FacetValue, TagCatalog, TrackColour, Uid } from "../../bridge/library";
import { TRACK_COLOURS } from "../../bridge/library";
import { COLOUR_NAME, Swatch } from "./cells";
import { NEXT_TAG_MODE, type TagMode } from "./model";

const MODE_WORDS: Readonly<Record<TagMode, string>> = { any: "any", all: "all", none: "none" };
const MODE_MARK: Readonly<Record<TagMode, string>> = { any: "+", all: "&", none: "−" };

export interface TagBarProps {
  readonly catalog: TagCatalog | null;
  readonly tags: Readonly<Record<Uid, TagMode>>;
  readonly onTags: (tags: Readonly<Record<Uid, TagMode>>) => void;
  /** The master deck, for the key and tempo facets; null when no deck is loaded. */
  readonly against: string | null;
  readonly keyFits: boolean;
  readonly bpmNear: boolean;
  readonly onKeyFits: (on: boolean) => void;
  readonly onBpmNear: (on: boolean) => void;
  readonly colourFacets: readonly FacetValue[] | undefined;
  readonly colours: readonly TrackColour[];
  readonly onColours: (colours: readonly TrackColour[]) => void;
}

/**
 * Tag filter chips by category, each cycling any → all → none → off on a click, then the facet chips: key compatible with the master deck,
 * tempo near it, and colours with their counts (DESIGN.md, Library: search and filters). Each chip says its state in text, not colour.
 */
export function TagBar({ catalog, tags, onTags, against, keyFits, bpmNear, onKeyFits, onBpmNear, colourFacets, colours, onColours }: TagBarProps) {
  const counts = new Map((colourFacets ?? []).map((facet) => [facet.value, facet.count]));
  const categories = catalog?.categories.filter((category) => category.tags.length > 0) ?? [];
  const active = Object.keys(tags).length + (keyFits ? 1 : 0) + (bpmNear ? 1 : 0) + colours.length;
  return (
    <div className="lib-tagbar" role="toolbar" aria-label="Filters" aria-orientation="horizontal">
      <div className="lib-tagbar-group" role="group" aria-label="Fits the master deck">
        <button type="button" className="lib-chip" aria-pressed={keyFits} disabled={!against} onClick={() => onKeyFits(!keyFits)} title={against ? `Keys that mix with ${against}` : "Load a deck to filter by its key"}>
          <span aria-hidden="true">±</span> Key fits {against ?? "deck"}
        </button>
        <button type="button" className="lib-chip" aria-pressed={bpmNear} disabled={!against} onClick={() => onBpmNear(!bpmNear)} title={against ? `Within 6% of ${against}'s tempo, or half or double` : "Load a deck to filter by its tempo"}>
          <span aria-hidden="true">≈</span> BPM near {against ?? "deck"}
        </button>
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
      <div className="lib-tagbar-group" role="group" aria-label="Colour">
        {TRACK_COLOURS.filter((colour) => (counts.get(colour) ?? 0) > 0 || colours.includes(colour)).map((colour) => {
          const on = colours.includes(colour);
          return (
            <button key={colour} type="button" className="lib-chip" aria-pressed={on} title={`${COLOUR_NAME[colour]}: ${counts.get(colour) ?? 0} tracks`}
              onClick={() => onColours(on ? colours.filter((one) => one !== colour) : [...colours, colour])}>
              <Swatch colour={colour} />
              <span className="lib-chip-text">{COLOUR_NAME[colour]}</span>
              <span className="lib-chip-count">{counts.get(colour) ?? 0}</span>
            </button>
          );
        })}
      </div>
      {active > 0 ? (
        <button type="button" className="lib-chip lib-chip-clear" onClick={() => { onTags({}); onKeyFits(false); onBpmNear(false); onColours([]); }}>
          Clear {active} {active === 1 ? "filter" : "filters"}
        </button>
      ) : null}
    </div>
  );
}
