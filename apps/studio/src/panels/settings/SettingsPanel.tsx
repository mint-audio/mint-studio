import { useState } from "react";
import { DECK_LETTER } from "../../components/format";
import { PanelBody } from "../../components/PanelBody";
import { useServices, useStore, useStudio } from "../../services";
import { useVisibleDecks } from "../../workspace/useProfile";
import type { MotionSetting } from "../../theme/themeController";
import { DEFAULT_PROFILE } from "../../workspace/profiles";
import { useWorkspace } from "../../workspace/WorkspaceContext";
import { useEffect } from "react";
import type { Accelerator } from "../../bridge/host";
import { AudioDevices, HardwareSection, RecordSection } from "./SettingsSections";

const MOTION_LABEL: Record<MotionSetting, string> = { system: "Follow the system", reduce: "Reduce motion", full: "Full motion" };

function Accelerators() {
  const { host } = useServices();
  const [list, setList] = useState<readonly Accelerator[] | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    host.accelerators().then((next) => live && setList(next), (error: unknown) => live && setProblem(error instanceof Error ? error.message : String(error)));
    return () => { live = false; };
  }, [host]);
  if (problem) return <p className="inline-error" role="alert">Stem acceleration could not be read: {problem}</p>;
  if (!list) return <p>Checking…</p>;
  return (
    <ul className="studio-list">
      {list.map((one) => (
        <li key={one.provider} className="studio-row">
          <strong>{one.provider.toUpperCase()}</strong>
          <span className={`studio-badge${one.state === "active" ? " studio-badge-accent" : ""}`}>{one.state === "active" ? "In use" : one.state === "available" ? "Available" : "Unavailable"}</span>
          {one.reason ? <span>{one.reason}</span> : null}
        </li>
      ))}
    </ul>
  );
}

export function SettingsPanel() {
  const { theme, profiles, mock, engine, host } = useServices();
  const workspace = useWorkspace();
  const output = useStudio((state) => state.output);
  const xruns = useStudio((state) => state.xruns);
  const decks = useStudio((state) => state.decks);
  const shownDecks = useVisibleDecks();
  const connection = useStudio((state) => state.connection);
  const motion = useStore(theme.state, (state) => state.motion);
  const reduced = useStore(theme.state, (state) => state.reducedMotion);
  const profile = useStore(profiles.state, (state) => state);
  const [name, setName] = useState("");

  return (
    <PanelBody label="Settings" className="settings">
      <section aria-labelledby="set-output">
        <h3 id="set-output">Output</h3>
        {output ? (
          <dl className="readout">
            <div><dt>Device</dt><dd>{output.device} ({output.host}, {output.mode})</dd></div>
            <div><dt>Format</dt><dd>{output.sampleRate} Hz, {output.bufferFrames} frames</dd></div>
            <div><dt>Latency</dt><dd>{output.reportedLatencyMs.toFixed(1)} ms reported{output.measuredRoundTripMs === null ? ", not measured" : `, ${output.measuredRoundTripMs.toFixed(1)} ms measured`}</dd></div>
            <div><dt>Dropouts</dt><dd>{xruns}</dd></div>
            {output.fallback ? <div><dt>Fallback</dt><dd>{output.fallback}</dd></div> : null}
          </dl>
        ) : <p>{connection === "connected" ? "No output device is open." : "The engine has not reported an output yet."}</p>}
      </section>

      <section aria-labelledby="set-devices">
        <h3 id="set-devices">Audio devices</h3>
        <AudioDevices />
      </section>

      <section aria-labelledby="set-record">
        <h3 id="set-record">Recording</h3>
        <RecordSection />
      </section>

      <section aria-labelledby="set-hardware">
        <h3 id="set-hardware">Controllers</h3>
        <HardwareSection />
      </section>

      <section aria-labelledby="set-motion">
        <h3 id="set-motion">Motion</h3>
        <label className="field">
          <span>Animation</span>
          <select className="studio-input" value={motion} onChange={(event) => theme.setMotion(event.target.value as MotionSetting)}>
            {(Object.keys(MOTION_LABEL) as MotionSetting[]).map((key) => <option key={key} value={key}>{MOTION_LABEL[key]}</option>)}
          </select>
        </label>
        <p>{reduced ? "Motion is reduced: nothing animates." : "Motion is on."}</p>
      </section>

      <section aria-labelledby="set-profiles">
        <h3 id="set-profiles">Layouts</h3>
        {profile.problem ? <p className="inline-error" role="alert">{profile.problem}</p> : null}
        <label className="field">
          <span>Active layout</span>
          <select className="studio-input" value={profile.active} onChange={(event) => void workspace.switchProfile(event.target.value)}>
            {[DEFAULT_PROFILE, ...profile.names.filter((one) => one !== DEFAULT_PROFILE)].map((one) => <option key={one} value={one}>{one}</option>)}
          </select>
        </label>
        <div className="row-actions">
          <button type="button" className="studio-button" onClick={() => void workspace.saveProfile(profile.active)}>Save changes to “{profile.active}”</button>
          <button type="button" className="studio-button" onClick={workspace.resetLayout}>Reset arrangement of panels</button>
          <button type="button" className="studio-button studio-button-danger" disabled={profile.active === DEFAULT_PROFILE} onClick={() => void workspace.deleteProfile(profile.active)}>Delete “{profile.active}”</button>
        </div>
        <form className="row-actions" onSubmit={(event) => { event.preventDefault(); if (name.trim()) { void workspace.saveProfile(name.trim()); setName(""); } }}>
          <label className="field field-grow"><span>New layout name</span><input className="studio-input" value={name} onChange={(event) => setName(event.target.value)} /></label>
          <button type="submit" className="studio-button" disabled={!name.trim()}>Save as new layout</button>
        </form>
      </section>

      <section aria-labelledby="set-stems">
        <h3 id="set-stems">Stem acceleration</h3>
        <Accelerators />
      </section>

      <section aria-labelledby="set-keys">
        <h3 id="set-keys">Keyboard</h3>
        <ul className="studio-list">
          <li>Press ? (or F1) anywhere for every deck, mixer and panel shortcut.</li>
          <li>Arrow keys on a knob or fader: step. Shift: coarse. Alt: fine. Home / End: min / max. Delete or double-click: reset.</li>
          <li>Ctrl+Shift+W: close the focused panel (reopen it from Panels in the top bar)</li>
        </ul>
      </section>

      <section aria-labelledby="set-bridges">
        <h3 id="set-bridges">Connections</h3>
        <dl className="readout">
          <div><dt>Engine</dt><dd>{engine.label}</dd></div>
          <div><dt>Plugin host</dt><dd>{host.label}</dd></div>
          <div><dt>Decks</dt><dd>{shownDecks.map((deck) => `${DECK_LETTER[deck]}: ${decks[deck].stage}`).join(", ")}</dd></div>
        </dl>
      </section>

      {mock ? (
        <section aria-labelledby="set-mock">
          <h3 id="set-mock">Demo controls</h3>
          <p>These exist only because the mock engine and host are connected.</p>
          <div className="row-actions">
            <button type="button" className="studio-button" onClick={() => mock.engine.loseOutputDevice()}>Unplug output device</button>
            <button type="button" className="studio-button" onClick={() => mock.engine.restoreOutputDevice()}>Plug output device back in</button>
            <button type="button" className="studio-button" onClick={() => mock.engine.disconnect()}>Drop engine connection</button>
            <button type="button" className="studio-button" onClick={() => mock.engine.failNextLoad()}>Fail the next deck load</button>
            <button type="button" className="studio-button" onClick={() => mock.host.failNextStemJob()}>Fail the next stem split</button>
            <button type="button" className="studio-button" onClick={() => mock.setup.setDemoState("not_installed")}>Stem setup: nothing installed</button>
            <button type="button" className="studio-button" onClick={() => mock.setup.setDemoState("ready")}>Stem setup: all installed</button>
            <button type="button" className="studio-button" onClick={() => mock.setup.failNextDownload()}>Fail the next model download</button>
            <button type="button" className="studio-button" onClick={() => mock.setup.failNextBenchmark()}>Crash the next benchmark on CUDA</button>
          </div>
        </section>
      ) : null}
    </PanelBody>
  );
}
