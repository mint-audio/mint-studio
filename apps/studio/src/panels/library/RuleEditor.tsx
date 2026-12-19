import { useEffect, useRef, useState } from "react";
import type { PluginInfo } from "../../bridge/host";
import {
  camelot, LibraryError, TRACK_COLOURS, type CrateNode, type LibraryBridge, type MusicalKey, type Rule, type RuleGroup, type SmartRules, type SortField,
  type TagCatalog, type TrackColour, type Uid,
} from "../../bridge/library";
import { COLOUR_NAME, Swatch } from "./cells";
import { CrateIcon } from "./icons";
import { parseKey } from "./search";

type Context = Parameters<typeof defaultRule>[2];

/** Groups nest at most this deep (library-rule). */
export const MAX_DEPTH = 4;

type Field = Rule["field"];
type Op = Rule["op"];

interface FieldSpec {
  readonly label: string;
  readonly ops: readonly Op[];
}

const TEXT_OPS: readonly Op[] = ["contains", "not_contains", "is", "is_not", "starts_with", "is_empty", "is_not_empty"];
const NUMBER_OPS: readonly Op[] = ["eq", "ne", "lt", "lte", "gt", "gte", "between"];

const FIELDS: Readonly<Partial<Record<Field, FieldSpec>>> = {
  any_text: { label: "Any text", ops: ["contains", "not_contains"] },
  title: { label: "Title", ops: TEXT_OPS },
  artist: { label: "Artist", ops: TEXT_OPS },
  album: { label: "Album", ops: TEXT_OPS },
  genre: { label: "Genre", ops: TEXT_OPS },
  label: { label: "Label", ops: TEXT_OPS },
  comment: { label: "Comment", ops: TEXT_OPS },
  bpm: { label: "BPM", ops: [...NUMBER_OPS, "near", "is_empty", "is_not_empty"] },
  key: { label: "Key", ops: ["is", "is_not", "compatible_with", "is_empty", "is_not_empty"] },
  energy: { label: "Energy (1–10)", ops: [...NUMBER_OPS, "is_empty", "is_not_empty"] },
  rating: { label: "Rating", ops: NUMBER_OPS },
  year: { label: "Year", ops: [...NUMBER_OPS, "is_empty", "is_not_empty"] },
  duration_s: { label: "Length (seconds)", ops: NUMBER_OPS },
  loudness_lufs: { label: "Loudness (LUFS)", ops: NUMBER_OPS },
  play_count: { label: "Plays", ops: NUMBER_OPS },
  tag: { label: "Tags", ops: ["has_any", "has_all", "has_none"] },
  colour: { label: "Colour", ops: ["in", "not_in", "is_empty", "is_not_empty"] },
  date_added: { label: "Date added", ops: ["in_last_days", "not_in_last_days", "before", "after"] },
  last_played: { label: "Last played", ops: ["in_last_days", "not_in_last_days", "before", "after"] },
  has_stems: { label: "Has stems", ops: ["is"] },
  has_cues: { label: "Has cues", ops: ["is"] },
  has_edits: { label: "Has edits", ops: ["is"] },
  analyzed: { label: "Analysed", ops: ["is"] },
  missing: { label: "File missing", ops: ["is"] },
  grid_locked: { label: "Grid locked", ops: ["is"] },
  source: { label: "Source", ops: ["is", "is_not"] },
  crate: { label: "In crate or folder", ops: ["in", "not_in"] },
};

const OP_WORDS: Readonly<Record<string, string>> = {
  contains: "contains", not_contains: "does not contain", is: "is", is_not: "is not", starts_with: "starts with", is_empty: "is empty",
  is_not_empty: "is not empty", eq: "=", ne: "≠", lt: "<", lte: "≤", gt: ">", gte: "≥", between: "between", near: "near",
  compatible_with: "mixes with", has_any: "has any of", has_all: "has all of", has_none: "has none of", in: "is one of", not_in: "is none of",
  in_last_days: "in the last (days)", not_in_last_days: "not in the last (days)", before: "before", after: "after",
};

const isGroup = (rule: Rule | RuleGroup): rule is RuleGroup => "match" in rule;
const ALL_KEYS: readonly MusicalKey[] = Array.from({ length: 24 }, (_, at) => ({ tonic: at % 12, mode: at < 12 ? "major" : "minor" }));
const BY_CAMELOT = [...ALL_KEYS].sort((a, b) => Number.parseInt(camelot(a), 10) - Number.parseInt(camelot(b), 10) || camelot(a).localeCompare(camelot(b)));

/** A fresh rule for a field and operator, with a value of the right shape. */
export function defaultRule(field: Field, op: Op, context: { readonly tags: TagCatalog | null; readonly sources: readonly PluginInfo[]; readonly crates: readonly CrateNode[] }): Rule {
  if (op === "is_empty" || op === "is_not_empty") return { field, op } as Rule;
  switch (field) {
    case "bpm":
      if (op === "near") return { field, op, value: { bpm: 124, pct: 4, half_double: false } };
      return op === "between" ? { field, op, value: [120, 126] } : { field, op: op as "eq", value: 124 };
    case "energy": return op === "between" ? { field, op, value: [0.5, 0.8] } : { field, op: op as "eq", value: 0.7 };
    case "rating": return op === "between" ? { field, op, value: [3, 5] } : { field, op: op as "eq", value: 4 };
    case "year": return op === "between" ? { field, op, value: [2015, 2025] } : { field, op: op as "eq", value: 2020 };
    case "duration_s": return op === "between" ? { field, op, value: [180, 480] } : { field, op: op as "eq", value: 360 };
    case "loudness_lufs": return op === "between" ? { field, op, value: [-12, -6] } : { field, op: op as "eq", value: -9 };
    case "play_count": return op === "between" ? { field, op, value: [0, 3] } : { field, op: op as "eq", value: 0 };
    case "key": return { field, op: op as "is", value: { tonic: 9, mode: "minor" } };
    case "tag": {
      const first = context.tags?.categories.flatMap((category) => category.tags)[0];
      return { field, op: op as "has_any", value: first ? [first.uid] : [] };
    }
    case "colour": return { field, op: op as "in", value: ["green"] };
    case "date_added":
    case "last_played":
      return op === "before" || op === "after" ? { field, op, value: new Date().toISOString().slice(0, 10) } : { field, op: op as "in_last_days", value: 30 };
    case "has_stems": case "has_cues": case "has_edits": case "analyzed": case "missing": case "grid_locked":
      return { field, op: "is", value: true };
    case "source": return { field, op: op as "is", value: context.sources[0]?.id ?? "" };
    case "crate": return { field, op: op as "in", value: context.crates.find((crate) => crate.kind !== "smart")?.uid ?? "" };
    default: return { field: field as "title", op: op as "contains", value: "" };
  }
}

/** Why a rule tree cannot be saved, or null. */
export function ruleProblem(group: RuleGroup): string | null {
  if (group.rules.length === 0) return "A group needs at least one rule.";
  for (const rule of group.rules) {
    if (isGroup(rule)) {
      const inner = ruleProblem(rule);
      if (inner) return inner;
      continue;
    }
    if (!("value" in rule)) continue;
    const value = rule.value as unknown;
    if (typeof value === "string" && !value.trim()) return `${FIELDS[rule.field]?.label ?? rule.field}: enter a value.`;
    if (typeof value === "number" && !Number.isFinite(value)) return `${FIELDS[rule.field]?.label ?? rule.field}: enter a number.`;
    if (Array.isArray(value) && value.length === 0) return `${FIELDS[rule.field]?.label ?? rule.field}: choose at least one.`;
    if (rule.op === "between" && (rule.value[0] > rule.value[1] || !rule.value.every(Number.isFinite))) return `${FIELDS[rule.field]?.label}: the lower number goes first.`;
  }
  return null;
}

const number = (value: number) => String(Math.round(value * 100) / 100);

/** One rule in words, short: "BPM 120–128", "Genre contains house", "Has stems". */
export function ruleWords(rule: Rule, context: Context): string {
  const field = FIELDS[rule.field]?.label ?? rule.field;
  if (!("value" in rule)) return `${field} ${OP_WORDS[rule.op] ?? rule.op}`;
  const scale = rule.field === "energy" ? 10 : 1;
  // "BPM 120–128", not "BPM 120–128 BPM": the unit only where the field's name does not already say it.
  const unit = UNITS[rule.field] && UNITS[rule.field] !== field ? ` ${UNITS[rule.field]}` : "";
  const value = rule.value as unknown;
  if (rule.op === "between") return `${field} ${number(rule.value[0] * scale)}–${number(rule.value[1] * scale)}${unit}`;
  if (rule.op === "near") return `${field} near ${number(rule.value.bpm)} ±${number(rule.value.pct)}%${rule.value.half_double ? ", half or double" : ""}`;
  if (rule.op === "in_last_days" || rule.op === "not_in_last_days") return `${field} ${rule.op === "in_last_days" ? "in" : "not in"} the last ${rule.value} days`;
  if (typeof value === "boolean") return value ? field : `${field}: no`;
  if (typeof value === "number") return `${field} ${OP_WORDS[rule.op] ?? rule.op} ${number(value * scale)}${unit}`;
  if (rule.field === "key") return `${field} ${OP_WORDS[rule.op] ?? rule.op} ${camelot(value as MusicalKey)}`;
  if (Array.isArray(value)) {
    const names = new Map(context.tags?.categories.flatMap((category) => category.tags.map((tag) => [tag.uid, tag.name] as const)) ?? []);
    const words = (value as string[]).map((one) => names.get(one as Uid) ?? COLOUR_NAME[one as TrackColour] ?? one);
    return `${field} ${OP_WORDS[rule.op] ?? rule.op} ${words.join(", ")}`;
  }
  if (rule.field === "source") return `${field} ${OP_WORDS[rule.op] ?? rule.op} ${context.sources.find((plugin) => plugin.id === value)?.name ?? String(value)}`;
  if (rule.field === "crate") return `${field} ${OP_WORDS[rule.op] ?? rule.op} ${context.crates.find((crate) => crate.uid === value)?.name ?? String(value)}`;
  return `${field} ${OP_WORDS[rule.op] ?? rule.op} “${String(value)}”`;
}

/** A rule tree in one line: rules joined by "and" or "or", groups in brackets. */
export function rulesWords(group: RuleGroup, context: Context): string {
  const joint = group.match === "all" ? " and " : " or ";
  return group.rules.map((rule) => (isGroup(rule) ? `(${rulesWords(rule, context)})` : ruleWords(rule, context))).join(joint);
}

/** A saved smart crate's rules as one line above its tracks, with the way back into the editor (DESIGN.md, Library). */
export function RuleSummary({ crate, total, context, onEdit }: { crate: CrateNode; total: number | null; context: Context; onEdit: (() => void) | null }) {
  const words = crate.smart ? rulesWords(crate.smart.rules, context) : "";
  const limit = crate.smart?.limit ? ` · keeps ${crate.smart.limit.count.toLocaleString()}` : "";
  return (
    <div className="lib-rule-summary" role="group" aria-label={`Rules of ${crate.name}`}>
      <CrateIcon kind="smart" />
      <span className="lib-rule-summary-text" title={words}>{words || "No rules"}{limit}</span>
      {total !== null ? <span className="lib-rule-summary-count">{total.toLocaleString()} {total === 1 ? "track" : "tracks"}</span> : null}
      {onEdit ? <button type="button" className="studio-button studio-button-ghost lib-rule-summary-edit" onClick={onEdit}>Edit rules</button> : null}
    </div>
  );
}

export interface RuleEditorProps {
  readonly crate: CrateNode;
  readonly library: LibraryBridge;
  readonly tags: TagCatalog | null;
  readonly sources: readonly PluginInfo[];
  readonly crates: readonly CrateNode[];
  readonly onSave: (smart: SmartRules) => void;
  readonly onClose: () => void;
}

const SORT_CHOICES: readonly { readonly field: SortField; readonly label: string }[] = [
  { field: "date_added", label: "Newest added" }, { field: "last_played", label: "Last played" }, { field: "play_count", label: "Most played" },
  { field: "rating", label: "Highest rated" }, { field: "bpm", label: "Fastest" }, { field: "energy", label: "Most energy" },
];

/**
 * The smart crate rule editor, in the panel (DESIGN.md, Library: not a dialog): field, operator and value rows, nested groups, a live count.
 * Its bar (count, limit, Save) stays put while the rules scroll in a region of their own, so the matching tracks below keep their rows.
 */
/** Rules in a group and every group inside it. */
const ruleCount = (group: RuleGroup): number => group.rules.reduce((sum, rule) => sum + ("rules" in rule ? 1 + ruleCount(rule) : 1), 0);

export function RuleEditor({ crate, library, tags, sources, crates, onSave, onClose }: RuleEditorProps) {
  const [rules, setRules] = useState<RuleGroup>(crate.smart?.rules ?? { match: "all", rules: [] });
  const [limit, setLimit] = useState<{ count: number; field: SortField } | null>(
    crate.smart?.limit ? { count: crate.smart.limit.count, field: crate.smart.limit.sort[0]?.field ?? "date_added" } : null,
  );
  const [count, setCount] = useState<{ kind: "pending" } | { kind: "ready"; total: number } | { kind: "failed"; code: string; message: string }>({ kind: "pending" });
  const context = { tags, sources, crates };
  const problem = ruleProblem(rules);

  useEffect(() => {
    if (problem) return;
    let live = true;
    setCount({ kind: "pending" });
    const timer = setTimeout(() => {
      library.tracksQuery({ filter: rules, limit: 1 }).then(
        (page) => live && setCount({ kind: "ready", total: page.total }),
        (error: unknown) => live && setCount({ kind: "failed", code: error instanceof LibraryError ? error.code : "failed", message: error instanceof Error ? error.message : String(error) }),
      );
    }, 200);
    return () => { live = false; clearTimeout(timer); };
  }, [library, rules, problem]);

  // A rule added at the end is scrolled into view, so the box never leaves the DJ's new rule out of sight.
  const body = useRef<HTMLDivElement>(null);
  const size = ruleCount(rules);
  const lastSize = useRef(size);
  useEffect(() => {
    if (size > lastSize.current && body.current) body.current.scrollTop = body.current.scrollHeight;
    lastSize.current = size;
  }, [size]);

  const savedLimit = crate.smart?.limit ? { count: crate.smart.limit.count, field: crate.smart.limit.sort[0]?.field ?? "date_added" } : null;
  const edited = JSON.stringify(rules) !== JSON.stringify(crate.smart?.rules ?? { match: "all", rules: [] }) || JSON.stringify(limit) !== JSON.stringify(savedLimit);
  const shown = count.kind === "ready" && limit ? Math.min(limit.count, count.total) : count.kind === "ready" ? count.total : null;
  return (
    <form
      className="lib-rules"
      aria-label={`Rules of ${crate.name}`}
      onSubmit={(event) => {
        event.preventDefault();
        if (problem) return;
        onSave({ rules, ...(limit ? { limit: { count: limit.count, sort: [{ field: limit.field, dir: "desc" }] } } : {}) });
      }}
      onKeyDown={(event) => { if (event.key === "Escape") { event.preventDefault(); onClose(); } }}
    >
      <div className="lib-rules-head">
        <h3>Rules of {crate.name}</h3>
        <p className="lib-rules-count" role="status" aria-live="polite">
          {problem ? <span className="lib-rules-problem">{problem}</span>
            : count.kind === "pending" ? "Counting…"
            : count.kind === "failed" ? <span className="lib-rules-problem">{count.code}: {count.message}</span>
            : `${(shown ?? 0).toLocaleString()} ${shown === 1 ? "track matches" : "tracks match"}${limit && count.total > limit.count ? ` (of ${count.total.toLocaleString()})` : ""}`}
          {edited ? <span className="lib-rules-note"> · the list below keeps the saved rules until you save</span> : null}
        </p>
        <span className="lib-grow" />
        <span className="lib-rules-limit">
          <label className="lib-check">
            <input type="checkbox" checked={limit !== null} onChange={(event) => setLimit(event.target.checked ? { count: 50, field: "date_added" } : null)} />
            <span>Keep only</span>
          </label>
          <input className="studio-input lib-rules-num" type="number" min={1} max={100000} aria-label="How many to keep" disabled={!limit} value={limit?.count ?? 50}
            onChange={(event) => limit && setLimit({ ...limit, count: Math.max(1, Math.min(100000, Math.round(Number(event.target.value) || 1))) })} />
          <select className="studio-input" aria-label="Kept by" disabled={!limit} value={limit?.field ?? "date_added"} onChange={(event) => limit && setLimit({ ...limit, field: event.target.value as SortField })}>
            {SORT_CHOICES.map((choice) => <option key={choice.field} value={choice.field}>{choice.label}</option>)}
          </select>
        </span>
        <button type="button" className="studio-button" onClick={onClose}>Cancel</button>
        <button type="submit" className="studio-button studio-button-primary" disabled={problem !== null}>Save rules</button>
      </div>
      <div className="lib-rules-body" ref={body}>
        <GroupEditor group={rules} depth={1} context={context} onChange={setRules} />
      </div>
    </form>
  );
}


function GroupEditor({ group, depth, context, onChange, onRemove }: { group: RuleGroup; depth: number; context: Context; onChange: (group: RuleGroup) => void; onRemove?: () => void }) {
  const set = (at: number, rule: Rule | RuleGroup) => onChange({ ...group, rules: group.rules.map((one, index) => (index === at ? rule : one)) });
  const remove = (at: number) => onChange({ ...group, rules: group.rules.filter((_, index) => index !== at) });
  return (
    <fieldset className="lib-rule-group" data-depth={depth}>
      <legend className="lib-rule-legend">
        <select className="studio-input" aria-label={`Group ${depth} matches`} value={group.match} onChange={(event) => onChange({ ...group, match: event.target.value as "all" | "any" })}>
          <option value="all">All of these</option>
          <option value="any">Any of these</option>
        </select>
        {onRemove ? <button type="button" className="studio-button studio-button-ghost" onClick={onRemove}>Remove group</button> : null}
      </legend>
      {group.rules.length === 0 ? <p className="lib-dim">No rules yet: add one.</p> : null}
      {group.rules.map((rule, at) => isGroup(rule)
        ? <GroupEditor key={at} group={rule} depth={depth + 1} context={context} onChange={(next) => set(at, next)} onRemove={() => remove(at)} />
        : <RuleRow key={at} rule={rule} index={at} context={context} onChange={(next) => set(at, next)} onRemove={() => remove(at)} />)}
      <div className="lib-rule-add">
        <button type="button" className="studio-button" onClick={() => onChange({ ...group, rules: [...group.rules, defaultRule("artist", "contains", context)] })}>Add rule</button>
        <button type="button" className="studio-button" disabled={depth >= MAX_DEPTH} title={depth >= MAX_DEPTH ? `Groups nest at most ${MAX_DEPTH} deep` : undefined}
          onClick={() => onChange({ ...group, rules: [...group.rules, { match: group.match === "all" ? "any" : "all", rules: [defaultRule("genre", "contains", context)] }] })}>
          Add group
        </button>
      </div>
    </fieldset>
  );
}

function RuleRow({ rule, index, context, onChange, onRemove }: { rule: Rule; index: number; context: Context; onChange: (rule: Rule) => void; onRemove: () => void }) {
  const spec = FIELDS[rule.field];
  const name = `Rule ${index + 1}`;
  return (
    <div className="lib-rule" role="group" aria-label={name}>
      <select className="studio-input" aria-label={`${name} field`} value={rule.field} onChange={(event) => {
        const field = event.target.value as Field;
        onChange(defaultRule(field, FIELDS[field]!.ops[0]!, context));
      }}>
        {Object.entries(FIELDS).map(([field, one]) => <option key={field} value={field}>{one!.label}</option>)}
      </select>
      <select className="studio-input" aria-label={`${name} operator`} value={rule.op} onChange={(event) => onChange(defaultRule(rule.field, event.target.value as Op, context))}>
        {(spec?.ops ?? []).map((op) => <option key={op} value={op}>{OP_WORDS[op] ?? op}</option>)}
      </select>
      <span className="lib-rule-value"><RuleValue rule={rule} name={name} context={context} onChange={onChange} /></span>
      <button type="button" className="studio-button studio-button-ghost" aria-label={`Remove ${name.toLowerCase()}`} onClick={onRemove}>×</button>
    </div>
  );
}

const num = (text: string) => (text.trim() === "" ? Number.NaN : Number(text));

/** The unit a number field is read in, shown after its inputs. */
const UNITS: Readonly<Partial<Record<Field, string>>> = { bpm: "BPM", duration_s: "s", loudness_lufs: "LUFS", date_added: "days", last_played: "days" };

function RuleValue({ rule, name, context, onChange }: { rule: Rule; name: string; context: Context; onChange: (rule: Rule) => void }) {
  if (!("value" in rule)) return null;
  const scale = rule.field === "energy" ? 10 : 1;
  const unit = UNITS[rule.field] ? <span className="lib-rule-unit">{UNITS[rule.field]}</span> : null;
  const numberInput = (value: number, label: string, set: (value: number) => void) => (
    <input className="studio-input lib-rules-num" type="number" step="any" aria-label={label} value={Number.isFinite(value) ? Math.round(value * scale * 100) / 100 : ""}
      onChange={(event) => set(num(event.target.value) / scale)} />
  );
  switch (rule.op) {
    case "between":
      return (
        <>
          {numberInput(rule.value[0], `${name} from`, (low) => onChange({ ...rule, value: [low, rule.value[1]] }))}
          <span className="lib-dim">to</span>
          {numberInput(rule.value[1], `${name} to`, (high) => onChange({ ...rule, value: [rule.value[0], high] }))}
          {unit}
        </>
      );
    case "near":
      return (
        <>
          {numberInput(rule.value.bpm, `${name} BPM`, (bpm) => onChange({ ...rule, value: { ...rule.value, bpm } }))}
          {unit}
          <span className="lib-dim">±</span>
          {numberInput(rule.value.pct, `${name} percent`, (pct) => onChange({ ...rule, value: { ...rule.value, pct } }))}
          <span className="lib-dim">%</span>
          <label className="lib-check"><input type="checkbox" checked={rule.value.half_double} onChange={(event) => onChange({ ...rule, value: { ...rule.value, half_double: event.target.checked } })} /> half and double</label>
        </>
      );
    case "has_any": case "has_all": case "has_none": {
      const all = context.tags?.categories.flatMap((category) => category.tags.map((tag) => ({ ...tag, category: category.name }))) ?? [];
      if (all.length === 0) return <span className="lib-dim">The library has no tags yet.</span>;
      return (
        <span className="lib-rule-chips" role="group" aria-label={`${name} tags`}>
          {all.map((tag) => {
            const on = rule.value.includes(tag.uid);
            return (
              <button key={tag.uid} type="button" className="lib-chip" aria-pressed={on} title={`${tag.category}: ${tag.name}`}
                onClick={() => onChange({ ...rule, value: on ? rule.value.filter((uid) => uid !== tag.uid) : [...rule.value, tag.uid] })}>
                {tag.name}
              </button>
            );
          })}
        </span>
      );
    }
    default:
      break;
  }
  switch (rule.field) {
    case "key":
      return (
        <select className="studio-input" aria-label={`${name} key`} value={camelot(rule.value as MusicalKey)} onChange={(event) => onChange({ ...rule, value: parseKey(event.target.value)! } as Rule)}>
          {BY_CAMELOT.map((key) => <option key={camelot(key)} value={camelot(key)}>{camelot(key)}</option>)}
        </select>
      );
    case "colour": {
      const value = rule.value as readonly TrackColour[];
      return (
        <span className="lib-rule-chips" role="group" aria-label={`${name} colours`}>
          {TRACK_COLOURS.map((colour) => {
            const on = value.includes(colour);
            return (
              <button key={colour} type="button" className="lib-chip" aria-pressed={on} onClick={() => onChange({ ...rule, value: on ? value.filter((one) => one !== colour) : [...value, colour] } as Rule)}>
                <Swatch colour={colour} /> {COLOUR_NAME[colour]}
              </button>
            );
          })}
        </span>
      );
    }
    case "has_stems": case "has_cues": case "has_edits": case "analyzed": case "missing": case "grid_locked":
      return (
        <select className="studio-input" aria-label={`${name} value`} value={rule.value ? "yes" : "no"} onChange={(event) => onChange({ ...rule, value: event.target.value === "yes" } as Rule)}>
          <option value="yes">Yes</option>
          <option value="no">No</option>
        </select>
      );
    case "source":
      return (
        <select className="studio-input" aria-label={`${name} source`} value={rule.value as string} onChange={(event) => onChange({ ...rule, value: event.target.value } as Rule)}>
          {context.sources.map((plugin) => <option key={plugin.id} value={plugin.id}>{plugin.name}</option>)}
        </select>
      );
    case "crate":
      return (
        <select className="studio-input" aria-label={`${name} crate`} value={rule.value as Uid} onChange={(event) => onChange({ ...rule, value: event.target.value } as Rule)}>
          {context.crates.filter((crate) => crate.kind !== "smart").map((crate) => <option key={crate.uid} value={crate.uid}>{crate.kind === "folder" ? `${crate.name} (folder)` : crate.name}</option>)}
        </select>
      );
    case "date_added":
    case "last_played":
      return rule.op === "before" || rule.op === "after"
        ? <input className="studio-input" type="date" aria-label={`${name} date`} value={rule.value as string} onChange={(event) => onChange({ ...rule, value: event.target.value } as Rule)} />
        : <>{numberInput(rule.value as number, `${name} days`, (days) => onChange({ ...rule, value: Math.round(days) } as Rule))}{unit}</>;
    default:
      return typeof rule.value === "number"
        ? <>{numberInput(rule.value, `${name} value`, (value) => onChange({ ...rule, value } as Rule))}{unit}</>
        : <input className="studio-input" aria-label={`${name} value`} value={rule.value as string} maxLength={256} onChange={(event) => onChange({ ...rule, value: event.target.value } as Rule)} />;
  }
}
