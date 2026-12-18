import { Slider } from "@mint-studio/ui";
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

function RouteChip({ stem, model, lock, onRefusal }: { stem: StemName; model: SlotModel; lock: string | null; onRefusal: (message: string | null) => void }) {
  const { commands } = useServices();
  const routed = model.unitId !== null && model.stems.includes(stem);
  const unitName = model.unit?.name ?? model.unitId;
  const last = routed && model.stems.length === 1;
  const blocked = lock ?? (last ? `${STEM_LABEL[stem]} is the only stem through ${model.name}: at least one stays on` : null);
  const empty = model.unitId === null;
  const label = empty
    ? `${model.name} is empty: open Effects to choose an effect`
    : `${STEM_LABEL[stem]} through ${model.name} (${unitName}, ${model.on ? "on" : "off"})${blocked ? `. ${blocked}` : ""}`;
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
      type="button"
      className="rack-route"
      aria-label={label}
      aria-pressed={empty ? undefined : routed}
      aria-disabled={!empty && blocked !== null ? true : undefined}
      data-empty={empty || undefined}
      data-on={model.on || undefined}
      data-hint={label}
      title={label}
      onClick={press}
    >
      <span aria-hidden="true">{model.target.slot}</span>
    </button>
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
        <Slider
          label={`${name} level, deck ${letter}`}
          value={gain}
          min={0}
          max={1.5}
          step={0.01}
          defaultValue={1}
          valueText={`${name}, ${kill ? "killed, " : ""}${gainDb(gain)}`}
          onChange={(value) => run("deck.stem.gain", { gain: value })}
          disabled={disabled}
          color={`--studio-stem-${stem}`}
          className="rack-fader"
        />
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
      <span className="rack-routes" role="group" aria-label={`${name} effect routing, deck ${letter}`}>
        {slots.map((model) => <RouteChip key={model.target.slot} stem={stem} model={model} lock={routeLock} onRefusal={onRefusal} />)}
      </span>
    </li>
  );
}
