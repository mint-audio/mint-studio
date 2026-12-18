import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import type { DeckId } from "../../bridge/engine";
import { DECK_LETTER } from "../../components/format";
import type { StemsEntry } from "./laneData";
import { COLOUR_LABEL, COLOUR_MODES, COLOUR_SHORT, type ColourMode } from "./laneModel";

const WHY_NO_STEMS: Readonly<Record<StemsEntry["state"], string>> = {
  none: "Split stems first", pending: "Reading the stems waveform", failed: "The stems waveform could not be read", unavailable: "No stems waveform", ready: "",
};

/**
 * The lane menu (DESIGN.md, Waveforms: colour modes in the lane menu): the rail button names the deck and the mode, and opens a menu of
 * the three modes. Not modal: outside clicks and `Esc` close it, focus returns to the button.
 */
export function LaneMenu({ deck, mode, chosen, stems, live, onMode }: {
  deck: DeckId; mode: ColourMode; chosen: ColourMode | undefined; stems: StemsEntry | null; live: boolean; onMode: (mode: ColourMode) => void;
}) {
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const id = useId();
  const letter = DECK_LETTER[deck]!;
  const stemsReady = stems?.state === "ready";

  useEffect(() => {
    if (!open) return;
    menu.current?.querySelector<HTMLElement>('[aria-checked="true"]:not([aria-disabled="true"]), [role="menuitemradio"]:not([aria-disabled="true"])')?.focus();
    const outside = (event: PointerEvent) => {
      if (!menu.current?.contains(event.target as Node) && !button.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", outside);
    return () => document.removeEventListener("pointerdown", outside);
  }, [open]);

  const close = () => {
    setOpen(false);
    button.current?.focus();
  };

  const choose = (next: ColourMode) => {
    if (next === "stems" && !stemsReady) return;
    onMode(next);
    close();
  };

  const onMenuKey = (event: KeyboardEvent<HTMLDivElement>) => {
    const items = [...(menu.current?.querySelectorAll<HTMLElement>('[role="menuitemradio"]') ?? [])];
    const at = items.indexOf(document.activeElement as HTMLElement);
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      close();
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const step = event.key === "ArrowDown" ? 1 : -1;
      items[(at + step + items.length) % items.length]?.focus();
    } else if (event.key === "Home" || event.key === "End") {
      event.preventDefault();
      items[event.key === "Home" ? 0 : items.length - 1]?.focus();
    } else if (event.key === "Tab") setOpen(false);
  };

  const label = `Deck ${letter} lane colours: ${COLOUR_LABEL[mode]}${chosen ? "" : " (automatic)"}`;
  return (
    <div className="wave-menu">
      <button
        ref={button}
        type="button"
        className="wave-rail-button"
        data-deck={deck}
        aria-label={label}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-controls={open ? id : undefined}
        data-hint={`${label}. Change how deck ${letter}'s waveform is coloured`}
        onClick={() => setOpen((was) => !was)}
      >
        <span className="deck-chip" data-deck={deck} aria-hidden="true">{letter}</span>
        {live ? <span className="wave-rail-mode" aria-hidden="true">{COLOUR_SHORT[mode]}</span> : null}
      </button>
      {open ? (
        <div ref={menu} id={id} className="wave-menu-popover" role="menu" aria-label={`Deck ${letter} lane colours`} onKeyDown={onMenuKey}>
          {COLOUR_MODES.map((option) => {
            const disabled = option === "stems" && !stemsReady;
            return (
              <div
                key={option}
                role="menuitemradio"
                tabIndex={-1}
                className="wave-menu-item"
                aria-checked={option === mode}
                aria-disabled={disabled || undefined}
                data-hint={disabled ? `${WHY_NO_STEMS[stems?.state ?? "none"]} to colour by stems` : undefined}
                onClick={() => choose(option)}
                onKeyDown={(event) => {
                  if (event.key === "Enter" || event.key === " ") {
                    event.preventDefault();
                    choose(option);
                  }
                }}
              >
                <span className="wave-menu-check" aria-hidden="true">{option === mode ? "●" : ""}</span>
                <span>{COLOUR_LABEL[option]}</span>
                {disabled ? <span className="wave-menu-why">{WHY_NO_STEMS[stems?.state ?? "none"]}</span> : null}
              </div>
            );
          })}
        </div>
      ) : null}
    </div>
  );
}
