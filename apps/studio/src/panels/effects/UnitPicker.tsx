import { useEffect, useId, useLayoutEffect, useRef, useState, type CSSProperties, type KeyboardEvent } from "react";
import type { FxUnit } from "../../bridge/engine";
import { Icon } from "../../components/Icon";

interface Choice {
  readonly id: string | null;
  readonly name: string;
  readonly release: boolean;
}

export interface UnitPickerProps {
  /** The slot's name, e.g. "Deck A slot 1". */
  readonly slot: string;
  readonly catalog: readonly FxUnit[];
  readonly unitId: string | null;
  readonly unit: FxUnit | undefined;
  readonly onChoose: (unit: string | null) => void;
  readonly booth?: boolean;
  readonly command: string;
}

/** Space kept between the trigger and the list, and from the window's edges. */
const GAP = 4;

/**
 * The slot's unit picker: a button opening a popover list of the catalog's units by name (DESIGN.md, Effects). Not modal: an outside
 * click, `Tab` or `Esc` closes it (`Esc` returns focus to the button), and nothing else on screen is blocked.
 */
export function UnitPicker({ slot, catalog, unitId, unit, onChoose, booth = false, command }: UnitPickerProps) {
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const [place, setPlace] = useState<CSSProperties>({});
  const trigger = useRef<HTMLButtonElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const id = useId();
  const choices: readonly Choice[] = [{ id: null, name: "No effect", release: false }, ...catalog.map((one) => ({ id: one.id, name: one.name, release: one.release }))];
  const current = Math.max(0, choices.findIndex((choice) => choice.id === unitId));
  const shown = unitId === null ? (booth ? "Add effect" : "Choose effect") : unit ? unit.name : `Unknown: ${unitId}`;

  const close = (refocus: boolean) => {
    setOpen(false);
    if (refocus) trigger.current?.focus();
  };

  useLayoutEffect(() => {
    if (!open || !trigger.current || !list.current) return;
    const at = trigger.current.getBoundingClientRect();
    const height = list.current.offsetHeight;
    const below = window.innerHeight - at.bottom - GAP;
    const top = below >= height || below >= at.top ? at.bottom + GAP : Math.max(GAP, at.top - GAP - height);
    const width = Math.max(at.width, booth ? 280 : 200);
    setPlace({ top, left: Math.min(at.left, window.innerWidth - width - GAP), minWidth: width, maxHeight: Math.max(160, Math.max(below, at.top - GAP) - GAP) });
    list.current.querySelector<HTMLElement>(`[data-index="${current}"]`)?.focus();
  }, [open, booth, current]);

  useEffect(() => {
    if (!open) return;
    const outside = (event: PointerEvent) => {
      const target = event.target as Node;
      if (!list.current?.contains(target) && !trigger.current?.contains(target)) setOpen(false);
    };
    document.addEventListener("pointerdown", outside);
    return () => document.removeEventListener("pointerdown", outside);
  }, [open]);

  const move = (to: number) => {
    const next = (to + choices.length) % choices.length;
    setActive(next);
    list.current?.querySelector<HTMLElement>(`[data-index="${next}"]`)?.focus();
  };

  const pick = (choice: Choice) => {
    close(true);
    if (choice.id !== unitId) onChoose(choice.id);
  };

  const onListKey = (event: KeyboardEvent) => {
    const keys: Record<string, () => void> = {
      ArrowDown: () => move(active + 1), ArrowUp: () => move(active - 1), Home: () => move(0), End: () => move(choices.length - 1),
      Escape: () => close(true), Enter: () => pick(choices[active]!), " ": () => pick(choices[active]!),
    };
    if (event.key === "Tab") {
      setOpen(false);
      return;
    }
    const run = keys[event.key];
    if (!run) return;
    event.preventDefault();
    event.stopPropagation();
    run();
  };

  return (
    <div className={`fx-picker${booth ? " fx-picker-booth" : ""}`}>
      <button
        ref={trigger}
        type="button"
        className="fx-picker-button"
        data-empty={unitId === null || undefined}
        data-unknown={(unitId !== null && !unit) || undefined}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? `${id}-list` : undefined}
        aria-label={`${slot} effect: ${unitId === null ? "none" : shown}`}
        data-hint={`Choose the effect in ${slot}`}
        data-command={command}
        onClick={() => {
          setActive(current);
          setOpen((was) => !was);
        }}
        onKeyDown={(event) => {
          if (event.key === "ArrowDown" && !open) {
            event.preventDefault();
            setActive(current);
            setOpen(true);
          }
        }}
      >
        <span className="fx-picker-name">{shown}</span>
        <svg className="fx-picker-chevron" viewBox="0 0 24 24" aria-hidden="true"><path d="M7 10l5 5 5-5" /></svg>
      </button>
      {open ? (
        <ul ref={list} id={`${id}-list`} className="fx-picker-list" role="listbox" aria-label={`Effects for ${slot}`} style={place} onKeyDown={onListKey}>
          {choices.map((choice, index) => (
            <li
              key={choice.id ?? "none"}
              role="option"
              tabIndex={index === active ? 0 : -1}
              data-index={index}
              aria-selected={choice.id === unitId}
              className="fx-picker-option"
              data-none={choice.id === null || undefined}
              onClick={() => pick(choice)}
              onFocus={() => setActive(index)}
            >
              <span className="fx-picker-option-name">{choice.name}</span>
              {choice.release ? (
                <span className="fx-picker-release" title="Has echo out: the deck can pause on the beat while this effect's tail rings on">
                  <Icon name="wave" size={14} />
                  <span className="visually-hidden">, has echo out</span>
                </span>
              ) : null}
              {choice.id === unitId ? <svg className="fx-picker-check" viewBox="0 0 24 24" aria-hidden="true"><path d="M5 12.5l4.5 4.5L19 7" /></svg> : null}
            </li>
          ))}
        </ul>
      ) : null}
    </div>
  );
}
