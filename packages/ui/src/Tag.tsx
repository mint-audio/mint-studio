import { useId, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { Glyph } from "./Glyph";
import { Popover } from "./Popover";
import "./tag.css";

/** How a tag filter chip filters (DESIGN.md, Library: any/all/none per click cycle); `off` does not filter. */
export type TagFilterMode = "off" | "any" | "all" | "none";

const NEXT_MODE: Readonly<Record<TagFilterMode, TagFilterMode>> = { off: "any", any: "all", all: "none", none: "off" };
const MODE_WORD: Readonly<Record<TagFilterMode, string>> = { off: "not filtering", any: "any of", all: "all of", none: "none of" };
const MODE_MARK: Readonly<Record<Exclude<TagFilterMode, "off">, string>> = { any: "Any", all: "All", none: "Not" };

/** The mode a click moves a filter chip to. */
export const nextTagMode = (mode: TagFilterMode): TagFilterMode => NEXT_MODE[mode];

export interface TagChipProps {
  readonly label: string;
  /** The tag's category, printed muted before the name ("Mood · Dark"). */
  readonly category?: string | undefined;
  /** A filter chip: each click cycles off → any → all → none. */
  readonly mode?: TagFilterMode;
  readonly onModeChange?: (mode: TagFilterMode) => void;
  /** A removable chip (in a tag field): a × button that says what it removes. */
  readonly onRemove?: () => void;
  readonly size?: "studio" | "booth";
}

/**
 * A tag. Plain, a filter chip (a button whose mode is printed as a word: Any, All, Not) or removable. The mode is spoken in the name
 * ("Dark, filter: all of"), so it never depends on colour.
 */
export function TagChip({ label, category, mode, onModeChange, onRemove, size = "studio" }: TagChipProps) {
  const text = (
    <>
      {category ? <span className="studio-tag-category">{category}</span> : null}
      <span className="studio-tag-label">{label}</span>
    </>
  );
  if (mode !== undefined && onModeChange) {
    return (
      <button
        type="button"
        className="studio-tag"
        data-mode={mode}
        data-size={size}
        aria-label={`${category ? `${category}: ` : ""}${label}, filter: ${MODE_WORD[mode]}`}
        data-hint={`Filter by ${label}: click for ${MODE_WORD[NEXT_MODE[mode]]}`}
        onClick={() => onModeChange(NEXT_MODE[mode])}
      >
        {mode === "off" ? null : <span className="studio-tag-mode" aria-hidden="true">{MODE_MARK[mode]}</span>}
        {text}
      </button>
    );
  }
  return (
    <span className="studio-tag" data-size={size} data-removable={onRemove ? "" : undefined}>
      {text}
      {onRemove ? (
        <button type="button" className="studio-tag-remove" aria-label={`Remove ${label}`} data-hint={`Remove the tag ${label}`} onClick={onRemove}>
          <Glyph name="close" size={10} />
        </button>
      ) : null}
    </span>
  );
}

export interface TagOption {
  readonly id: string;
  readonly label: string;
  readonly category?: string | undefined;
}

export interface TagInputProps {
  /** Accessible name of the field ("Tags of Night Drive"). */
  readonly label: string;
  readonly value: readonly TagOption[];
  /** Every tag that can be added; those in `value` are left out of the list. */
  readonly options: readonly TagOption[];
  readonly onAdd: (tag: TagOption) => void;
  readonly onRemove: (tag: TagOption) => void;
  /** Lets Enter create a tag that does not exist yet; absent, only listed tags can be added. */
  readonly onCreate?: (label: string) => void;
  readonly placeholder?: string;
  readonly disabled?: boolean;
}

/** How many matches the list shows; typing narrows it. */
const LIST_LIMIT = 50;

/**
 * Tags as removable chips plus a field (`combobox`) that suggests more. ↑/↓ move through the list, Enter adds (or creates), Escape
 * closes the list, Backspace in an empty field removes the last tag.
 */
export function TagInput({ label, value, options, onAdd, onRemove, onCreate, placeholder = "Add a tag", disabled = false }: TagInputProps) {
  const id = useId();
  const field = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const [text, setText] = useState("");
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const query = text.trim().toLowerCase();
  const taken = useMemo(() => new Set(value.map((tag) => tag.id)), [value]);
  const matches = useMemo(() => options
    .filter((tag) => !taken.has(tag.id) && (query === "" || tag.label.toLowerCase().includes(query) || tag.category?.toLowerCase().includes(query)))
    .sort((a, b) => Number(!a.label.toLowerCase().startsWith(query)) - Number(!b.label.toLowerCase().startsWith(query)))
    .slice(0, LIST_LIMIT), [options, taken, query]);
  const exact = options.some((tag) => tag.label.toLowerCase() === query);
  const canCreate = Boolean(onCreate) && query !== "" && !exact;
  const rows = matches.length + (canCreate ? 1 : 0);
  const listed = open && rows > 0;

  const add = (index: number) => {
    const tag = matches[index];
    if (tag) onAdd(tag);
    else if (canCreate) onCreate?.(text.trim());
    else return;
    setText("");
    setActive(0);
    input.current?.focus();
  };

  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    const keys: Record<string, () => void> = {
      ArrowDown: () => { setOpen(true); setActive((now) => (listed ? (now + 1) % rows : 0)); },
      ArrowUp: () => { setOpen(true); setActive((now) => (listed ? (now - 1 + rows) % rows : rows - 1)); },
      Enter: () => { if (listed) add(active); },
      Escape: () => setOpen(false),
      Backspace: () => { const last = value[value.length - 1]; if (text === "" && last) onRemove(last); },
    };
    const handler = keys[event.key];
    if (!handler) return;
    if (event.key === "Backspace" && text !== "") return;
    if (event.key === "Escape" && !listed) return;
    event.preventDefault();
    event.stopPropagation();
    handler();
  };

  const optionId = (index: number) => `${id}-option-${index}`;
  return (
    <div ref={field} className="studio-taginput" data-disabled={disabled || undefined} onClick={() => input.current?.focus()}>
      <ul className="studio-taginput-chips" aria-label={`${label}: ${value.length === 0 ? "none" : value.map((tag) => tag.label).join(", ")}`}>
        {value.map((tag) => (
          <li key={tag.id}><TagChip label={tag.label} category={tag.category} {...(disabled ? {} : { onRemove: () => onRemove(tag) })} /></li>
        ))}
      </ul>
      <input
        ref={input}
        className="studio-taginput-field"
        role="combobox"
        aria-label={label}
        aria-expanded={listed}
        aria-controls={listed ? `${id}-list` : undefined}
        aria-autocomplete="list"
        aria-activedescendant={listed ? optionId(active) : undefined}
        placeholder={placeholder}
        value={text}
        disabled={disabled}
        data-hint={onCreate ? "Type to find or create a tag; Enter adds it" : "Type to find a tag; Enter adds it"}
        onChange={(event) => { setText(event.target.value); setActive(0); setOpen(true); }}
        onFocus={() => setOpen(true)}
        onKeyDown={onKeyDown}
      />
      <Popover open={listed} anchor={field.current} onClose={() => setOpen(false)} label={`${label} suggestions`} role="listbox" initialFocus="none" matchWidth id={`${id}-list`} className="studio-taginput-list">
        {matches.map((tag, index) => (
          <div
            key={tag.id}
            id={optionId(index)}
            role="option"
            aria-selected={index === active}
            className="studio-taginput-option"
            onPointerDown={(event) => event.preventDefault()}
            onPointerEnter={() => setActive(index)}
            onClick={() => add(index)}
          >
            <span className="studio-taginput-option-label">{tag.label}</span>
            {tag.category ? <span className="studio-taginput-option-category">{tag.category}</span> : null}
          </div>
        ))}
        {canCreate ? (
          <div
            id={optionId(matches.length)}
            role="option"
            aria-selected={active === matches.length}
            className="studio-taginput-option"
            data-create=""
            onPointerDown={(event) => event.preventDefault()}
            onPointerEnter={() => setActive(matches.length)}
            onClick={() => add(matches.length)}
          >
            <Glyph name="plus" size={12} />
            <span className="studio-taginput-option-label">Create “{text.trim()}”</span>
          </div>
        ) : null}
      </Popover>
    </div>
  );
}
