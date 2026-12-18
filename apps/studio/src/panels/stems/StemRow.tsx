import { Glyph, Slider, rovingTarget } from "@mint-studio/ui";
import { useRef, useState, type KeyboardEvent } from "react";
import { STEM_NAMES, type DeckId, type StemName } from "../../bridge/engine";
import { DECK_LETTER, STEM_LABEL, gainDb } from "../../components/format";
import { useServices, useStudio } from "../../services";
import { stemControl } from "../../state/studio";
import type { SlotModel } from "../effects/useFxSlot";
import { RackMeter } from "./RackMeter";

export interface RowProps {
  readonly deck: DeckId;
  readonly stem: StemName;
  /** The deck's four effect slots, for the routing shortcuts. */
  readonly slots: readonly SlotModel[];
  /** Why the stem controls cannot be used now (the deck plays its full mix); null when they can. */
  readonly locked: string | null;
  /** Why effect routing cannot be changed now (no effects catalog, mix-only deck); null when it can. */
  readonly routeLock: string | null;
  /** The engine's refusal of a row command, for the deck's reserved line; null clears it. */
  readonly onRefusal: (message: string | null) => void;
}

type Heard = "on" | "killed" | "solo" | `out:${StemName}`;

/** How the stem is heard: on, killed, soloed, or silent because another stem is soloed. A string, so the store selector stays stable. */
function useHeard(deck: DeckId, stem: StemName): Heard {
  return useStudio((state): Heard => {
    if (stemControl(state, deck, stem, "kill") === true) return "killed";
    if (stemControl(state, deck, stem, "solo") === true) return "solo";
    const soloed = STEM_NAMES.find((other) => other !== stem && stemControl(state, deck, other, "solo") === true);
    return soloed ? `out:${soloed}` : "on";
  });
}

function heardText(heard: Heard, gain: number): string {
  if (heard === "killed") return "Killed";
  if (heard === "solo") return `Solo · ${gainDb(gain)}`;
  if (heard === "on") return gainDb(gain);
  return `Silent: ${STEM_LABEL[heard.slice(4) as StemName]} solo`;
}

/** The stem's gain at 0 dB, and the most the level fader gives (+3.5 dB). */
const UNITY = 1;
const GAIN_MAX = 1.5;

interface ChipProps {
  readonly stem: StemName;
  readonly letter: string;
  readonly model: SlotModel;
  readonly lock: string | null;
  /** Holds the row's one Tab stop (roving tabindex). */
  readonly current: boolean;
  readonly onRefusal: (message: string | null) => void;
  readonly onFocus: () => void;
  readonly chipRef: (element: HTMLButtonElement | null) => void;
}

/** One effect slot as a toggle naming its effect: lit in the stem colour while the stem goes through it; an empty slot offers to choose one. */
function RouteChip({ stem, letter, model, lock, current, onRefusal, onFocus, chipRef }: ChipProps) {
  const { commands } = useServices();
  const routed = model.unitId !== null && model.stems.includes(stem);
  const unitName = model.unit?.name ?? model.unitId;
  const last = routed && model.stems.length === 1;
  const blocked = lock ?? (last ? `${STEM_LABEL[stem]} is the only stem through this slot: at least one stays on` : null);
  const empty = model.unitId === null;
  const slot = `${STEM_LABEL[stem]} through deck ${letter} slot ${model.target.slot}`;
  const label = empty
    ? `${slot}: empty. Choose an effect in Effects first`
    : `${slot}: ${unitName}, ${model.on ? "on" : "off"}${blocked ? `. ${blocked}` : ""}`;
  const press = () => {
    if (empty) {
      void commands.run("view.panel.open", { panel: "effects" });
      return;
    }
    if (blocked) return;
    const next = routed ? model.stems.filter((one) => one !== stem) : [...model.stems, stem];
    void model.setStems(next).then((ok) => onRefusal(ok ? null : `${model.name}: the engine refused the routing.`));
  };
  return (
    <button
      ref={chipRef}
      type="button"
      className="rack-route"
      tabIndex={current ? 0 : -1}
      aria-label={label}
      aria-pressed={empty ? undefined : routed}
      aria-disabled={!empty && blocked !== null ? true : undefined}
      data-empty={empty || undefined}
      data-on={model.on || undefined}
      data-hint={label}
      title={label}
      onClick={press}
      onFocus={onFocus}
    >
      <span className="rack-route-slot" aria-hidden="true">{model.target.slot}</span>
      <span className="rack-route-name" aria-hidden="true">{empty ? <Glyph name="plus" size={12} /> : unitName}</span>
    </button>
  );
}

/** The deck's effect slots for one stem: a toolbar with one Tab stop, arrows (and Home, End) between its slots. */
function RouteBar({ stem, letter, slots, lock, onRefusal }: { stem: StemName; letter: string; slots: readonly SlotModel[]; lock: string | null; onRefusal: (message: string | null) => void }) {
  const [at, setAt] = useState(0);
  const chips = useRef<(HTMLButtonElement | null)[]>([]);
  const onKeyDown = (event: KeyboardEvent) => {
    const next = rovingTarget(event, at, slots.length, () => false, "horizontal");
    if (next === null) return;
    event.preventDefault();
    setAt(next);
    chips.current[next]?.focus();
  };
  return (
    <span className="rack-routes" role="toolbar" aria-orientation="horizontal" aria-label={`${STEM_LABEL[stem]} effect slots, deck ${letter}`} onKeyDown={onKeyDown}>
      {slots.map((model, index) => (
        <RouteChip
          key={model.target.slot} stem={stem} letter={letter} model={model} lock={lock} current={index === at} onRefusal={onRefusal}
          onFocus={() => setAt(index)} chipRef={(element) => { chips.current[index] = element; }}
        />
      ))}
    </span>
  );
}

/** A stem as a labelled row in its colour: level with its meter, kill, solo and the deck's effect-slot routing (DESIGN.md, Stem rack). */
export function StemRow({ deck, stem, slots, locked, routeLock, onRefusal }: RowProps) {
  const { commands } = useServices();
  const gain = useStudio((state) => Number(stemControl(state, deck, stem, "gain") ?? 1));
  const kill = useStudio((state) => stemControl(state, deck, stem, "kill") === true);
  const solo = useStudio((state) => stemControl(state, deck, stem, "solo") === true);
  const heard = useHeard(deck, stem);
  const letter = DECK_LETTER[deck]!;
  const name = STEM_LABEL[stem];
  const run = (command: string, params: Readonly<Record<string, unknown>>) =>
    void commands.run(command, { deck, stem, ...params }).then((answer) => onRefusal(answer.ok ? null : `${name}: ${answer.error.message}`));
  const disabled = locked !== null;
  return (
    <li className="rack-row" data-stem={stem} data-heard={heard.startsWith("out") ? "out" : heard} aria-disabled={disabled || undefined}>
      <span className="rack-row-name">
        <span className="rack-row-label">{name}</span>
        <span className="rack-row-level" aria-live="off">{disabled ? "In the mix" : heardText(heard, gain)}</span>
      </span>
      <span className="rack-row-level-col">
        <span className="rack-fader-slot">
          <span className="rack-unity" style={{ left: `${(UNITY / GAIN_MAX) * 100}%` }} aria-hidden="true" />
          <Slider
            label={`${name} level, deck ${letter}`}
            value={gain}
            min={0}
            max={GAIN_MAX}
            step={0.01}
            defaultValue={UNITY}
            variant="fader"
            valueText={`${name}, ${kill ? "killed, " : ""}${gainDb(gain)}`}
            onChange={(value) => run("deck.stem.gain", { gain: value })}
            disabled={disabled}
            color={`--studio-stem-${stem}`}
            className="rack-fader"
          />
        </span>
        <RackMeter deck={deck} stem={stem} />
      </span>
      <button
        type="button" className="studio-button rack-toggle rack-kill" aria-pressed={kill} disabled={disabled}
        aria-label={`Kill ${name}, deck ${letter}`} data-hint={locked ?? `Mute ${name} on deck ${letter}`}
        onClick={() => run("deck.stem.kill", { on: !kill })}
      >
        Kill
      </button>
      <button
        type="button" className="studio-button rack-toggle rack-solo" aria-pressed={solo} disabled={disabled}
        aria-label={`Solo ${name}, deck ${letter}`} data-hint={locked ?? `Hear only the soloed stems of deck ${letter}`}
        onClick={() => run("deck.stem.solo", { on: !solo })}
      >
        Solo
      </button>
      <RouteBar stem={stem} letter={letter} slots={slots} lock={routeLock} onRefusal={onRefusal} />
    </li>
  );
}
