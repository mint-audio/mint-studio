import { STEM_NAMES } from "../../bridge/engine";
import { Icon } from "../../components/Icon";
import { STEM_LABEL, gainDb } from "../../components/format";
import { KIND_LABEL, TRANSITION_KINDS, barSpan, barsText, laneOf, partsOf, type Arrangement, type Song } from "./model";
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
    return (
      <div className="set-inspector" role="region" aria-label="Selected change">
        <div className="set-inspector-what">
          <p className="set-inspector-head"><span className="set-inspector-kind">Change</span><strong className="set-inspector-title" title={`${fromTitle} → ${intoTitle}`}>{fromTitle} → {intoTitle}</strong></p>
          <span className="set-inspector-meta">{barSpan(transition.at_beat, transition.beats, bpb)} · {transition.beats === 0 ? "on the bar" : barsText(transition.beats, bpb)} · {transition.origin === "user" ? "edited by you" : "planned"}</span>
        </div>
        <div className="set-inspector-actions">
          <div className="set-segmented" role="radiogroup" aria-label="Kind of change">
            {TRANSITION_KINDS.map((kind) => (
              <button key={kind} type="button" role="radio" aria-checked={transition.kind === kind} className="set-segment"
                onClick={() => controller.setTransitionKind(transition.id, kind)}>{KIND_LABEL[kind]}</button>
            ))}
          </div>
          <LockButton locked={transition.locked} label={`Lock the ${transition.kind} into ${intoTitle}`} onToggle={() => controller.toggleTransitionLock(transition.id)} />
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
