import { HoldRing, useHold } from "@mint-studio/ui";
import { useEffect, useId, useMemo, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import type { CommandSpec, Workspace } from "../bridge/control";
import { isMac, KEY_BINDINGS, type KeyBinding } from "../commands/keymap";
import { shortcutLabel } from "../commands/registry";
import { Icon } from "../components/Icon";
import { useServices, useStore } from "../services";
import { anyAudible } from "./audible";
import { useVisibleDecks } from "../workspace/useProfile";
import { useHint } from "./hints";
import { PathField, SetField } from "./paletteFields";
import { setControllerFor } from "../panels/set/setStore";
import { commandForm, commandGroup, entryShortcut, paletteEntries, paramLabel, SCOPE_TITLES, searchCommands, type PaletteEntry, type ParamField, type PaletteRecents } from "./paletteModel";
import { PANEL_COMMANDS } from "./panelCommands";
import "./palette.css";

const LIMIT = 60;

type Values = Readonly<Record<string, unknown>>;

const fieldLabel = (name: string) => name.replace(/_/g, " ").replace(/^./, (first) => first.toUpperCase());

function FieldInput({ field, value, onChange, selection }: {
  field: ParamField; value: unknown; onChange: (value: unknown) => void; selection: { readonly tracks: number; readonly crate: boolean };
}) {
  const id = useId();
  const label = `${paramLabel(field)}${field.required ? "" : " (optional)"}`;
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
  if (field.kind === "path") return <PathField field={field} label={label} value={value} onChange={onChange} />;
  if (field.kind === "selection" && field.from === "set") return <SetField label={label} />;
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

/** A row's group and scope ("Mixer · Engine"), once when they are the same word ("Library"). */
const commandMeta = (spec: CommandSpec): string => {
  const group = commandGroup(spec);
  const scope = SCOPE_TITLES[spec.scope];
  return group === scope ? group : `${group} · ${scope}`;
};

/** The fields a row still asks for: a deck's row already names its deck. */
const fieldsOf = (entry: PaletteEntry): readonly ParamField[] => commandForm(entry.spec).fields.filter((field) => !(entry.deck !== null && field.kind === "deck" && field.name === "deck"));

/** A row whose remaining params are all optional runs straight from the list, with the defaults the owner applies. */
const asksNothing = (entry: PaletteEntry): boolean => fieldsOf(entry).every((field) => !field.required);

/** What a row sends before any field: its deck. */
const presetOf = (entry: PaletteEntry): Values => (entry.deck === null ? {} : { deck: entry.deck });

/** The value a field sends, or why it cannot be sent. */
function check(field: ParamField, value: unknown, bound: { readonly tracks: readonly string[]; readonly crate: string | null; readonly set: () => string | null }): { ok: true; value: unknown } | { ok: false; why: string } {
  if (field.kind === "selection" && field.from === "set") {
    const set = bound.set();
    return set === null ? (field.required ? { ok: false, why: "Save or open a set in the Set panel first." } : { ok: true, value: undefined }) : { ok: true, value: set };
  }
  if (field.kind === "selection") {
    const picked = field.from === "crate" ? bound.crate : field.from === "track" ? bound.tracks[0] ?? null : bound.tracks.length > 0 ? bound.tracks : null;
    if (picked === null) return field.required ? { ok: false, why: field.from === "crate" ? "Open a crate in the library first." : "Select tracks in the library first." } : { ok: true, value: undefined };
    return { ok: true, value: picked };
  }
  if (value === undefined) return field.required ? { ok: false, why: `${field.kind === "path" ? `Choose ${paramLabel(field).toLowerCase()}` : `${paramLabel(field)} is needed`}.` } : { ok: true, value: undefined };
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
  /** The keys in use (the profile's); the registry's defaults when absent. */
  readonly bindings?: readonly KeyBinding[];
  readonly onClose: () => void;
}

/**
 * `Ctrl+K`: every command of the registry a person can run by name, fuzzy-searched on title and id, with its group, scope and keys
 * (DESIGN.md, Command palette). Not modal: decks stay operable and a click outside closes it. In Booth it lists only Booth commands, and
 * one that would silence an audible deck runs only after a hold.
 */
export function CommandPalette({ workspace, recents, bindings = KEY_BINDINGS, onClose }: CommandPaletteProps) {
  const services = useServices();
  const { commands, studio, view } = services;
  const say = useHint();
  const root = useRef<HTMLElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const listId = useId();
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const [form, setForm] = useState<{ entry: PaletteEntry; values: Values } | null>(null);
  // The control that had focus when the palette opened, read on the first render (before the input takes focus), gets it back on close.
  const [trigger] = useState(() => document.activeElement as HTMLElement | null);
  const connected = useStore(studio.state, (state) => state.connection === "connected");
  const audible = useStore(studio.state, anyAudible);
  const selection = useStore(view, (state) => state.selection);
  const focusDeck = useStore(view, (state) => state.focusDeck);
  // The Set panel's open set, so a form waiting for one becomes ready the moment it is saved or opened.
  const openSet = useStore(setControllerFor(services).state, (state) => state.saved?.uid ?? null);
  const mac = isMac();
  const decks = useVisibleDecks();

  const all = useMemo(() => paletteEntries(workspace, decks), [workspace, decks]);
  const matches = useMemo(() => searchCommands(all, query, recents.list), [all, query, recents]);
  const shown = useMemo(() => matches.slice(0, LIMIT), [matches]);
  const current = shown[Math.min(active, shown.length - 1)] ?? null;

  const unavailable = (spec: CommandSpec): string | null =>
    spec.scope === "engine" && !connected ? "The audio engine is off" : !commands.available(spec) ? "Nothing on screen handles it now" : null;
  const needsHold = (spec: CommandSpec) => workspace === "booth" && spec.stops_music && audible;

  useEffect(() => {
    input.current?.focus();
    const element = root.current;
    const onPointer = (event: PointerEvent) => { if (!element?.contains(event.target as Node)) onClose(); };
    // Focus leaving it (Tab past its last control, F6, a script) closes it too, so it never stays open over the desk with focus elsewhere.
    // Focus dropped to the page (the focused row or field went away) is checked once it settles: the form takes it on the next frame.
    let settle: ReturnType<typeof setTimeout> | null = null;
    const onFocusOut = (event: FocusEvent) => {
      const to = event.relatedTarget;
      if (to instanceof Node) {
        if (!element?.contains(to)) onClose();
        return;
      }
      if (settle) clearTimeout(settle);
      settle = setTimeout(() => {
        const now = document.activeElement;
        if (document.hasFocus() && element?.isConnected && (!now || now === document.body)) onClose();
      }, 50);
    };
    window.addEventListener("pointerdown", onPointer);
    element?.addEventListener("focusout", onFocusOut);
    return () => {
      window.removeEventListener("pointerdown", onPointer);
      element?.removeEventListener("focusout", onFocusOut);
      if (settle) clearTimeout(settle);
    };
  }, [onClose]);

  // On close (Escape, a click outside, a command run), focus goes back to the trigger unless something else took it meanwhile.
  useEffect(() => () => {
    const lost = document.activeElement === null || document.activeElement === document.body || !document.activeElement.isConnected;
    if (lost && trigger?.isConnected) trigger.focus();
  }, [trigger]);

  useEffect(() => setActive(0), [query]);

  const formRef = useRef<HTMLFormElement>(null);
  const formSpec = form?.entry.key;
  useEffect(() => {
    if (formSpec) formRef.current?.querySelector<HTMLElement>("input, button[aria-pressed], .studio-button-primary")?.focus();
  }, [formSpec]);

  const execute = (entry: PaletteEntry, params: Values) => {
    onClose();
    void recents.used(entry.key).catch(() => undefined);
    void commands.run(entry.spec.id, { ...presetOf(entry), ...params }).then((response) => {
      if (!response.ok) studio.fail(entry.label, response.error.message);
      else say(`${entry.label}: done`);
    });
  };

  const choose = (entry: PaletteEntry) => {
    const why = unavailable(entry.spec);
    if (why) return say(`${entry.label}: ${why.toLowerCase()}.`);
    const opener = PANEL_COMMANDS[entry.spec.id];
    if (opener) {
      onClose();
      void recents.used(entry.key).catch(() => undefined);
      void opener(services).then((response) => { if (!response.ok) studio.fail(entry.label, response.error.message); });
      return;
    }
    const { blocked } = commandForm(entry.spec);
    if (blocked) return say(`${entry.label} needs a ${fieldLabel(blocked).toLowerCase()}: run it from its panel.`);
    if (asksNothing(entry)) return execute(entry, {});
    const values: Record<string, unknown> = {};
    for (const field of fieldsOf(entry)) {
      if (field.kind === "deck" && field.required) values[field.name] = focusDeck ?? 1;
      if (field.kind === "choice" && field.required) values[field.name] = field.options[0]?.value;
    }
    setForm({ entry, values });
  };

  /** The params a form sends, or the first reason it cannot run yet. */
  const formParams = (open: NonNullable<typeof form>): { ok: true; params: Values } | { ok: false; why: string } => {
    const params: Record<string, unknown> = {};
    for (const field of fieldsOf(open.entry)) {
      const result = check(field, open.values[field.name], { tracks: selection.tracks, crate: selection.crate, set: () => openSet });
      if (!result.ok) return result;
      if (result.value !== undefined) params[field.name] = result.value;
    }
    return { ok: true, params };
  };
  const ready = form ? formParams(form) : null;

  const submit = (event?: FormEvent) => {
    event?.preventDefault();
    // A form that cannot run yet already says why in its status line.
    if (form && ready?.ok) execute(form.entry, ready.params);
  };

  const listHold = useHold({
    required: current !== null && needsHold(current.spec) && asksNothing(current),
    onConfirm: () => { if (current) execute(current, {}); },
    onCancel: () => { if (current) say(`Hold to run ${current.label}: a deck is playing.`); },
  });
  const formHold = useHold({
    required: form !== null && needsHold(form.entry.spec),
    disabled: ready !== null && !ready.ok,
    onConfirm: () => submit(),
    onCancel: () => { if (form) say(`Hold to run ${form.entry.label}: a deck is playing.`); },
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
      if (needsHold(current.spec) && asksNothing(current) && !unavailable(current.spec)) {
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
          ref={formRef} className="palette-form" aria-label={form.entry.label} onSubmit={submit}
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
            <span className="palette-form-title">{form.entry.label}</span>
            <span className="palette-meta">{commandMeta(form.entry.spec)}</span>
          </header>
          <div className="palette-fields">
            {fieldsOf(form.entry).map((field) => (
              <FieldInput
                key={field.name} field={field} value={form.values[field.name]} selection={{ tracks: selection.tracks.length, crate: selection.crate !== null }}
                onChange={(value) => setForm({ ...form, values: { ...form.values, [field.name]: value } })}
              />
            ))}
          </div>
          <footer className="palette-form-foot">
            {/* What is still missing shows before Run is pressed; Run stays focusable (its reason is read) but does nothing until then. */}
            <span className="palette-why" role="status">{ready && !ready.ok ? ready.why : ""}</span>
            {needsHold(form.entry.spec) ? (
              <button
                type="button" className="studio-button studio-button-primary studio-hold" data-holding={formHold.holding || undefined} aria-description="Hold to confirm"
                aria-disabled={(ready !== null && !ready.ok) || undefined} {...formHold.props}
              >
                Hold to run<HoldRing />
              </button>
            ) : <button type="submit" className="studio-button studio-button-primary" aria-disabled={(ready !== null && !ready.ok) || undefined}>Run</button>}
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
            {shown.map((entry, at) => {
              const { spec } = entry;
              const why = unavailable(spec);
              const selected = at === Math.min(active, shown.length - 1);
              const hold = needsHold(spec) && asksNothing(entry);
              const recent = query.trim() === "" && recents.list.includes(entry.key);
              const shortcut = entryShortcut(entry, bindings);
              return (
                <li
                  key={entry.key} id={`${listId}-${at}`} role="option" aria-selected={selected} aria-disabled={why !== null || undefined}
                  className="palette-option studio-hold" data-holding={selected && listHold.holding ? true : undefined}
                  data-hint={why ? `${entry.label} · ${why}` : [hold ? `Hold to run ${entry.label}` : entry.label, shortcut ? shortcutLabel(shortcut, mac) : null].filter(Boolean).join(" · ")}
                  onPointerEnter={() => setActive(at)}
                  {...(hold && selected && !why ? { onPointerDown: listHold.props.onPointerDown, onPointerUp: listHold.props.onPointerUp, onPointerLeave: listHold.props.onPointerLeave, onPointerCancel: listHold.props.onPointerCancel } : { onClick: () => choose(entry) })}
                >
                  <span className="palette-label">{entry.label}</span>
                  {recent ? <span className="palette-recent">Recent</span> : null}
                  <span className="palette-meta">{why ?? commandMeta(spec)}</span>
                  {hold ? <span className="palette-hold-tag"><Icon name="warning" size={12} />Hold</span> : null}
                  {shortcut ? <kbd className="palette-kbd">{shortcutLabel(shortcut, mac)}</kbd> : null}
                  {hold ? <HoldRing /> : null}
                </li>
              );
            })}
            {shown.length === 0 ? <li className="palette-empty" role="presentation">No command matches “{query}”.</li> : null}
          </ul>
          <p className="palette-foot" aria-hidden="true"><kbd>↑</kbd><kbd>↓</kbd> choose · <kbd>Enter</kbd> run · {query.trim() === "" ? `${all.length}` : `${matches.length} of ${all.length}`}{workspace === "booth" ? " Booth commands" : " commands"}</p>
        </>
      )}
    </section>
  );
}
