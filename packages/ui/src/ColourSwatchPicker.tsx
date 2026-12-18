import { useRef, type KeyboardEvent } from "react";
import { rovingTarget } from "./roving";
import "./swatch.css";

/** The eight track colours of `library-track` (`$defs/colour`), in the schema's order. */
export const TRACK_COLOURS = ["pink", "red", "orange", "yellow", "green", "aqua", "blue", "purple"] as const;
export type TrackColour = (typeof TRACK_COLOURS)[number];

export const TRACK_COLOUR_NAMES: Readonly<Record<TrackColour, string>> = {
  pink: "Pink", red: "Red", orange: "Orange", yellow: "Yellow", green: "Green", aqua: "Aqua", blue: "Blue", purple: "Purple",
};

/** The CSS colour of a track colour: a theme-derived `--track-*` property. */
export const trackColourVar = (colour: TrackColour): string => `var(--track-${colour})`;

export interface ColourSwatchProps {
  readonly colour: TrackColour | null;
  /** Print the name beside the dot (default); without it the name is the accessible label. */
  readonly showName?: boolean;
  readonly className?: string;
}

/** A track colour as a dot with its name, so it never relies on colour alone; no colour is a hollow dot reading "No colour". */
export function ColourSwatch({ colour, showName = true, className }: ColourSwatchProps) {
  const name = colour ? TRACK_COLOUR_NAMES[colour] : "No colour";
  return (
    <span className={`studio-swatch${className ? ` ${className}` : ""}`} role={showName ? undefined : "img"} aria-label={showName ? undefined : name}>
      <span className="studio-swatch-dot" data-colour={colour ?? "none"} aria-hidden="true" />
      {showName ? <span className="studio-swatch-name">{name}</span> : null}
    </span>
  );
}

export interface ColourSwatchPickerProps {
  readonly value: TrackColour | null;
  readonly onChange: (colour: TrackColour | null) => void;
  readonly label?: string;
  /** Offer "No colour" first (default). */
  readonly allowNone?: boolean;
  readonly size?: "studio" | "booth";
}

/**
 * Picks one of the eight track colours, or none (`role="radiogroup"`, arrows in reading order, Home and End). Each choice shows its dot
 * and name; the chosen one has a check ring.
 */
export function ColourSwatchPicker({ value, onChange, label = "Track colour", allowNone = true, size = "studio" }: ColourSwatchPickerProps) {
  const choices: readonly (TrackColour | null)[] = allowNone ? [null, ...TRACK_COLOURS] : TRACK_COLOURS;
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const selected = Math.max(0, choices.indexOf(value));
  const onKeyDown = (event: KeyboardEvent<HTMLButtonElement>, from: number) => {
    const to = rovingTarget(event, from, choices.length, () => false, "both");
    if (to === null) return;
    event.preventDefault();
    refs.current[to]?.focus();
    onChange(choices[to]!);
  };
  return (
    <div role="radiogroup" aria-label={label} className="studio-swatch-picker" data-size={size}>
      {choices.map((colour, index) => {
        const name = colour ? TRACK_COLOUR_NAMES[colour] : "No colour";
        return (
          <button
            key={colour ?? "none"}
            ref={(element) => { refs.current[index] = element; }}
            type="button"
            role="radio"
            aria-checked={colour === value}
            tabIndex={index === selected ? 0 : -1}
            className="studio-swatch-choice"
            data-hint={colour ? `Colour the track ${name.toLowerCase()}` : "Remove the track colour"}
            onClick={() => onChange(colour)}
            onKeyDown={(event) => onKeyDown(event, index)}
          >
            <span className="studio-swatch-dot" data-colour={colour ?? "none"} aria-hidden="true" />
            <span className="studio-swatch-name">{name}</span>
          </button>
        );
      })}
    </div>
  );
}
