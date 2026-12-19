import { Knob, rovingTarget } from "@mint-studio/ui";
import { useRef, useState, type KeyboardEvent } from "react";
import { STEM_NAMES, type StemName } from "../../bridge/engine";
import { STEM_LABEL } from "../../components/format";
import { Icon } from "../../components/Icon";
import { percent } from "./fxFormat";
import { ParamControl } from "./ParamControl";
import { UnitPicker } from "./UnitPicker";
import { AUDIBLE_MIX, type SlotModel } from "./useFxSlot";

/**
 * One Tab stop for a row of buttons (a toolbar): the current one is tabbable, arrows, Home and End move between them (DESIGN.md,
 * Keyboard: roving focus). Answers the toolbar's key handler and, per button, its tabindex, focus handler and ref.
 */
export function useRoving(count: number, orientation: "horizontal" | "vertical") {
  const [at, setAt] = useState(0);
  const items = useRef<(HTMLButtonElement | null)[]>([]);
  const current = Math.min(at, Math.max(0, count - 1));
  const onKeyDown = (event: KeyboardEvent) => {
    const next = rovingTarget(event, current, count, () => false, orientation);
    if (next === null) return;
    event.preventDefault();
    setAt(next);
    items.current[next]?.focus();
  };
  const item = (index: number) => ({
    tabIndex: index === current ? 0 : -1,
    onFocus: () => setAt(index),
    ref: (element: HTMLButtonElement | null) => { items.current[index] = element; },
  });
  return { onKeyDown, item };
}

const group = (model: SlotModel) => (model.target.kind === "deck" ? "fx.deck" : "fx.master");

function OnButton({ model, booth }: { model: SlotModel; booth: boolean }) {
  const empty = model.unitId === null;
  return (
    <button
      type="button"
      className="fx-on"
      data-booth={booth || undefined}
      aria-pressed={model.on}
      aria-label={`${model.name} on`}
      aria-disabled={empty || undefined}
      data-command={`${group(model)}.on`}
      data-hint={`Switch ${model.name} ${model.on ? "off" : "on"}`}
      data-hint-disabled="Choose an effect first"
      onClick={() => {
        if (!empty) void model.setOn(!model.on);
      }}
    >
      <span className="fx-on-led" aria-hidden="true" />
      {model.on ? "On" : "Off"}
    </button>
  );
}

/**
 * Echo-out on deck slots (feature `fx_release`): one press fills an empty slot with the catalog's first echo-out unit, makes it audible and on,
 * then pauses the deck at its next beat. Studio shows it on empty slots and echo-out units; Booth keeps its place (fixed positions). It is
 * labelled in both workspaces (one slot component, DESIGN.md, Effects). Every disabled state names its reason in the hint bar and the tooltip.
 */
function ReleaseButton({ model, booth }: { model: SlotModel; booth: boolean }) {
  if (model.target.kind !== "deck" || !model.canRelease) return null;
  if (!booth && model.unitId !== null && !model.unit?.release) return null;
  const why = model.releaseBlocked;
  const echoing = model.unitId === null ? "loads an echo effect, then the deck pauses at its next beat" : "the deck pauses at its next beat";
  return (
    <button
      type="button"
      className="fx-release"
      data-booth={booth || undefined}
      data-releasing={model.releasing || undefined}
      aria-disabled={why !== null || undefined}
      aria-label={`Echo out, ${model.name}${model.releasing ? ", pausing at the next beat" : ""}`}
      title={why ?? (model.releasing ? "Echo out: pausing at the next beat" : `Echo out: ${echoing}`)}
      data-command="fx.deck.release"
      data-hint={`Echo out: ${echoing} and the effect's tail rings on`}
      data-hint-disabled={why ?? undefined}
      onClick={() => {
        if (why === null && !model.releasing) void model.release();
      }}
    >
      <Icon name="wave" size={booth ? 18 : 16} />
      <span>{model.releasing ? "At next beat" : "Echo out"}</span>
    </button>
  );
}

/**
 * Which stems the deck slot processes: four chips in stem colours, one Tab stop with arrows between them; all on is the whole deck, and one
 * always stays on.
 */
function Routing({ model, booth }: { model: SlotModel; booth: boolean }) {
  const roving = useRoving(STEM_NAMES.length, "horizontal");
  if (model.target.kind !== "deck") return null;
  const why = model.unitId === null ? "Choose an effect first" : model.mixOnly ? "This deck plays the mix without stems, so the slot takes all of it" : null;
  const toggle = (stem: StemName) => {
    const on = model.stems.includes(stem);
    const next = on ? model.stems.filter((one) => one !== stem) : STEM_NAMES.filter((one) => one === stem || model.stems.includes(one));
    if (next.length > 0) void model.setStems(next);
  };
  return (
    <div className="fx-routing" role="toolbar" aria-orientation="horizontal" aria-label={`Stems ${model.name} processes`} data-booth={booth || undefined} onKeyDown={roving.onKeyDown}>
      {STEM_NAMES.map((stem, index) => {
        const on = why === null ? model.stems.includes(stem) : model.mixOnly;
        const last = on && model.stems.length === 1;
        const blocked = why ?? (last ? "At least one stem stays on" : null);
        return (
          <button
            key={stem}
            type="button"
            className="fx-stem"
            {...roving.item(index)}
            data-stem={stem}
            aria-pressed={on}
            aria-disabled={blocked !== null || undefined}
            aria-label={`${STEM_LABEL[stem]} through ${model.name}`}
            data-hint={`${on ? "Take" : "Send"} ${STEM_LABEL[stem]} ${on ? "out of" : "through"} ${model.name}`}
            data-hint-disabled={blocked ?? undefined}
            data-command="fx.deck.unit"
            onClick={() => {
              if (blocked === null) toggle(stem);
            }}
          >
            <span className="fx-stem-mark" aria-hidden="true" />
            {STEM_LABEL[stem]}
          </button>
        );
      })}
    </div>
  );
}

function MixKnob({ model, booth }: { model: SlotModel; booth: boolean }) {
  return (
    <div className="fx-param fx-param-knob fx-param-mix">
      <span className="fx-param-name" aria-hidden="true">Mix</span>
      <Knob
        label={`Mix, ${model.name}`}
        value={model.mix}
        min={0}
        max={1}
        step={0.01}
        defaultValue={AUDIBLE_MIX}
        size={booth ? "lg" : "sm"}
        valueText={`Mix, ${percent(model.mix)} wet`}
        onChange={(value) => void model.setMix(value)}
      />
      <span className="fx-param-value" aria-hidden="true">{percent(model.mix)}</span>
    </div>
  );
}

/** The slot's body: a note (empty), a unit the catalog does not list (unavailable), or its mix and parameters. */
function SlotBody({ model, booth }: { model: SlotModel; booth: boolean }) {
  if (model.unitId === null) {
    if (!booth) return null;
    return (
      <p className="fx-slot-state" data-state="empty">
        {model.target.kind === "deck" && model.canRelease ? "Choose an effect, or press Echo out to load one." : "Choose an effect above."}
      </p>
    );
  }
  if (!model.unit) {
    return (
      <div className="fx-slot-state" data-state="unavailable">
        <Icon name="warning" size={14} />
        <span>This engine's effect catalog has no “{model.unitId}”.</span>
        <button type="button" className="studio-button fx-clear" onClick={() => void model.chooseUnit(null)}>Clear slot</button>
      </div>
    );
  }
  return (
    <div className="fx-params">
      <MixKnob model={model} booth={booth} />
      {[...model.unit.params].sort((a, b) => Number(a.scale === "steps") - Number(b.scale === "steps")).map((param) => <ParamControl key={param.index} model={model} param={param} booth={booth} />)}
    </div>
  );
}

/** The slot's short name ("A1", "M2") with the deck letter in the deck's colour, so whose slot it is reads at a glance. */
function SlotTag({ model }: { model: SlotModel }) {
  const { target } = model;
  return (
    <span className="fx-slot-tag" aria-hidden="true" data-deck={target.kind === "deck" ? target.deck : undefined}>
      <span className="fx-slot-tag-owner">{model.short.slice(0, 1)}</span>
      {model.short.slice(1)}
    </span>
  );
}

/** The slot's reserved line: the engine's refusal of its last command, never pushing content. */
function SlotLine({ model }: { model: SlotModel }) {
  return (
    <p className="fx-slot-line" role="status" data-failed={model.error !== null || undefined}>
      {model.error ? <><Icon name="warning" size={13} /><span>{model.error}</span></> : null}
    </p>
  );
}

/**
 * One effect slot, the same in both workspaces (DESIGN.md, Effects): name, unit picker, echo-out, on, mix knob, every catalog parameter, stem
 * routing and the refusal line. Booth makes it bigger and reserves the body so choosing a unit moves nothing (Booth rules).
 */
export function SlotCard({ model, booth }: { model: SlotModel; booth: boolean }) {
  return (
    <article className="fx-slot" aria-label={model.name} data-booth={booth || undefined} data-on={model.on || undefined} data-empty={model.unitId === null || undefined}>
      <header className="fx-slot-head">
        <SlotTag model={model} />
        <UnitPicker slot={model.name} catalog={model.catalog} unitId={model.unitId} unit={model.unit} command={`${group(model)}.unit`} booth={booth} onChoose={(unit) => void model.chooseUnit(unit)} />
        <ReleaseButton model={model} booth={booth} />
        <OnButton model={model} booth={booth} />
      </header>
      <SlotBody model={model} booth={booth} />
      {model.unit ? <Routing model={model} booth={booth} /> : null}
      <SlotLine model={model} />
    </article>
  );
}

/** A Booth slot chooser: the slot's tag, its effect and whether it is on and how wet; pressing it shows that slot's card. */
export function SlotChooser({ model, shown, onShow, roving }: { model: SlotModel; shown: boolean; onShow: () => void; roving: ReturnType<ReturnType<typeof useRoving>["item"]> }) {
  const effect = model.unit?.name ?? (model.unitId === null ? "Empty" : model.unitId);
  const state = model.unitId === null ? "" : model.on ? `, on, mix ${percent(model.mix)}` : ", off";
  return (
    <button
      type="button"
      className="fx-chooser"
      {...roving}
      aria-pressed={shown}
      aria-label={`Show ${model.name}: ${effect}${state}`}
      data-master={model.target.kind === "master" || undefined}
      data-on={model.on || undefined}
      data-empty={model.unitId === null || undefined}
      data-failed={model.error !== null || undefined}
      data-hint={`Show ${model.name}`}
      onClick={onShow}
    >
      <SlotTag model={model} />
      <span className="fx-chooser-name">{effect}</span>
      {model.error ? <Icon name="warning" size={14} /> : <span className="fx-on-led" aria-hidden="true" />}
      <span className="fx-chooser-mix" aria-hidden="true" style={{ inlineSize: `${model.unitId === null ? 0 : Math.round(model.mix * 100)}%` }} />
    </button>
  );
}
