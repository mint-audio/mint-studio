import { stemColors } from "@mint-studio/theme";
import { SegmentedControl } from "@mint-studio/ui";
import { useState, type CSSProperties } from "react";
import { useServices, useStore } from "../../services";
import type { MotionSetting } from "../../theme/themeController";
import { DEFAULT_PROFILE, type DimLevel } from "../../workspace/profiles";
import { useProfileSettings } from "../../workspace/useProfile";
import { UI_SCALES, type UiScale } from "../../shell/uiScale";
import { isTauri } from "../../storage/documentStore";
import { preferencesFor } from "./preferences";
import { useWorkspace } from "../../workspace/WorkspaceContext";

const MOTION_LABEL: Readonly<Record<MotionSetting, string>> = { system: "Follow the system", reduce: "Reduce", full: "Full" };

function Themes() {
  const { theme, commands } = useServices();
  const state = useStore(theme.state, (value) => value);
  return (
    <>
      <div className="settings-themes" role="radiogroup" aria-label="Theme">
        {state.entries.map(({ theme: one, builtin }) => {
          const stems = stemColors(one);
          const swatches = [one.colors.bg, one.colors.surface, one.colors.accent, stems.voice, stems.drums, stems.bass];
          return (
            <button key={one.name} type="button" role="radio" aria-checked={state.active === one.name} className="settings-theme" onClick={() => theme.select(one.name)}>
              <span className="settings-theme-swatches" aria-hidden="true">
                {swatches.map((color, at) => <span key={at} style={{ "--swatch": color } as CSSProperties} />)}
              </span>
              <span className="settings-theme-name">{one.name}</span>
              <span className="settings-theme-note">{state.active === one.name ? "In use" : builtin ? "Built in" : "Installed"}</span>
            </button>
          );
        })}
      </div>
      {state.warnings.length > 0 ? <p className="settings-line" role="status"><span className="settings-error">⚠ {state.warnings.length} colour pairs of this theme are hard to read.</span></p> : null}
      {state.notes.map((note) => <p key={note} className="settings-line settings-dim">{note}</p>)}
      <div className="settings-actions">
        <button type="button" className="studio-button" onClick={() => void commands.run("view.panel.open", { panel: "theme" })}>Choose or import themes…</button>
      </div>
    </>
  );
}

function Layouts() {
  const { profiles } = useServices();
  const workspace = useWorkspace();
  const profile = useStore(profiles.state, (state) => state);
  const [name, setName] = useState("");
  return (
    <>
      {profile.problem ? <p className="settings-line" role="alert"><span className="settings-error">{profile.problem}</span></p> : null}
      <div className="settings-form-row">
        <label className="field field-grow">
          <span>Profile</span>
          <select className="studio-input" value={profile.active} onChange={(event) => void workspace.switchProfile(event.target.value)}>
            {[DEFAULT_PROFILE, ...profile.names.filter((one) => one !== DEFAULT_PROFILE)].map((one) => <option key={one} value={one}>{one}</option>)}
          </select>
        </label>
      </div>
      <div className="settings-actions">
        <button type="button" className="studio-button" onClick={workspace.resetLayout}>Reset this layout</button>
        <button type="button" className="studio-button studio-button-ghost studio-button-danger" disabled={profile.active === DEFAULT_PROFILE} onClick={() => void workspace.deleteProfile(profile.active)}>
          Delete “{profile.active}”
        </button>
      </div>
      <form className="settings-form-row settings-form-submit" onSubmit={(event) => { event.preventDefault(); if (name.trim()) { void workspace.saveProfile(name.trim()); setName(""); } }}>
        <label className="field field-grow"><span>Save as a new profile</span><input className="studio-input" value={name} placeholder="Name, e.g. Club night" onChange={(event) => setName(event.target.value)} /></label>
        <button type="submit" className="studio-button" disabled={!name.trim()}>Save</button>
      </form>
    </>
  );
}

/** The interface size: Auto, or a fixed zoom. The browser preview has the browser's own zoom instead. */
function InterfaceSize() {
  const services = useServices();
  const preferences = preferencesFor(services);
  const scale = useStore(preferences.state, (state) => state.preferences.uiScale);
  return (
    <div className="settings-pair">
      <div>
        <p className="settings-label">Interface size</p>
        <p className="settings-help">
          {isTauri() ? "Auto is 125 % on a window 2400 px wide or more (a 2560 × 1440 screen), 150 % on a 5K screen and 100 % below." : "The browser preview follows the browser's zoom (Ctrl + and Ctrl −)."}
        </p>
      </div>
      <SegmentedControl<UiScale>
        label="Interface size" value={scale} disabled={!isTauri()}
        options={UI_SCALES.map((value) => ({ value, label: value === "auto" ? "Auto" : `${value} %` }))}
        onChange={(value) => void preferences.update((current) => ({ ...current, uiScale: value }))}
      />
    </div>
  );
}

/** Appearance: theme, interface size, Booth dimmer, motion, and the profile's layouts. */
export function AppearanceSection() {
  const { theme } = useServices();
  const workspace = useWorkspace();
  const settings = useProfileSettings();
  const motion = useStore(theme.state, (state) => state.motion);
  const reduced = useStore(theme.state, (state) => state.reducedMotion);
  return (
    <div className="settings-stack">
      <h4 className="settings-subhead">Theme</h4>
      <Themes />
      <InterfaceSize />
      <h4 className="settings-subhead">Booth</h4>
      <div className="settings-pair">
        <div>
          <p className="settings-label">Dimmer</p>
          <p className="settings-help">Dims labels and chrome in Booth for a dark room; play, cue, time, BPM and warnings stay bright.</p>
        </div>
        <SegmentedControl<DimLevel> label="Dimmer" value={settings.dim} options={[{ value: 100, label: "100 %" }, { value: 70, label: "70 %" }, { value: 45, label: "45 %" }]} onChange={(level) => workspace.setDim(level)} />
      </div>
      <div className="settings-pair">
        <div>
          <p className="settings-label">Layout lock</p>
          <p className="settings-help">A locked Booth cannot be moved or closed by a stray drag.</p>
        </div>
        <SegmentedControl label="Booth layout lock" value={settings.boothLocked ? "locked" : "open"} options={[{ value: "locked", label: "Locked" }, { value: "open", label: "Unlocked" }]} onChange={(value) => workspace.setBoothLocked(value === "locked")} />
      </div>
      <h4 className="settings-subhead">Motion</h4>
      <div className="settings-pair">
        <p className="settings-help">{reduced ? "Motion is reduced: nothing slides or fades; meters and playheads still move." : "Menus and panels animate briefly."}</p>
        <SegmentedControl<MotionSetting> label="Motion" value={motion} options={(Object.keys(MOTION_LABEL) as MotionSetting[]).map((value) => ({ value, label: MOTION_LABEL[value] }))} onChange={(value) => theme.setMotion(value)} />
      </div>
      <h4 className="settings-subhead">Profiles and layouts</h4>
      <Layouts />
    </div>
  );
}
