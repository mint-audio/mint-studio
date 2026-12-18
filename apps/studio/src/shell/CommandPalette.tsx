import { HoldRing, useHold } from "@mint-studio/ui";
import { useEffect, useId, useMemo, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import type { CommandSpec, Workspace } from "../bridge/control";
import { isMac } from "../commands/keymap";
import { shortcutLabel } from "../commands/registry";
import { Icon } from "../components/Icon";
import { useServices, useStore } from "../services";
import { anyAudible } from "./audible";
import { useHint } from "./hints";
import { commandForm, commandGroup, paletteCommands, SCOPE_TITLES, searchCommands, type ParamField, type PaletteRecents } from "./paletteModel";
import "./palette.css";

const LIMIT = 60;

type Values = Readonly<Record<string, unknown>>;

const fieldLabel = (name: string) => name.replace(/_/g, " ").replace(/^./, (first) => first.toUpperCase());

function FieldInput({ field, value, onChange, selection }: {
  field: ParamField; value: unknown; onChange: (value: unknown) => void; selection: { readonly tracks: number; readonly crate: boolean };
}) {
  const id = useId();
  const label = `${fieldLabel(field.name)}${field.required ? "" : " (optional)"}`;
  if (field.kind === "deck" || field.kind === "choice") {
    const options = field.kind === "deck" ? [1, 2, 3, 4].map((deck) => ({ value: deck, label: `Deck ${"ABCD"[deck - 1]}` })) : field.options;
    return (
      <fieldset className="palette-field">
        <legend>{label}</legend>
        <div className="palette-choices">
          {options.map((option) => (
            <button key={String(option.value)} type="button" className="palette-choice" aria-pressed={value === option.value} onClick={() => onChange(value === option.value && !field.required ? undefined : option.value)}>
              {option.label}
            </button>
          ))}
        </div>
      </fieldset>
    );
  }
  if (field.kind === "boolean") {
    return (
      <label className="palette-field palette-check" htmlFor={id}>
        <input id={id} type="checkbox" checked={value === true} onChange={(event) => onChange(event.target.checked)} />
        <span>{label}</span>
      </label>
    );
  }
  if (field.kind === "selection") {
    const text = field.from === "crate" ? (selection.crate ? "The open crate" : "Open a crate in the library first")
      : selection.tracks === 0 ? "Select tracks in the library first"
      : field.from === "track" ? "The first selected track" : `${selection.tracks} selected track${selection.tracks === 1 ? "" : "s"}`;
    return (
      <div className="palette-field">
        <span className="palette-field-label">{label}</span>
        <span className="palette-selection" data-missing={(field.from === "crate" ? !selection.crate : selection.tracks === 0) || undefined}>{text}</span>
      </div>
    );
  }
  const range = field.kind === "number" ? [field.min, field.max].every((one) => one !== null) ? ` ${field.min} to ${field.max}` : "" : "";
  return (
    <label className="palette-field" htmlFor={id}>
      <span className="palette-field-label">{label}{range ? <span className="palette-range">{range}</span> : null}</span>
      <input
        id={id} className="studio-input palette-input-field" type={field.kind === "number" ? "number" : "text"} value={value === undefined ? "" : String(value)}
        {...(field.kind === "number" ? { min: field.min ?? undefined, max: field.max ?? undefined, step: field.integer ? 1 : "any" } : { maxLength: field.maxLength ?? undefined })}
        onChange={(event) => onChange(event.target.value === "" ? undefined : field.kind === "number" ? Number(event.target.value) : event.target.value)}
      />
    </label>
  );
}

/** A command whose params are all optional runs straight from the list, with the defaults the owner applies. */
const asksNothing = (spec: CommandSpec): boolean => commandForm(spec).fields.every((field) => !field.required);

/** The value a field sends, or why it cannot be sent. */
function check(field: ParamField, value: unknown, bound: { readonly tracks: readonly string[]; readonly crate: string | null }): { ok: true; value: unknown } | { ok: false; why: string } {
  if (field.kind === "selection") {
    const picked = field.from === "crate" ? bound.crate : field.from === "track" ? bound.tracks[0] ?? null : bound.tracks.length > 0 ? bound.tracks : null;
    if (picked === null) return field.required ? { ok: false, why: field.from === "crate" ? "Open a crate in the library first." : "Select tracks in the library first." } : { ok: true, value: undefined };
    return { ok: true, value: picked };
  }
  if (value === undefined) return field.required ? { ok: false, why: `${fieldLabel(field.name)} is needed.` } : { ok: true, value: undefined };
  if (field.kind === "number") {
    const number = Number(value);
    if (!Number.isFinite(number) || (field.integer && !Number.isInteger(number))) return { ok: false, why: `${fieldLabel(field.name)} must be a${field.integer ? " whole" : ""} number.` };
    if ((field.min !== null && number < field.min) || (field.max !== null && number > field.max)) return { ok: false, why: `${fieldLabel(field.name)} must be between ${field.min} and ${field.max}.` };
    if (field.notZero && number === 0) return { ok: false, why: `${fieldLabel(field.name)} cannot be 0.` };
    return { ok: true, value: number };
  }
  return { ok: true, value };
}

export interface CommandPaletteProps {
  readonly workspace: Workspace;
  readonly recents: PaletteRecents;
  readonly onClose: () => void;
}

/**
 * `Ctrl+K`: every command of the registry a person can run by name, fuzzy-searched on title and id, with its group, scope and keys
 * (DESIGN.md, Command palette). Not modal: decks stay operable and a click outside closes it. In Booth it lists only Booth commands, and
 * one that would silence an audible deck runs only after a hold.
 */
export function CommandPalette({ workspace, recents, onClose }: CommandPaletteProps) {
  const { commands, studio, view } = useServices();
  const say = useHint();
  const root = useRef<HTMLElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const listId = useId();
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const [form, setForm] = useState<{ spec: CommandSpec; values: Values; why: string | null } | null>(null);
  const connected = useStore(studio.state, (state) => state.connection === "connected");
  const audible = useStore(studio.state, anyAudible);
  const selection = useStore(view, (state) => state.selection);
  const focusDeck = useStore(view, (state) => state.focusDeck);
  const mac = isMac();

  const all = useMemo(() => paletteCommands(workspace), [workspace]);
  const shown = useMemo(() => searchCommands(all, query, recents.list).slice(0, LIMIT), [all, query, recents]);
  const current = shown[Math.min(active, shown.length - 1)] ?? null;

  const unavailable = (spec: CommandSpec): string | null =>
    spec.scope === "engine" && !connected ? "The audio engine is off" : !commands.available(spec) ? "Nothing on screen handles it now" : null;
  const needsHold = (spec: CommandSpec) => workspace === "booth" && spec.stops_music && audible;

  useEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    input.current?.focus();
    const onPointer = (event: PointerEvent) => { if (!root.current?.contains(event.target as Node)) onClose(); };
    window.addEventListener("pointerdown", onPointer);
    return () => {
      window.removeEventListener("pointerdown", onPointer);
      if (root.current?.contains(document.activeElement) || document.activeElement === document.body) before?.focus();
    };
  }, [onClose]);

  useEffect(() => setActive(0), [query]);

  const formRef = useRef<HTMLFormElement>(null);
  const formSpec = form?.spec.id;
  useEffect(() => {
    if (formSpec) formRef.current?.querySelector<HTMLElement>("input, button[aria-pressed], .studio-button-primary")?.focus();
  }, [formSpec]);

  const execute = (spec: CommandSpec, params: Values) => {
    onClose();
    void recents.used(spec.id).catch(() => undefined);
    void commands.run(spec.id, params).then((response) => {
      if (!response.ok) studio.fail(spec.label, response.error.message);
      else say(`${spec.label}: done`);
    });
  };

  const choose = (spec: CommandSpec) => {
    const why = unavailable(spec);
    if (why) return say(`${spec.label}: ${why.toLowerCase()}.`);
    const { fields, blocked } = commandForm(spec);
    if (blocked) return say(`${spec.label} needs a ${fieldLabel(blocked).toLowerCase()}: run it from its panel.`);
    if (asksNothing(spec)) return execute(spec, {});
    const values: Record<string, unknown> = {};
    for (const field of fields) {
      if (field.kind === "deck" && field.required) values[field.name] = focusDeck ?? 1;
      if (field.kind === "choice" && field.required) values[field.name] = field.options[0]?.value;
    }
    setForm({ spec, values, why: null });
  };

  const submit = (event?: FormEvent) => {
    event?.preventDefault();
    if (!form) return;
    const params: Record<string, unknown> = {};
    for (const field of commandForm(form.spec).fields) {
      const result = check(field, form.values[field.name], { tracks: selection.tracks, crate: selection.crate });
      if (!result.ok) return setForm({ ...form, why: result.why });
      if (result.value !== undefined) params[field.name] = result.value;
    }
    execute(form.spec, params);
  };

  const listHold = useHold({
    required: current !== null && needsHold(current) && asksNothing(current),
    onConfirm: () => { if (current) execute(current, {}); },
    onCancel: () => { if (current) say(`Hold to run ${current.label.toLowerCase()}: a deck is playing.`); },
  });
  const formHold = useHold({
    required: form !== null && needsHold(form.spec),
    onConfirm: () => submit(),
    onCancel: () => { if (form) say(`Hold to run ${form.spec.label.toLowerCase()}: a deck is playing.`); },
  });

  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      onClose();
      return;
    }
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const step = event.key === "ArrowDown" ? 1 : -1;
      setActive((at) => (Math.min(at, shown.length - 1) + step + shown.length) % Math.max(1, shown.length));
      return;
    }
    if (event.code === "Enter" || event.code === "NumpadEnter") {
      if (!current) return;
      if (needsHold(current) && asksNothing(current) && !unavailable(current)) {
        listHold.props.onKeyDown(event);
        return;
      }
      event.preventDefault();
      if (!event.repeat) choose(current);
    }
  };

  useEffect(() => {
    document.getElementById(`${listId}-${Math.min(active, shown.length - 1)}`)?.scrollIntoView?.({ block: "nearest" });
  }, [active, listId, shown.length]);

  return (
    <section ref={root} className="palette" aria-label="Command palette" data-workspace={workspace}>
      {form ? (
        <form
          ref={formRef} className="palette-form" aria-label={form.spec.label} onSubmit={submit}
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              event.preventDefault();
              event.stopPropagation();
              setForm(null);
              requestAnimationFrame(() => input.current?.focus());
            }
          }}
        >
          <header className="palette-form-head">
            <button type="button" className="studio-button studio-button-ghost icon-button" aria-label="Back to commands" onClick={() => setForm(null)}><Icon name="left" size={16} /></button>
            <span className="palette-form-title">{form.spec.label}</span>
            <span className="palette-meta">{commandGroup(form.spec)} · {SCOPE_TITLES[form.spec.scope]}</span>
          </header>
          <div className="palette-fields">
            {commandForm(form.spec).fields.map((field) => (
              <FieldInput
                key={field.name} field={field} value={form.values[field.name]} selection={{ tracks: selection.tracks.length, crate: selection.crate !== null }}
                onChange={(value) => setForm({ ...form, why: null, values: { ...form.values, [field.name]: value } })}
              />
            ))}
          </div>
          <footer className="palette-form-foot">
            <span className="palette-why" role="status">{form.why ?? ""}</span>
            {needsHold(form.spec) ? (
              <button type="button" className="studio-button studio-button-primary studio-hold" data-holding={formHold.holding || undefined} aria-description="Hold to confirm" {...formHold.props}>
                Hold to run<HoldRing />
              </button>
            ) : <button type="submit" className="studio-button studio-button-primary">Run</button>}
          </footer>
        </form>
      ) : (
        <>
          <div className="palette-search">
            <Icon name="search" size={18} />
            <input
              ref={input} className="palette-input" type="text" role="combobox" aria-expanded="true" aria-controls={listId} aria-autocomplete="list"
              aria-label="Search commands" placeholder={workspace === "booth" ? "Search Booth commands" : "Search commands"} value={query}
              aria-activedescendant={current ? `${listId}-${Math.min(active, shown.length - 1)}` : undefined}
              onChange={(event) => setQuery(event.target.value)} onKeyDown={onKeyDown}
              onKeyUp={(event) => { if (event.code === "Enter" || event.code === "NumpadEnter") listHold.props.onKeyUp(event); }}
              onBlur={listHold.props.onBlur}
            />
            <kbd className="palette-kbd">Esc</kbd>
          </div>
          <ul id={listId} className="palette-list" role="listbox" aria-label="Commands">
            {shown.map((spec, at) => {
              const why = unavailable(spec);
              const selected = at === Math.min(active, shown.length - 1);
              const hold = needsHold(spec) && asksNothing(spec);
              const recent = query.trim() === "" && recents.list.includes(spec.id);
              const shortcut = spec.shortcuts?.[0];
              return (
                <li
                  key={spec.id} id={`${listId}-${at}`} role="option" aria-selected={selected} aria-disabled={why !== null || undefined}
                  className="palette-option studio-hold" data-holding={selected && listHold.holding ? true : undefined}
                  data-hint={why ?? (hold ? `Hold to run ${spec.label.toLowerCase()}` : spec.id)}
                  onPointerEnter={() => setActive(at)}
                  {...(hold && selected && !why ? { onPointerDown: listHold.props.onPointerDown, onPointerUp: listHold.props.onPointerUp, onPointerLeave: listHold.props.onPointerLeave, onPointerCancel: listHold.props.onPointerCancel } : { onClick: () => choose(spec) })}
                >
                  <span className="palette-label">{spec.label}</span>
                  {recent ? <span className="palette-recent">Recent</span> : null}
                  <span className="palette-meta">{why ?? `${commandGroup(spec)} · ${SCOPE_TITLES[spec.scope]}`}</span>
                  {hold ? <span className="palette-hold-tag"><Icon name="warning" size={12} />Hold</span> : null}
                  {shortcut ? <kbd className="palette-kbd">{shortcutLabel(shortcut, mac)}</kbd> : <span className="palette-kbd-slot" aria-hidden="true" />}
                  {hold ? <HoldRing /> : null}
                </li>
              );
            })}
            {shown.length === 0 ? <li className="palette-empty" role="presentation">No command matches “{query}”.</li> : null}
          </ul>
          <p className="palette-foot" aria-hidden="true"><kbd>↑</kbd><kbd>↓</kbd> choose · <kbd>Enter</kbd> run · {workspace === "booth" ? "Booth commands only" : `${all.length} commands`}</p>
        </>
      )}
    </section>
  );
}
