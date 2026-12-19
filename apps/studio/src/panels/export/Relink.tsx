import { StateBlock } from "@mint-studio/ui";
import { useEffect, useMemo, useState } from "react";
import type { ControlResponse } from "../../bridge/control";
import { LibraryError, primaryLocation, type LibraryTrack, type Uid } from "../../bridge/library";
import { Icon } from "../../components/Icon";
import { useServices } from "../../services";
import { useHint } from "../../shell/hints";
import { commonFolder, mapFolder } from "./relinkPaths";

type Load = { readonly state: "pending" } | { readonly state: "ready"; readonly tracks: readonly LibraryTrack[] } | { readonly state: "failed"; readonly message: string };
type Outcome = { readonly state: "relinked"; readonly path: string } | { readonly state: "outside" } | { readonly state: "failed"; readonly message: string };

const AUDIO = [{ name: "Audio", extensions: ["mp3", "m4a", "aac", "wav", "aif", "aiff", "flac", "alac", "ogg", "opus"] }] as const;

const oldPath = (track: LibraryTrack): string => {
  const location = primaryLocation(track);
  return location.file?.path ?? location.track_id;
};

const outcomeOf = (response: ControlResponse, path: string): Outcome =>
  (response.ok ? { state: "relinked", path } : { state: "failed", message: `${response.error.domain_code ?? response.error.code}: ${response.error.message}` });

const OUTCOME_TEXT = { relinked: "Relinked", outside: "Not in the old folder" } as const;

/**
 * The tracks an import kept with a missing file, relinked in bulk by swapping the folder they were in for the one the music is in now,
 * or one by one with Find… (docs/library.md: `tracks_relocate`). The new folder is chosen with the picker: the desktop reads only
 * files the DJ chose or that sit inside a folder they chose.
 */
export function RelinkMissing({ id, tracks: uids, onRemaining }: { id: string; tracks: readonly Uid[]; onRemaining: (count: number) => void }) {
  const { commands, library, system } = useServices();
  const say = useHint();
  const [load, setLoad] = useState<Load>({ state: "pending" });
  const [attempt, setAttempt] = useState(0);
  const [outcomes, setOutcomes] = useState<ReadonlyMap<Uid, Outcome>>(new Map());
  const [from, setFrom] = useState<string | null>(null);
  const [to, setTo] = useState<string | null>(null);
  const [running, setRunning] = useState(false);
  const [pickProblem, setPickProblem] = useState<string | null>(null);

  useEffect(() => {
    let live = true;
    setLoad({ state: "pending" });
    library.tracksGet(uids).then(
      (answer) => live && setLoad({ state: "ready", tracks: answer.tracks.filter((track) => track.flags.missing) }),
      (error: unknown) => live && setLoad({ state: "failed", message: error instanceof LibraryError ? `${error.code}: ${error.message}` : String(error) }),
    );
    return () => { live = false; };
  }, [library, uids, attempt]);

  const tracks = load.state === "ready" ? load.tracks : [];
  const guessed = useMemo(() => commonFolder(tracks.map(oldPath)), [tracks]);
  const folder = from ?? guessed;
  const open = tracks.filter((track) => outcomes.get(track.uid)?.state !== "relinked");
  const record = (uid: Uid, outcome: Outcome) => setOutcomes((now) => new Map(now).set(uid, outcome));

  const pickFolder = async () => {
    setPickProblem(null);
    try {
      const chosen = await system.pickFolder({ title: "Where is the music now?" });
      if (chosen) setTo(chosen);
    } catch (error) {
      setPickProblem(error instanceof Error ? error.message : String(error));
    }
  };

  const relinkAll = async () => {
    if (!to || !folder.trim()) return;
    setRunning(true);
    let relinked = 0;
    for (const track of open) {
      const path = mapFolder(oldPath(track), folder, to);
      if (path === null) {
        record(track.uid, { state: "outside" });
        continue;
      }
      const outcome = outcomeOf(await commands.run("track.relocate", { uid: track.uid, path }), path);
      if (outcome.state === "relinked") relinked += 1;
      record(track.uid, outcome);
    }
    setRunning(false);
    say(`Relinked ${relinked} of ${open.length} missing ${open.length === 1 ? "file" : "files"}`);
  };

  const find = async (track: LibraryTrack) => {
    setPickProblem(null);
    try {
      const path = await system.pickFile({ title: `Find “${track.meta.title}”`, filters: AUDIO });
      if (path) record(track.uid, outcomeOf(await commands.run("track.relocate", { uid: track.uid, path }), path));
    } catch (error) {
      setPickProblem(error instanceof Error ? error.message : String(error));
    }
  };

  const counts = { relinked: 0, outside: 0, failed: 0 };
  for (const outcome of outcomes.values()) counts[outcome.state] += 1;
  // The report's Files missing tile counts down as files are relinked here (and stays right when this list is opened again).
  const remaining = load.state === "ready" ? open.length : null;
  useEffect(() => { if (remaining !== null) onRemaining(remaining); }, [remaining, onRemaining]);

  return (
    <section id={id} className="export-relink" aria-labelledby={`${id}-title`}>
      <h5 id={`${id}-title`} className="section-label">Relink missing files</h5>
      {load.state === "pending" ? <StateBlock kind="pending" title="Reading the missing tracks" />
        : load.state === "failed" ? (
          <StateBlock kind="failed" title="The missing tracks could not be read" detail={load.message}>
            <button type="button" className="studio-button" onClick={() => setAttempt((at) => at + 1)}>Retry</button>
          </StateBlock>
        ) : tracks.length === 0 ? <StateBlock kind="empty" title="Nothing to relink" detail="Every track from this import has its file." />
        : (
          <>
            <p className="export-note">
              These tracks kept their cues and playlists. Choose the folder the music is in now: the old folder is swapped for it in every path, and each file found there is relinked.
            </p>
            <div className="export-relink-map">
              <label className="field">
                Old folder
                <input className="studio-input" value={folder} disabled={running} placeholder="D:\Music" onChange={(event) => setFrom(event.target.value)} />
              </label>
              <Icon name="right" size={16} />
              <div className="field">
                <span id={`${id}-to`}>Folder here</span>
                <div className="export-target">
                  <Icon name="folder" size={18} />
                  <span className="export-path" aria-labelledby={`${id}-to`} title={to ?? undefined}>{to ?? "None chosen"}</span>
                  <button type="button" className="studio-button" disabled={running} onClick={() => void pickFolder()}>{to ? "Change…" : "Choose…"}</button>
                </div>
              </div>
            </div>
            {pickProblem ? <p className="export-line" role="alert" data-tone="bad"><Icon name="warning" size={14} />The picker failed: {pickProblem}</p> : null}
            <div className="export-relink-run">
              <button type="button" className="studio-button studio-button-primary" disabled={running || !to || !folder.trim() || open.length === 0}
                title={!to ? "Choose the folder the music is in now" : !folder.trim() ? "Type the old folder" : undefined} onClick={() => void relinkAll()}>
                {running ? "Relinking…" : open.length === 0 ? "All relinked" : `Relink ${open.length} ${open.length === 1 ? "file" : "files"}`}
              </button>
              <p className="export-note" role="status">
                {outcomes.size === 0 ? `${tracks.length} missing` : [
                  `${counts.relinked} relinked`,
                  counts.outside > 0 ? `${counts.outside} not in ${folder}` : null,
                  counts.failed > 0 ? `${counts.failed} not found there` : null,
                ].filter(Boolean).join(" · ")}
              </p>
            </div>
            <ul className="export-relink-list" aria-label="Missing tracks">
              {tracks.map((track) => {
                const outcome = outcomes.get(track.uid);
                return (
                  <li key={track.uid} data-state={outcome?.state}>
                    <Icon name={outcome?.state === "relinked" ? "check" : "warning"} size={14} />
                    <span className="export-relink-text">
                      <span className="export-relink-name">{track.meta.artist ? `${track.meta.artist} – ` : ""}{track.meta.title}</span>
                      <span className="export-relink-path" title={outcome?.state === "relinked" ? `Was ${oldPath(track)}` : oldPath(track)}>
                        {outcome?.state === "failed" ? outcome.message : outcome?.state === "relinked" ? outcome.path : oldPath(track)}
                      </span>
                    </span>
                    {outcome && outcome.state !== "failed" ? <span className="export-relink-state">{OUTCOME_TEXT[outcome.state]}</span> : null}
                    {outcome?.state === "relinked" ? null : (
                      <button type="button" className="studio-button studio-button-ghost" disabled={running} aria-label={`Find ${track.meta.title}…`} onClick={() => void find(track)}>
                        Find…
                      </button>
                    )}
                  </li>
                );
              })}
            </ul>
          </>
        )}
    </section>
  );
}
