import { useEffect, useId, useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import type { DeckId } from "../../bridge/engine";
import { DECK_LETTER } from "../../components/format";
import type { StemsEntry } from "../../components/laneData";
import { COLOUR_LABEL, COLOUR_MODES, COLOUR_SHORT, type ColourMode } from "../../components/laneModel";

/** Why Stems is off, from the deck's own stems state: no entry means the deck plays the mix (the stem rack says "Full mix" too). */
const WHY_NO_STEMS: Readonly<Record<StemsEntry["state"] | "mix", string>> = {
  mix: "Split stems first", none: "No stems waveform yet", pending: "Reading the stems waveform", failed: "The stems waveform could not be read",
  unavailable: "No stems waveform", ready: "",
};

/**
 * The lane menu (DESIGN.md, Waveforms: colour modes in the lane menu): the rail button names the deck and the mode, and opens a menu of
 * the three modes. Not modal: outside clicks and `Esc` close it, focus returns to the button.
 */
export function LaneMenu({ deck, mode, chosen, stems, live, booth, retry, onMode }: {
  deck: DeckId; mode: ColourMode; chosen: ColourMode | undefined; stems: StemsEntry | null; live: boolean; booth: boolean;
  /** What the lane can retry after a failure (loading the song or reading its waveform), offered here too for lanes too short for a button. */
  retry: { readonly label: string; readonly run: () => void } | null;
  onMode: (mode: ColourMode) => void;
}) {
  const [open, setOpen] = useState(false);
  const [place, setPlace] = useState<{ readonly left: number; readonly top: number } | null>(null);
  const button = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const id = useId();
  const letter = DECK_LETTER[deck]!;
  const stemsReady = stems?.state === "ready";

  // The menu lives on the body, so the panel's edge never clips it: beside the rail button, kept inside the window.
  useLayoutEffect(() => {
    const anchor = button.current?.getBoundingClientRect();
    const own = menu.current?.getBoundingClientRect();
    if (!open || !anchor || !own) return;
    const left = Math.max(4, Math.min(anchor.right + 4, window.innerWidth - own.width - 8));
    const top = Math.max(4, Math.min(anchor.top, window.innerHeight - own.height - 8));
    setPlace((was) => (was?.left === left && was.top === top ? was : { left, top }));
  }, [open]);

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
    const items = [...(menu.current?.querySelectorAll<HTMLElement>('[role="menuitemradio"], [role="menuitem"]') ?? [])];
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
        onClick={() => {
          const anchor = button.current?.getBoundingClientRect();
          if (anchor) setPlace({ left: anchor.right + 4, top: anchor.top });
          setOpen((was) => !was);
        }}
      >
        <span className="deck-chip" data-deck={deck} aria-hidden="true">{letter}</span>
        {live ? <span className="wave-rail-mode" aria-hidden="true">{COLOUR_SHORT[mode]}</span> : null}
      </button>
      {open ? createPortal(
        <div
          ref={menu} id={id} className="wave-menu-popover" data-workspace={booth ? "booth" : "studio"} role="menu" aria-label={`Deck ${letter} lane colours`}
          style={place ?? undefined} onKeyDown={onMenuKey}
        >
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
                data-hint={disabled ? `Colour by stems: ${WHY_NO_STEMS[stems?.state ?? "mix"].toLowerCase()}` : undefined}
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
                {disabled ? <span className="wave-menu-why">{WHY_NO_STEMS[stems?.state ?? "mix"]}</span> : null}
              </div>
            );
          })}
          {retry ? (
            <>
              <div role="separator" className="wave-menu-separator" />
              <div
                role="menuitem"
                tabIndex={-1}
                className="wave-menu-item"
                onClick={() => {
                  retry.run();
                  close();
                }}
                onKeyDown={(event) => {
                  if (event.key === "Enter" || event.key === " ") {
                    event.preventDefault();
                    retry.run();
                    close();
                  }
                }}
              >
                <span className="wave-menu-check" aria-hidden="true">↻</span>
                <span>{retry.label}</span>
              </div>
            </>
          ) : null}
        </div>,
        document.body,
      ) : null}
    </div>
  );
}
