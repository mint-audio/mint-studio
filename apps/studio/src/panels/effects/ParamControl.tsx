import { Knob } from "@mint-studio/ui";
import { useRef, type KeyboardEvent } from "react";
import type { FxParam } from "../../bridge/engine";
import { Icon } from "../../components/Icon";
import { readParam, stepIndex, stepLabel, stepWire } from "./fxFormat";
import { useParamWire, useSlotTempo, type SlotModel } from "./useFxSlot";

interface ParamProps {
  readonly model: SlotModel;
  readonly param: FxParam;
  readonly booth: boolean;
}

/** One catalog parameter: `linear`/`log` as a knob with its value in the unit, `steps` as a segmented control (DESIGN.md, Effects). */
export function ParamControl({ model, param, booth }: ParamProps) {
  const wire = useParamWire(model.target, param.index, param.default);
  const tempo = useSlotTempo(model.target);
  const reading = readParam(param, wire, tempo.bpm);
  const label = `${param.name}, ${model.name}`;
  const msLine = param.beat_synced ? (reading.ms ?? "– ms") : null;
  const hint = param.beat_synced ? `${param.name}: beats of the ${tempo.source}${tempo.bpm === null ? " (no tempo yet)" : ""}` : undefined;
  if (param.scale === "steps" && param.steps && param.steps.length > 0) {
    return (
      <Steps
        label={label}
        name={param.name}
        param={param}
        wire={wire}
        line={msLine ? `${reading.text} · ${msLine}` : reading.text}
        hint={hint}
        bpm={tempo.bpm}
        booth={booth}
        onChange={(value) => void model.setParam(param.index, value)}
      />
    );
  }
  return (
    <div className="fx-param fx-param-knob" data-param={param.index} data-hint={hint}>
      <span className="fx-param-name" aria-hidden="true">{param.name}</span>
      <Knob
        label={label}
        value={wire}
        min={0}
        max={1}
        step={0.01}
        defaultValue={param.default}
        size={booth ? "lg" : "sm"}
        valueText={`${param.name}, ${reading.spoken}`}
        onChange={(value) => void model.setParam(param.index, value)}
      />
      <span className="fx-param-value" aria-hidden="true">{reading.text}</span>
      {msLine ? <span className="fx-param-ms" aria-hidden="true">{msLine}</span> : null}
    </div>
  );
}

interface StepsProps {
  readonly label: string;
  readonly name: string;
  readonly param: FxParam;
  readonly wire: number;
  readonly line: string;
  readonly hint: string | undefined;
  readonly bpm: number | null;
  readonly booth: boolean;
  readonly onChange: (wire: number) => void;
}

/** A `steps` parameter as a radio group of its step values ("1/8", "1/4", …); arrows move between steps (one tab stop). */
function Steps({ label, name, param, wire, line, hint, bpm, booth, onChange }: StepsProps) {
  const steps = param.steps!;
  const chosen = stepIndex(steps.length, wire);
  if (booth) return <Stepper label={label} name={name} count={steps.length} chosen={chosen} line={line} hint={hint} onChange={onChange} />;
  const group = useRef<HTMLDivElement>(null);
  const select = (index: number) => {
    const next = Math.min(steps.length - 1, Math.max(0, index));
    group.current?.querySelector<HTMLElement>(`[data-step="${next}"]`)?.focus();
    if (next !== chosen) onChange(stepWire(next, steps.length));
  };
  const onKey = (event: KeyboardEvent) => {
    const moves: Record<string, number> = { ArrowRight: chosen + 1, ArrowDown: chosen + 1, ArrowLeft: chosen - 1, ArrowUp: chosen - 1, Home: 0, End: steps.length - 1 };
    const to = moves[event.key];
    if (to === undefined) return;
    event.preventDefault();
    select(to);
  };
  const spoken = (index: number) => readParam(param, stepWire(index, steps.length), bpm).spoken;
  return (
    <div className="fx-param fx-param-steps" data-param={param.index} data-hint={hint}>
      <span className="fx-param-name" aria-hidden="true">{name}</span>
      <div ref={group} className="fx-steps" role="radiogroup" aria-label={label} onKeyDown={onKey} data-booth={booth || undefined}>
        {steps.map((value, index) => (
          <button
            key={value}
            type="button"
            role="radio"
            data-step={index}
            aria-checked={index === chosen}
            aria-label={spoken(index)}
            tabIndex={index === chosen ? 0 : -1}
            onClick={() => select(index)}
          >
            {stepLabel(param, value)}
          </button>
        ))}
      </div>
      <span className="fx-param-value" aria-hidden="true">{line}</span>
    </div>
  );
}

interface StepperProps {
  readonly label: string;
  readonly name: string;
  readonly count: number;
  readonly chosen: number;
  readonly line: string;
  readonly hint: string | undefined;
  readonly onChange: (wire: number) => void;
}

/** Booth: a `steps` parameter as one 44 px row, shorter and longer buttons around the value, so a slot's controls fit beside the pad grid. */
function Stepper({ label, name, count, chosen, line, hint, onChange }: StepperProps) {
  const go = (index: number) => {
    if (index >= 0 && index < count && index !== chosen) onChange(stepWire(index, count));
  };
  return (
    <div className="fx-param fx-param-steps" role="group" aria-label={label} data-hint={hint}>
      <span className="fx-param-name" aria-hidden="true">{name}</span>
      <div className="fx-stepper">
        <button type="button" aria-label={`${name} down`} aria-disabled={chosen === 0 || undefined} onClick={() => go(chosen - 1)}>
          <Icon name="minus" size={18} />
        </button>
        <output aria-live="polite">{line}</output>
        <button type="button" aria-label={`${name} up`} aria-disabled={chosen === count - 1 || undefined} onClick={() => go(chosen + 1)}>
          <Icon name="plus" size={18} />
        </button>
      </div>
    </div>
  );
}
