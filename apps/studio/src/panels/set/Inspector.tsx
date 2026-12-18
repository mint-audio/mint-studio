import { SegmentedControl } from "@mint-studio/ui";
import { STEM_NAMES } from "../../bridge/engine";
import { Icon } from "../../components/Icon";
import { STEM_LABEL, gainDb } from "../../components/format";
import { CHANGE_BARS, KIND_LABEL, TRANSITION_KINDS, barSpan, barsText, laneOf, partsOf, type Arrangement, type Song } from "./model";
import type { SetController, SetState } from "./setStore";
import type { SongNames } from "./Timeline";

const COUNTING: Readonly<Record<number, string>> = { 0.5: "counted double-time", 1: "", 2: "counted half-time" };

function LockButton({ locked, label, onToggle }: { locked: boolean; label: string; onToggle: () => void }) {
  return (
    <button type="button" className="studio-button" aria-pressed={locked} aria-label={label} onClick={onToggle}
      data-hint={locked ? "Locked: Replan and Another take keep it as it is" : "Lock it so Replan and Another take keep it"}>
      <Icon name={locked ? "lock" : "unlock"} size={14} /> {locked ? "Locked" : "Lock"}
    </button>
  );
}

/** What the selected song, change or part is, and what can be done to it; with nothing selected, how to edit. */
export function Inspector({ controller, arrangement, state, names }: {
  controller: SetController; arrangement: Arrangement; state: Pick<SetState, "selected" | "preview">; names: (song: Song) => SongNames;
}) {
  const bpb = arrangement.beats_per_bar;
  const selected = state.selected;
  const song = arrangement.songs.find((one) => one.id === selected);
  const transition = arrangement.transitions.find((one) => one.id === selected);
  const part = arrangement.parts.find((one) => one.id === selected);

  if (song) {
    const { title, artist } = names(song);
    return (
      <div className="set-inspector" role="region" aria-label="Selected song">
        <div className="set-inspector-what">
          <p className="set-inspector-head"><span className="set-inspector-kind">Song</span><strong className="set-inspector-title" title={title}>{title}</strong></p>
          <span className="set-inspector-meta">{[artist, barSpan(song.at_beat, song.beats, bpb), barsText(song.beats, bpb), COUNTING[song.counting], song.shift_semitones ? `pitched ${song.shift_semitones > 0 ? "+" : "−"}${Math.abs(song.shift_semitones)}` : "", song.origin === "user" ? "edited by you" : "planned"].filter(Boolean).join(" · ")}</span>
        </div>
        <div className="set-inspector-actions">
          <button type="button" className="studio-button icon-button" aria-label="Move one bar earlier" data-hint="Move one bar earlier (←)" onClick={() => controller.moveSong(song.id, -bpb)}><Icon name="left" size={14} /></button>
          <button type="button" className="studio-button icon-button" aria-label="Move one bar later" data-hint="Move one bar later (→)" onClick={() => controller.moveSong(song.id, bpb)}><Icon name="right" size={14} /></button>
          <LockButton locked={song.locked} label={`Lock ${title} in place`} onToggle={() => controller.toggleSongLock(song.id)} />
          <button type="button" className="studio-button studio-button-danger" aria-label={`Remove ${title} from the set`} onClick={() => controller.deleteSong(song.id)} data-hint="Remove it from the set; replanning never brings it back">
            <Icon name="x" size={14} /> Remove
          </button>
        </div>
        <ul className="set-inspector-parts" aria-label={`Parts of ${title}`}>
          {STEM_NAMES.flatMap((stem) => {
            const lane = laneOf(arrangement, song.id, stem);
            return lane ? partsOf(arrangement, lane.id).map((one) => (
              <li key={one.id} data-stem={stem}>
                <button type="button" className="set-part-chip" aria-pressed={!one.muted} aria-label={`${STEM_LABEL[stem]}, ${barSpan(one.at_beat, one.beats, bpb)}: ${one.muted ? "muted" : "plays"}`}
                  data-hint={one.muted ? "Muted: press to play this part" : "Press to mute this part"} onClick={() => controller.togglePartMute(one.id)}>
                  <span className="tl-swatch" aria-hidden="true" />{STEM_LABEL[stem]} <small>{barSpan(one.at_beat, one.beats, bpb)}</small>{one.muted ? <small> · muted</small> : null}
                </button>
              </li>
            )) : [];
          })}
        </ul>
      </div>
    );
  }

  if (transition) {
    const from = arrangement.songs.find((one) => one.id === transition.from_song);
    const into = arrangement.songs.find((one) => one.id === transition.to_song);
    const fromTitle = from ? names(from).title : transition.from_song;
    const intoTitle = into ? names(into).title : transition.to_song;
    const previewing = state.preview?.transition === transition.id;
    const bars = transition.beats / bpb;
    const shorter = [...CHANGE_BARS].reverse().find((one) => one < bars);
    const longer = CHANGE_BARS.find((one) => one > bars);
    const t0 = transition.at_beat;
    const t1 = t0 + transition.beats;
    const shorterWhy = shorter === undefined ? "It is as short as a change gets" : controller.changeProblem(transition.id, t0, t0 + shorter * bpb);
    const longerWhy = longer === undefined ? `It is as long as a change gets (${CHANGE_BARS[CHANGE_BARS.length - 1]} bars)` : controller.changeProblem(transition.id, t0, t0 + longer * bpb);
    const earlierWhy = controller.changeProblem(transition.id, t0 - bpb, t1 - bpb);
    const laterWhy = controller.changeProblem(transition.id, t0 + bpb, t1 + bpb);
    return (
      <div className="set-inspector" role="region" aria-label="Selected change">
        <div className="set-inspector-what">
          <p className="set-inspector-head"><span className="set-inspector-kind">Change</span><strong className="set-inspector-title" title={`${fromTitle} → ${intoTitle}`}>{fromTitle} → {intoTitle}</strong></p>
          <span className="set-inspector-meta">{barSpan(transition.at_beat, transition.beats, bpb)} · {transition.beats === 0 ? "on the bar" : barsText(transition.beats, bpb)} · {transition.origin === "user" ? "edited by you" : "planned"}</span>
        </div>
        <div className="set-inspector-actions">
          <SegmentedControl label="Kind of change" size="compact" value={transition.kind} onChange={(kind) => controller.setTransitionKind(transition.id, kind)}
            options={TRANSITION_KINDS.map((kind) => ({ value: kind, label: KIND_LABEL[kind] }))} />
          <LockButton locked={transition.locked} label={`Lock the ${transition.kind} into ${intoTitle}`} onToggle={() => controller.toggleTransitionLock(transition.id)} />
        </div>
        <div className="set-inspector-actions">
          <div className="set-stepper" role="group" aria-label="Length of the change">
            <span className="set-stepper-label" aria-hidden="true">Length</span>
            <button type="button" className="studio-button icon-button" aria-label={shorter === undefined ? "Shorter" : `Shorter: ${barsText(shorter * bpb, bpb)}`} disabled={shorterWhy !== null}
              data-hint={shorterWhy ?? `Make it ${barsText(shorter! * bpb, bpb)} long; the songs stay where they are`} title={shorterWhy ?? undefined}
              onClick={() => controller.setChangeBars(transition.id, shorter!)}><Icon name="minus" size={14} /></button>
            <output className="set-stepper-value" aria-live="polite">{transition.beats === 0 ? "on the bar" : barsText(transition.beats, bpb)}</output>
            <button type="button" className="studio-button icon-button" aria-label={longer === undefined ? "Longer" : `Longer: ${barsText(longer * bpb, bpb)}`} disabled={longerWhy !== null}
              data-hint={longerWhy ?? `Make it ${barsText(longer! * bpb, bpb)} long${transition.kind === "cut" ? " (a cut with a length becomes a fade)" : ""}; the songs stay where they are`} title={longerWhy ?? undefined}
              onClick={() => controller.setChangeBars(transition.id, longer!)}><Icon name="plus" size={14} /></button>
          </div>
          <div className="set-stepper" role="group" aria-label="Start of the change">
            <span className="set-stepper-label" aria-hidden="true">Starts</span>
            <button type="button" className="studio-button icon-button" aria-label="Start one bar earlier" disabled={earlierWhy !== null}
              data-hint={earlierWhy ?? "Start the change a bar earlier; both songs' music stays put"} title={earlierWhy ?? undefined}
              onClick={() => controller.nudgeChange(transition.id, -1)}><Icon name="left" size={14} /></button>
            <output className="set-stepper-value" aria-live="polite">bar {Math.floor(t0 / bpb) + 1}</output>
            <button type="button" className="studio-button icon-button" aria-label="Start one bar later" disabled={laterWhy !== null}
              data-hint={laterWhy ?? "Start the change a bar later; both songs' music stays put"} title={laterWhy ?? undefined}
              onClick={() => controller.nudgeChange(transition.id, 1)}><Icon name="right" size={14} /></button>
          </div>
          {previewing ? (
            <button type="button" className="studio-button" aria-pressed="true" onClick={() => void controller.stopPreview()} data-hint="Stop the preview on the cue output">
              <Icon name="headphones" size={14} /> {state.preview?.state === "pending" ? "Starting preview…" : "Stop preview"}
            </button>
          ) : (
            <button type="button" className="studio-button" onClick={() => void controller.preview(transition.id)} data-hint="Hear this change on the cue output; master is not touched">
              <Icon name="headphones" size={14} /> Preview on cue
            </button>
          )}
        </div>
      </div>
    );
  }

  if (part) {
    const lane = arrangement.lanes.find((one) => one.id === part.lane);
    const owner = lane && arrangement.songs.find((one) => one.id === lane.song);
    return (
      <div className="set-inspector" role="region" aria-label="Selected part">
        <div className="set-inspector-what">
          <p className="set-inspector-head"><span className="set-inspector-kind">Part</span><strong className="set-inspector-title">{lane ? STEM_LABEL[lane.stem] : "Stem"}{owner ? ` of ${names(owner).title}` : ""}</strong></p>
          <span className="set-inspector-meta">{barSpan(part.at_beat, part.beats, bpb)} · {gainDb(part.gain)} · in over {barsText(part.rise, bpb)}, out over {barsText(part.fall, bpb)}</span>
        </div>
        <div className="set-inspector-actions">
          <button type="button" className="studio-button" aria-pressed={part.muted} onClick={() => controller.togglePartMute(part.id)}>{part.muted ? "Muted" : "Mute"}</button>
          {owner ? <button type="button" className="studio-button studio-button-ghost" onClick={() => controller.select(owner.id)}>Select its song</button> : null}
        </div>
      </div>
    );
  }

  return (
    <div className="set-inspector set-inspector-idle" role="region" aria-label="Selection">
      <p><strong>Nothing selected.</strong> Select a song, change or part to edit it. Drag songs to move them, their edges to trim. What you touch is locked: Replan plans around it.</p>
    </div>
  );
}
