import { Knob, Slider } from "@mint-studio/ui";
import { STEM_NAMES, type StemName } from "../../bridge/engine";
import { STEM_LABEL } from "../../components/format";
import { Icon } from "../../components/Icon";
import { percent } from "./fxFormat";
import { ParamControl } from "./ParamControl";
import { UnitPicker } from "./UnitPicker";
import { AUDIBLE_MIX, type SlotModel } from "./useFxSlot";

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
 * Echo-out: on deck slots whose unit has `release: true`, enabled while the slot is on and the deck has a song. Studio shows it only for
 * such units; Booth keeps its place (Booth rules, fixed positions) and says why it is off.
 */
function ReleaseButton({ model, booth }: { model: SlotModel; booth: boolean }) {
  if (model.target.kind !== "deck" || !model.canRelease) return booth ? <span className="fx-release-space" aria-hidden="true" /> : null;
  if (!model.unit?.release && !booth) return null;
  const why = !model.unit?.release ? (model.unitId === null ? "Choose an effect first" : `${model.unit?.name ?? "This effect"} has no echo out`)
    : !model.live ? "Load a song on the deck first" : !model.on ? "Switch the slot on first" : null;
  return (
    <button
      type="button"
      className="fx-release"
      data-booth={booth || undefined}
      data-releasing={model.releasing || undefined}
      aria-disabled={why !== null || undefined}
      aria-label={`Echo out, ${model.name}${model.releasing ? ", pausing at the next beat" : ""}`}
      title={booth ? undefined : model.releasing ? "Echo out: pausing at the next beat" : "Echo out"}
      data-command="fx.deck.release"
      data-hint="Echo out: the deck pauses at its next beat and the effect's tail rings on"
      data-hint-disabled={why ?? undefined}
      onClick={() => {
        if (why === null && !model.releasing) void model.release();
      }}
    >
      <Icon name="wave" size={booth ? 18 : 16} />
      {booth ? <span>{model.releasing ? "At next beat" : "Echo out"}</span> : null}
    </button>
  );
}

/** Which stems the deck slot processes: four chips in stem colours; all on is the whole deck, and one always stays on. */
function Routing({ model, booth }: { model: SlotModel; booth: boolean }) {
  if (model.target.kind !== "deck") return null;
  const why = model.unitId === null ? "Choose an effect first" : model.mixOnly ? "This deck plays the mix without stems, so the slot takes all of it" : null;
  const toggle = (stem: StemName) => {
    const on = model.stems.includes(stem);
    const next = on ? model.stems.filter((one) => one !== stem) : STEM_NAMES.filter((one) => one === stem || model.stems.includes(one));
    if (next.length > 0) void model.setStems(next);
  };
  return (
    <div className="fx-routing" role="group" aria-label={`Stems ${model.name} processes`} data-booth={booth || undefined}>
      {STEM_NAMES.map((stem) => {
        const on = why === null ? model.stems.includes(stem) : model.mixOnly;
        const last = on && model.stems.length === 1;
        const blocked = why ?? (last ? "At least one stem stays on" : null);
        return (
          <button
            key={stem}
            type="button"
            className="fx-stem"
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

/** The slot's body: "Choose an effect" (empty), a unit the catalog does not list (unavailable), or its mix and parameters. */
function SlotBody({ model, booth, withMix }: { model: SlotModel; booth: boolean; withMix: boolean }) {
  if (model.unitId === null) {
    return (
      <p className="fx-slot-state" data-state="empty">
        <Icon name="plus" size={14} />
        <span>Choose an effect</span>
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
      {withMix ? <MixKnob model={model} booth={booth} /> : null}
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

/** A Studio slot: picker, on, echo-out, mix and every catalog parameter, stem routing and the refusal line. */
export function StudioSlot({ model }: { model: SlotModel }) {
  return (
    <article className="fx-slot" aria-label={model.name} data-on={model.on || undefined} data-empty={model.unitId === null || undefined}>
      <header className="fx-slot-head">
        <SlotTag model={model} />
        <UnitPicker slot={model.name} catalog={model.catalog} unitId={model.unitId} unit={model.unit} command={`${group(model)}.unit`} onChoose={(unit) => void model.chooseUnit(unit)} />
        <ReleaseButton model={model} booth={false} />
        <OnButton model={model} booth={false} />
      </header>
      {model.unitId === null ? null : <SlotBody model={model} booth={false} withMix />}
      {model.unit ? <Routing model={model} booth={false} /> : null}
      <SlotLine model={model} />
    </article>
  );
}

/** A Booth row: show-parameters toggle, unit quick-select, a large on button and the mix as a wide bar. */
export function BoothRow({ model, shown, onShow }: { model: SlotModel; shown: boolean; onShow: () => void }) {
  return (
    <div className="fx-row" role="group" aria-label={model.name} data-master={model.target.kind === "master" || undefined} data-on={model.on || undefined} data-shown={shown || undefined} data-failed={model.error !== null || undefined}>
      <button type="button" className="fx-row-show" aria-pressed={shown} aria-label={`Show parameters of ${model.name}`} onClick={onShow}>
        <SlotTag model={model} />
        {model.error ? <Icon name="warning" size={12} /> : null}
      </button>
      <UnitPicker slot={model.name} catalog={model.catalog} unitId={model.unitId} unit={model.unit} command={`${group(model)}.unit`} booth onChoose={(unit) => void model.chooseUnit(unit)} />
      <OnButton model={model} booth />
      <div className="fx-row-mix" data-hint={`Mix of ${model.name}`}>
        <Slider label={`Mix, ${model.name}`} value={model.mix} min={0} max={1} step={0.05} defaultValue={AUDIBLE_MIX} valueText={`Mix, ${percent(model.mix)} wet`} disabled={model.unitId === null} onChange={(value) => void model.setMix(value)} />
        <span className="fx-row-mix-label" aria-hidden="true">Mix</span>
        <span className="fx-row-mix-value" aria-hidden="true">{percent(model.mix)}</span>
      </div>
    </div>
  );
}

/** The Booth's shown slot: its parameters, stem routing and echo-out, large; the refusal line at the bottom. */
export function BoothDetail({ model }: { model: SlotModel }) {
  return (
    <section className="fx-detail" aria-label={`${model.name} parameters`}>
      <h3 className="fx-detail-title">
        <SlotTag model={model} />
        <span className="fx-detail-name">{model.unit?.name ?? (model.unitId === null ? "Empty slot" : model.unitId)}</span>
      </h3>
      <div className="fx-detail-body">
        <SlotBody model={model} booth withMix={false} />
      </div>
      <Routing model={model} booth />
      <ReleaseButton model={model} booth />
      <SlotLine model={model} />
    </section>
  );
}
