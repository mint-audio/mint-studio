import { StateBlock } from "@mint-studio/ui";
import { useCallback, useEffect, useRef, useState } from "react";
import { AutomixError, type AutomixArrangement, type AutomixDiagnostic, type AutomixOptions, type AutomixStatus, type AutomixTrack } from "../bridge/host";
import { formatTime } from "../components/format";
import { PanelBody } from "../components/PanelBody";
import { useServices, useStudio } from "../services";

const DEFAULT_OPTIONS: AutomixOptions = { vibe: "smooth", bold: "club", stay: "medium", lead: true, max_decks: 2 };
const VIBES: readonly AutomixOptions["vibe"][] = ["smooth", "build", "party", "wind"];
const BOLDNESS: readonly AutomixOptions["bold"][] = ["subtle", "club", "wild"];
const STAYS: readonly AutomixOptions["stay"][] = ["short", "medium", "long"];
const DEFAULT_ENERGY = 0.5;

interface Plan {
  readonly arrangement: AutomixArrangement;
  readonly tracks: readonly AutomixTrack[];
}

function Diagnostics({ list }: { list: readonly AutomixDiagnostic[] }) {
  if (list.length === 0) return null;
  return (
    <ul className="studio-list" aria-label="Automix notes">
      {list.map((one, at) => (
        <li key={`${one.code}-${at}`} className={one.severity === "error" ? "inline-error" : undefined} role={one.severity === "error" ? "alert" : undefined}>
          <span className={`studio-badge${one.severity === "error" ? " studio-badge-danger" : ""}`}>{one.severity}</span> {one.message}
        </li>
      ))}
    </ul>
  );
}

export function ArrangementPanel() {
  const { studio, host } = useServices();
  const automix = host.automix;
  const queue = useStudio((state) => state.queue);
  const connection = useStudio((state) => state.connection);
  const [options, setOptions] = useState(DEFAULT_OPTIONS);
  const [plan, setPlan] = useState<Plan | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [problem, setProblem] = useState<{ message: string; diagnostics: readonly AutomixDiagnostic[] } | null>(null);
  const [status, setStatus] = useState<AutomixStatus | null>(null);
  const seed = useRef(1);

  const fail = (error: unknown) =>
    setProblem({ message: error instanceof Error ? error.message : String(error), diagnostics: error instanceof AutomixError ? error.diagnostics : [] });

  useEffect(() => {
    if (!status?.active) return;
    const timer = setInterval(() => void automix.status().then(setStatus, fail), 1000);
    return () => clearInterval(timer);
  }, [automix, status?.active]);

  const prepare = useCallback(async (): Promise<AutomixTrack[]> => {
    const tracks: AutomixTrack[] = [];
    for (const [at, item] of queue.entries()) {
      setBusy(`Preparing ${item.track.title} (${at + 1} of ${queue.length})`);
      const prepared = await host.prepareTrack(item.pluginId, item.track, `automix-${Date.now().toString(36)}-${at}`);
      tracks.push({
        track: prepared.track, title: item.track.title, artist: item.track.artist, track_hash: prepared.stems.track_hash, duration_seconds: prepared.duration_seconds ?? item.track.durationSec ?? 0,
        bpm: prepared.beat_grid.bpm, beats: prepared.beat_grid.beats, downbeat_index: prepared.beat_grid.downbeat_index, beats_per_bar: prepared.beat_grid.beats_per_bar ?? 4, key: null,
        energy: DEFAULT_ENERGY, stems: { state: "ready", model_id: prepared.stems.model_id }, sections: [],
      });
    }
    return tracks;
  }, [host, queue]);

  const run = async (label: string, action: () => Promise<void>) => {
    setProblem(null);
    setBusy(label);
    try { await action(); } catch (error) { fail(error); } finally { setBusy(null); }
  };

  const planSet = (base?: AutomixArrangement) => run("Planning", async () => {
    const tracks = base && plan ? plan.tracks : await prepare();
    seed.current += base ? 0 : 1;
    const arrangement = await automix.plan({ seed: seed.current, options, tracks, ...(base ? { base } : {}) });
    setPlan({ arrangement, tracks });
  });

  const toggleLock = (kind: "songs" | "transitions", id: string) => {
    if (!plan) return;
    const arrangement = {
      ...plan.arrangement,
      [kind]: plan.arrangement[kind].map((one) => (one.id === id ? { ...one, locked: !one.locked, origin: "user" as const } : one)),
    } as AutomixArrangement;
    setPlan({ ...plan, arrangement });
  };

  const apply = () => run("Sending to the engine", async () => {
    if (!plan) return;
    const sent = await automix.apply(plan.arrangement, plan.tracks);
    setStatus(await automix.status());
    studio.announce(`Automix started: ${sent.commands} commands scheduled.`);
    if (sent.warnings.length > 0) setProblem({ message: "Automix started with warnings.", diagnostics: sent.warnings });
  });

  const titleOf = (song: AutomixArrangement["songs"][number]) => queue.find((item) => item.track.id === song.track.track_id)?.track.title ?? song.track.track_id;

  return (
    <PanelBody label="Arrangement" className="arrangement">
      {queue.length === 0 ? (
        <StateBlock kind="empty" title="Nothing lined up" detail="Choose “Add to arrangement” in the browser to build a set." />
      ) : (
        <ol className="studio-list queue" aria-label="Songs lined up">
          {queue.map((item, index) => (
            <li key={item.key} className="studio-row queue-row">
              <span className="queue-index">{index + 1}</span>
              <span className="queue-title">{item.track.title}</span>
              <span className="queue-artist">{item.track.artist}</span>
              <span className="song-meta">{item.track.durationSec ? formatTime(item.track.durationSec) : ""}</span>
              <button type="button" className="studio-button" aria-label={`Load ${item.track.title} to Deck A`} onClick={() => void studio.loadTrack(1, item.pluginId, item.track)}>A</button>
              <button type="button" className="studio-button" aria-label={`Load ${item.track.title} to Deck B`} onClick={() => void studio.loadTrack(2, item.pluginId, item.track)}>B</button>
              <button type="button" className="studio-button" aria-label={`Move ${item.track.title} up`} disabled={index === 0} onClick={() => studio.moveQueued(item.key, -1)}>↑</button>
              <button type="button" className="studio-button" aria-label={`Move ${item.track.title} down`} disabled={index === queue.length - 1} onClick={() => studio.moveQueued(item.key, 1)}>↓</button>
              <button type="button" className="studio-button studio-button-danger" aria-label={`Remove ${item.track.title}`} onClick={() => studio.removeQueued(item.key)}>Remove</button>
            </li>
          ))}
        </ol>
      )}

      <section aria-labelledby="automix-options">
        <h3 id="automix-options">Automix</h3>
        <div className="row-actions">
          <label className="field"><span>Vibe</span><select className="studio-input" value={options.vibe} onChange={(event) => setOptions({ ...options, vibe: event.target.value as AutomixOptions["vibe"] })}>{VIBES.map((one) => <option key={one} value={one}>{one}</option>)}</select></label>
          <label className="field"><span>Transitions</span><select className="studio-input" value={options.bold} onChange={(event) => setOptions({ ...options, bold: event.target.value as AutomixOptions["bold"] })}>{BOLDNESS.map((one) => <option key={one} value={one}>{one}</option>)}</select></label>
          <label className="field"><span>Time in each song</span><select className="studio-input" value={options.stay} onChange={(event) => setOptions({ ...options, stay: event.target.value as AutomixOptions["stay"] })}>{STAYS.map((one) => <option key={one} value={one}>{one}</option>)}</select></label>
          <label className="field"><span>Lead with the vocal</span><input type="checkbox" checked={options.lead} onChange={(event) => setOptions({ ...options, lead: event.target.checked })} /></label>
        </div>
        <div className="row-actions">
          <button type="button" className="studio-button studio-button-primary" disabled={queue.length === 0 || busy !== null} onClick={() => void planSet()}>Plan a set from the lineup</button>
          <button type="button" className="studio-button" disabled={!plan || busy !== null} onClick={() => plan && void planSet(plan.arrangement)}>Replan, keeping what I changed</button>
          <button type="button" className="studio-button studio-button-primary" disabled={!plan || busy !== null || connection !== "connected"} onClick={() => void apply()}>Play the set</button>
          <button type="button" className="studio-button studio-button-danger" disabled={!status?.active} onClick={() => void automix.stop().then(() => automix.status()).then(setStatus, fail)}>Stop sending</button>
        </div>
        {busy ? <StateBlock kind="pending" title={busy} /> : null}
        {problem ? <><p className="inline-error" role="alert">Automix: {problem.message}</p><Diagnostics list={problem.diagnostics} /></> : null}
        {status?.active ? <p role="status">Playing the set: {status.sent} of {status.total} commands sent, {status.pending} scheduled.</p> : null}
      </section>

      {plan ? (
        <section aria-labelledby="automix-plan">
          <h3 id="automix-plan">Planned set</h3>
          <ol className="studio-list" aria-label="Planned songs">
            {plan.arrangement.songs.map((song) => (
              <li key={song.id} className="studio-row">
                <span className="queue-title">{titleOf(song)}</span>
                <span className="song-meta">beat {song.at_beat} · {song.beats} beats</span>
                <span className="studio-badge">{song.origin === "user" ? "yours" : "auto"}</span>
                <button type="button" className="studio-button" aria-pressed={song.locked} aria-label={`Lock ${titleOf(song)} in place`} onClick={() => toggleLock("songs", song.id)}>{song.locked ? "Locked" : "Lock"}</button>
              </li>
            ))}
          </ol>
          <ul className="studio-list" aria-label="Planned transitions">
            {plan.arrangement.transitions.map((transition) => (
              <li key={transition.id} className="studio-row">
                <span>{transition.kind}</span>
                <span className="song-meta">at beat {transition.at_beat} over {transition.beats} beats</span>
                <button type="button" className="studio-button" aria-pressed={transition.locked} aria-label={`Lock the ${transition.kind} at beat ${transition.at_beat}`} onClick={() => toggleLock("transitions", transition.id)}>{transition.locked ? "Locked" : "Lock"}</button>
              </li>
            ))}
          </ul>
          <Diagnostics list={plan.arrangement.diagnostics} />
        </section>
      ) : null}
    </PanelBody>
  );
}
