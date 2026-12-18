import type { Section, SectionKind } from "../../bridge/analysis";
import type { BeatGrid, EditRegion } from "../../bridge/engine";

/** The engine's limit on an edit list (docs/engine-protocol.md, Edit list). */
export const MAX_REGIONS = 512;

/** The whole bars of a grid, counted from its first downbeat the way the engine snaps regions. */
export interface Bars {
  /** Beat index of bar 0's downbeat: the earliest downbeat of the grid. */
  readonly first: number;
  readonly perBar: number;
  /** Whole bars that end on or before the grid's last beat. */
  readonly count: number;
  readonly beats: readonly number[];
  readonly bpm: number;
}

/** A region in source bars: `bars` whole bars from source bar `start`. */
export interface Block {
  readonly start: number;
  readonly bars: number;
}

/** A span of timeline (or source) bars, `from` inclusive, `to` exclusive. */
export interface Span {
  readonly from: number;
  readonly to: number;
}

export function barsOf(grid: BeatGrid): Bars | null {
  const perBar = grid.beats_per_bar ?? 4;
  const first = ((grid.downbeat_index % perBar) + perBar) % perBar;
  const last = grid.beats.length - 1;
  const count = last >= first ? Math.floor((last - first) / perBar) : 0;
  return count >= 1 ? { first, perBar, count, beats: grid.beats, bpm: grid.bpm } : null;
}

/** Track seconds where source bar `bar` starts (a bar index may equal `count`: the end of the last whole bar). */
export const barTime = (bars: Bars, bar: number): number => bars.beats[bars.first + bar * bars.perBar] ?? 0;

/** The source bar holding track second `seconds`, clamped to the bars. */
export function barAtTime(bars: Bars, seconds: number): number {
  let low = 0;
  let high = bars.count - 1;
  while (low < high) {
    const mid = Math.ceil((low + high) / 2);
    if (barTime(bars, mid) <= seconds) low = mid;
    else high = mid - 1;
  }
  return low;
}

export const wholeTrack = (bars: Bars): readonly Block[] => [{ start: 0, bars: bars.count }];

/** Stored regions as blocks of this grid, or why they do not fit it. */
export function blocksOf(regions: readonly EditRegion[], bars: Bars): readonly Block[] | string {
  if (regions.length < 1 || regions.length > MAX_REGIONS) return `An edit list has 1 to ${MAX_REGIONS} regions; this one has ${regions.length}.`;
  const out: Block[] = [];
  for (const region of regions) {
    const offset = region.source_beat - bars.first;
    if (offset < 0 || offset % bars.perBar !== 0 || region.beats <= 0 || region.beats % bars.perBar !== 0) {
      return `A region at beat ${region.source_beat} is not whole bars of ${bars.perBar} beats on the current grid.`;
    }
    const block = { start: offset / bars.perBar, bars: region.beats / bars.perBar };
    if (block.start + block.bars > bars.count) return `Bars ${block.start + 1} to ${block.start + block.bars} run past the end of the current grid (${bars.count} bars).`;
    out.push(block);
  }
  return out;
}

export const regionsOf = (blocks: readonly Block[], bars: Bars): readonly EditRegion[] =>
  blocks.map((block) => ({ source_beat: bars.first + block.start * bars.perBar, beats: block.bars * bars.perBar }));

export const totalBars = (blocks: readonly Block[]): number => blocks.reduce((sum, block) => sum + block.bars, 0);

/** Seconds of source audio the blocks play, from the grid's beat times. */
export const lengthSeconds = (blocks: readonly Block[], bars: Bars): number =>
  blocks.reduce((sum, block) => sum + barTime(bars, block.start + block.bars) - barTime(bars, block.start), 0);

/** The timeline bar each block starts at. */
export function starts(blocks: readonly Block[]): readonly number[] {
  const out: number[] = [];
  let at = 0;
  for (const block of blocks) {
    out.push(at);
    at += block.bars;
  }
  return out;
}

/** The block holding timeline bar `bar` (the last block at the very end). */
export function blockAt(blocks: readonly Block[], bar: number): number {
  let at = 0;
  for (let index = 0; index < blocks.length; index += 1) {
    at += blocks[index]!.bars;
    if (bar < at) return index;
  }
  return blocks.length - 1;
}

export const blockSpan = (blocks: readonly Block[], index: number): Span => {
  const from = starts(blocks)[index] ?? 0;
  return { from, to: from + (blocks[index]?.bars ?? 0) };
};

export const sourceLabel = (block: Block): string => (block.bars === 1 ? `bar ${block.start + 1}` : `bars ${block.start + 1} to ${block.start + block.bars}`);

const plural = (count: number, one: string) => `${count} ${one}${count === 1 ? "" : "s"}`;

export const summary = (blocks: readonly Block[]): string => `${plural(blocks.length, "region")}, ${plural(totalBars(blocks), "bar")}`;

/** Splits the timeline at bar `at`: the blocks with a boundary there, and the index of the block that starts at it. */
function splitAt(blocks: readonly Block[], at: number): { readonly blocks: readonly Block[]; readonly index: number } {
  let from = 0;
  for (let index = 0; index < blocks.length; index += 1) {
    const block = blocks[index]!;
    if (at === from) return { blocks, index };
    if (at < from + block.bars) {
      const left = at - from;
      return {
        blocks: [...blocks.slice(0, index), { start: block.start, bars: left }, { start: block.start + left, bars: block.bars - left }, ...blocks.slice(index + 1)],
        index: index + 1,
      };
    }
    from += block.bars;
  }
  return { blocks, index: blocks.length };
}

/** The blocks of timeline span `span`, cut at its edges. */
export function slice(blocks: readonly Block[], span: Span): readonly Block[] {
  const left = splitAt(blocks, span.from);
  const right = splitAt(left.blocks, span.to);
  return right.blocks.slice(left.index, right.index);
}

function insert(blocks: readonly Block[], at: number, pieces: readonly Block[]): readonly Block[] {
  const split = splitAt(blocks, at);
  return [...split.blocks.slice(0, split.index), ...pieces, ...split.blocks.slice(split.index)];
}

/** What an operation did: the new list, where the cursor and selection go, and the sentence announced. Or why it was refused. */
export type Outcome =
  | { readonly ok: true; readonly blocks: readonly Block[]; readonly cursor: number; readonly selection: Span | null; readonly message: string }
  | { readonly ok: false; readonly reason: string };

const refuse = (reason: string): Outcome => ({ ok: false, reason });

function done(blocks: readonly Block[], cursor: number, selection: Span | null, did: string): Outcome {
  if (blocks.length > MAX_REGIONS) return refuse(`That would make ${blocks.length} regions; an edit has at most ${MAX_REGIONS}.`);
  if (blocks.length === 0) return refuse("An edit keeps at least one bar.");
  return { ok: true, blocks, cursor, selection, message: `${did}; ${summary(blocks)}.` };
}

const spanLabel = (blocks: readonly Block[], span: Span): string => {
  const pieces = slice(blocks, span);
  return pieces.length === 1 ? sourceLabel(pieces[0]!) : `timeline bars ${span.from + 1} to ${span.to}`;
};

export function split(blocks: readonly Block[], at: number): Outcome {
  if (at <= 0 || at >= totalBars(blocks) || starts(blocks).includes(at)) return refuse("The cursor is on a region boundary: move it inside a region to split it.");
  return done(splitAt(blocks, at).blocks, at, null, `Split at timeline bar ${at + 1}`);
}

export function remove(blocks: readonly Block[], span: Span): Outcome {
  if (span.to <= span.from) return refuse("Select bars first.");
  if (span.from <= 0 && span.to >= totalBars(blocks)) return refuse("An edit keeps at least one bar: select less, or open Original.");
  const left = splitAt(blocks, span.from);
  const right = splitAt(left.blocks, span.to);
  const pieces = slice(blocks, span);
  const source = pieces.length === 1 ? ` (source ${sourceLabel(pieces[0]!)})` : "";
  return done([...right.blocks.slice(0, left.index), ...right.blocks.slice(right.index)], span.from, null, `Removed timeline ${spanText(span)}${source}`);
}

/** Inserts `times` copies of a span right after it and selects them. */
export function repeat(blocks: readonly Block[], span: Span, times: number, verb = times === 1 ? "Duplicated" : `Repeated ×${times}`): Outcome {
  if (span.to <= span.from) return refuse("Select bars first.");
  const pieces = slice(blocks, span);
  const copies = Array.from({ length: times }, () => pieces).flat();
  const added = (span.to - span.from) * times;
  return done(insert(splitAt(blocks, span.from).blocks, span.to, copies), span.to, { from: span.to, to: span.to + added }, `${verb} ${spanLabel(blocks, span)}`);
}

/** An extension is not a selection the DJ made: it clears the selection, so the next Cut cannot take the added bars back by surprise. */
const unselected = (outcome: Outcome): Outcome => (outcome.ok ? { ...outcome, selection: null } : outcome);

export function extendIntro(blocks: readonly Block[], count: number): Outcome {
  const total = totalBars(blocks);
  if (count < 1 || count > total) return refuse(`The intro can be extended by 1 to ${total} bars.`);
  return unselected(repeat(blocks, { from: 0, to: count }, 1, `Extended the intro by ${plural(count, "bar")} with`));
}

export function extendOutro(blocks: readonly Block[], count: number): Outcome {
  const total = totalBars(blocks);
  if (count < 1 || count > total) return refuse(`The outro can be extended by 1 to ${total} bars.`);
  return unselected(repeat(blocks, { from: total - count, to: total }, 1, `Extended the outro by ${plural(count, "bar")} with`));
}

/** Moves block `index` to position `to` in the list (drag to reorder). */
export function moveTo(blocks: readonly Block[], index: number, to: number): Outcome {
  const target = Math.max(0, Math.min(blocks.length - 1, to));
  if (target === index) return refuse("The region is already there.");
  const next = [...blocks];
  const [moved] = next.splice(index, 1);
  next.splice(target, 0, moved!);
  const span = blockSpan(next, target);
  return done(next, span.from, span, `Moved ${sourceLabel(moved!)} to position ${target + 1}`);
}

/** Moves block `index` one place left (−1) or right (+1). */
export function move(blocks: readonly Block[], index: number, by: -1 | 1): Outcome {
  const to = index + by;
  if (to < 0 || to >= blocks.length) return refuse(by < 0 ? "This region is already first." : "This region is already last.");
  return moveTo(blocks, index, to);
}

/** Moves one edge of block `index` by `by` bars in the source: start earlier or later, end earlier or later. */
export function trim(blocks: readonly Block[], index: number, edge: "start" | "end", by: number, bars: Bars): Outcome {
  const block = blocks[index];
  if (!block) return refuse("Select a region first.");
  const next = edge === "start" ? { start: block.start + by, bars: block.bars - by } : { start: block.start, bars: block.bars + by };
  if (next.bars < 1) return refuse("A region keeps at least one bar.");
  if (next.start < 0) return refuse("The region already starts at the first bar.");
  if (next.start + next.bars > bars.count) return refuse("The region already ends at the last bar.");
  const list = blocks.map((one, at) => (at === index ? next : one));
  const span = blockSpan(list, index);
  return done(list, span.from, span, `Region ${index + 1} now plays ${sourceLabel(next)}`);
}

/** Inserts source bars (selected on the ruler) into the timeline at bar `at`. */
export function insertSource(blocks: readonly Block[], at: number, source: Span): Outcome {
  if (source.to <= source.from) return refuse("Select bars on the source ruler first.");
  const piece = { start: source.from, bars: source.to - source.from };
  return done(insert(blocks, at, [piece]), at, { from: at, to: at + piece.bars }, `Inserted ${sourceLabel(piece)} at timeline bar ${at + 1}`);
}

export const sameRegions = (a: readonly EditRegion[] | null, b: readonly EditRegion[] | null): boolean =>
  a === b || (a !== null && b !== null && a.length === b.length && a.every((region, at) => region.source_beat === b[at]!.source_beat && region.beats === b[at]!.beats));

/** Where source bars `source` play on the timeline: one span per stretch of consecutive source bars, in timeline order. */
export function sourceSpans(blocks: readonly Block[], source: Span): readonly Span[] {
  const out: Span[] = [];
  let at = 0;
  let sourceEnd = -1;
  for (const block of blocks) {
    const from = Math.max(block.start, source.from);
    const to = Math.min(block.start + block.bars, source.to);
    if (from < to) {
      const span = { from: at + from - block.start, to: at + to - block.start };
      const previous = out[out.length - 1];
      if (previous && previous.to === span.from && sourceEnd === from) out[out.length - 1] = { from: previous.from, to: span.to };
      else out.push(span);
      sourceEnd = to;
    } else {
      sourceEnd = -1;
    }
    at += block.bars;
  }
  return out;
}

/** "bar 5" or "bars 5 to 8", one-based, for spoken and written results. */
export const spanText = (span: Span): string => (span.to - span.from === 1 ? `bar ${span.from + 1}` : `bars ${span.from + 1} to ${span.to}`);

/** Removes source bars `source` from the timeline wherever they play (a source selection made on the ruler). */
export function removeSource(blocks: readonly Block[], source: Span): Outcome {
  if (source.to <= source.from) return refuse("Select bars first.");
  const spans = sourceSpans(blocks, source);
  const label = spanText(source);
  if (spans.length === 0) return refuse(`Source ${label} are not in the edit: nothing to remove.`);
  const next: Block[] = [];
  for (const block of blocks) {
    const end = block.start + block.bars;
    if (source.from > block.start) next.push({ start: block.start, bars: Math.min(end, source.from) - block.start });
    if (source.to < end) next.push({ start: Math.max(block.start, source.to), bars: end - Math.max(block.start, source.to) });
  }
  const where = spans.length === 1 ? `timeline ${spanText(spans[0]!)}` : `${spans.length} places in the timeline`;
  return done(next, spans[0]!.from, null, `Removed source ${label} (${where})`);
}

/** Whether the blocks play the whole source once, start to end: an edit that changes nothing. */
export function unchanged(blocks: readonly Block[], bars: Bars): boolean {
  let at = 0;
  for (const block of blocks) {
    if (block.start !== at) return false;
    at += block.bars;
  }
  return at === bars.count;
}

/** A section (Intro, Break, …) on the bars of a lane: `from` and `to` in bars, fractional where a section starts off a downbeat. */
export interface SectionSpan {
  readonly kind: SectionKind;
  readonly from: number;
  readonly to: number;
}

/** The analysis sections in source bars. */
export const sourceSections = (sections: readonly Section[], bars: Bars): readonly SectionSpan[] =>
  sections.map((section) => ({
    kind: section.kind,
    from: Math.max(0, (section.start_beat - bars.first) / bars.perBar),
    to: Math.min(bars.count, (section.start_beat + section.beats - bars.first) / bars.perBar),
  })).filter((section) => section.to > section.from);

/**
 * The sections as the edit plays them: each region's part of every section, in timeline bars. A section a split cut in two (consecutive
 * source bars on both sides) stays one.
 */
export function timelineSections(blocks: readonly Block[], sections: readonly SectionSpan[]): readonly SectionSpan[] {
  const out: SectionSpan[] = [];
  const ends: number[] = [];
  let at = 0;
  for (const block of blocks) {
    for (const section of sections) {
      const from = Math.max(block.start, section.from);
      const to = Math.min(block.start + block.bars, section.to);
      if (from >= to) continue;
      const span = { kind: section.kind, from: at + from - block.start, to: at + to - block.start };
      const last = out.length - 1;
      if (last >= 0 && out[last]!.kind === span.kind && out[last]!.to === span.from && ends[last] === from) {
        out[last] = { ...out[last]!, to: span.to };
        ends[last] = to;
      } else {
        out.push(span);
        ends.push(to);
      }
    }
    at += block.bars;
  }
  return out;
}

/** The whole bars of the section holding bar `bar` (a double-click on it), or null where no section is. */
export function sectionAt(sections: readonly SectionSpan[], bar: number, count: number): Span | null {
  const section = sections.find((one) => one.from <= bar + 0.5 && bar + 0.5 < one.to);
  if (!section) return null;
  const from = Math.max(0, Math.floor(section.from));
  const to = Math.min(count, Math.max(from + 1, Math.ceil(section.to)));
  return { from, to };
}
