// Typed mirror of docs/automix.md, Suggestions and Transition preview (automix-suggestions.schema.json), reached through the
// registry's `library.suggest` and `set.preview` / `set.stop`.
import type { DeckId, TrackRef } from "./engine";
import type { AutomixArrangement } from "./host";
import type { Uid } from "./library";

export type KeyRelation = "same" | "relative" | "adjacent" | "diagonal" | "energy_boost" | "far" | "unknown";
export type TransitionKind = "swap" | "tease" | "drop" | "fade" | "cut";
export type Direction = "any" | "keep" | "up" | "down";
export type Boldness = "subtle" | "club" | "wild";

export interface Suggestion {
  readonly rank: number;
  readonly track: TrackRef;
  readonly track_hash: string;
  /** 0–1. */
  readonly score: number;
  readonly parts: { readonly tempo: number; readonly key: number; readonly energy: number; readonly vocal: number; readonly artist: 0 | 1 };
  readonly counting: 0.5 | 1 | 2;
  readonly shift_semitones: number;
  readonly tempo: { readonly own_bpm: number; readonly change_percent: number };
  readonly key:
    | { readonly relation: "unknown" }
    | { readonly relation: Exclude<KeyRelation, "unknown">; readonly from_camelot: string; readonly to_camelot: string; readonly move: number };
  readonly energy: { readonly delta: number };
  readonly vocal: { readonly outgoing_sung: number; readonly incoming_sung: number };
  /** `reason` is automix's words, shown verbatim. */
  readonly transition: { readonly kind: TransitionKind; readonly bars: 0 | 4 | 8; readonly reason: string };
}

/** `automix-suggestions`. */
export interface Suggestions {
  readonly schema_version: 1;
  readonly from: TrackRef;
  readonly master_bpm: number;
  readonly suggestions: readonly Suggestion[];
  readonly skipped: readonly { readonly track: TrackRef; readonly code: "current" | "duplicate" | "stems_missing" }[];
}

/** `library.suggest` params: the outgoing track (or a deck's), the candidates (a crate, or the whole library), and the options. */
export interface SuggestRequest {
  readonly track?: Uid;
  readonly deck?: DeckId;
  readonly crate?: Uid;
  readonly limit?: number;
  readonly direction?: Direction;
  readonly bold?: Boldness;
  readonly max_shift_semitones?: 0 | 1 | 2;
  readonly require_stems?: boolean;
}

/** `set.preview` params. */
export interface PreviewRequest {
  readonly from: Uid;
  readonly to: Uid;
  readonly kind?: TransitionKind;
  readonly lead_bars?: number;
  readonly tail_bars?: number;
}

export class SuggestError extends Error {
  /** `code`: automix's error kind or diagnostic code (`preview`, `decks_exceeded`, …), or the library's when facts could not be read. */
  constructor(readonly code: string, message: string) {
    super(message);
    this.name = "SuggestError";
  }
}

/** What plays well next, and pre-listening a transition on the cue output. Rejects with `SuggestError`. */
export interface SuggestBridge {
  suggest(request: SuggestRequest): Promise<Suggestions>;
  /** Plans and plays the change from `from` into `to` on the cue output (never disturbing master); answers the preview arrangement. */
  preview(request: PreviewRequest): Promise<AutomixArrangement>;
  /** Stops a preview early and restores the decks' faders and cue routing. */
  stopPreview(): Promise<void>;
}
