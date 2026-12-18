import { useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { PanelBody } from "../../components/PanelBody";
import { useServices } from "../../services";
import { setupFlowFor } from "../setup/flow";
import { AboutSection } from "./AboutSection";
import { AppearanceSection } from "./AppearanceSection";
import { MeasureLatency, OutputDevices, OutputSummary } from "./AudioOutput";
import { Controllers } from "./Controllers";
import { Keyboard } from "./Keyboard";
import { LibrarySection } from "./LibrarySection";
import { PlaySection } from "./PlaySection";
import { StemsSection } from "./StemsSection";

export type SectionId = "audio" | "decks" | "keyboard" | "controllers" | "library" | "stems" | "appearance" | "about" | "demo";

const NAV: Readonly<Record<SectionId, string>> = {
  audio: "Audio", decks: "Decks", keyboard: "Keyboard", controllers: "Controllers", library: "Library", stems: "Stems", appearance: "Appearance", about: "About",
  demo: "Demo controls",
};

const TITLE: Readonly<Record<SectionId, string>> = {
  audio: "Audio", decks: "Decks and playing", keyboard: "Keyboard", controllers: "Controllers", library: "Library", stems: "Stems and analysis",
  appearance: "Appearance", about: "About", demo: "Demo controls",
};

function AudioSection() {
  const services = useServices();
  const openSetup = () => {
    const flow = setupFlowFor(services);
    flow.reopen();
    flow.go("output");
    void services.commands.run("view.panel.open", { panel: "setup" });
  };
  return (
    <div className="settings-stack">
      <OutputSummary />
      <MeasureLatency />
      <h4 className="settings-subhead">Output devices</h4>
      <OutputDevices />
      <div className="settings-pair">
        <p className="settings-help">Walk through output, music folders, stems, analysis and controllers again.</p>
        <button type="button" className="studio-button" onClick={openSetup}>Run Setup again…</button>
      </div>
    </div>
  );
}

/** Mock-only switches that make the demo show failures and empty states a real backend reaches on its own. */
function DemoSection() {
  const services = useServices();
  const { mock } = services;
  if (!mock) return null;
  const flow = setupFlowFor(services);
  const setup = (action: () => void) => () => {
    action();
    void flow.refreshProvision();
  };
  const groups: readonly { readonly title: string; readonly actions: readonly (readonly [string, () => void])[] }[] = [
    { title: "Engine", actions: [
      ["Unplug the output device", () => mock.engine.loseOutputDevice()], ["Plug it back in", () => mock.engine.restoreOutputDevice()],
      ["Drop the engine connection", () => mock.engine.disconnect()], ["Fail the next deck load", () => mock.engine.failNextLoad()],
      ["Fail the next pad clip load", () => mock.engine.failNextClipLoad()],
    ] },
    { title: "Stems", actions: [
      ["Fail the next stem split", () => mock.host.failNextStemJob()], ["Setup: nothing installed", setup(() => mock.setup.setDemoState("not_installed"))],
      ["Setup: all installed", setup(() => mock.setup.setDemoState("ready"))], ["Fail the next model download", () => mock.setup.failNextDownload()],
      ["Crash the next benchmark on CUDA", () => mock.setup.failNextBenchmark()],
    ] },
  ];
  return (
    <div className="settings-stack">
      <p className="settings-help">These exist only because the mock engine and host are connected.</p>
      {groups.map((group) => (
        <div key={group.title} className="settings-group" role="group" aria-label={group.title}>
          <h4 className="settings-subhead">{group.title}</h4>
          <div className="settings-actions">
            {group.actions.map(([label, action]) => <button key={label} type="button" className="studio-button" onClick={action}>{label}</button>)}
          </div>
        </div>
      ))}
    </div>
  );
}

const BODY: Readonly<Record<SectionId, () => ReactNode>> = {
  audio: () => <AudioSection />, decks: () => <PlaySection />, keyboard: () => <Keyboard />, controllers: () => <Controllers learn />,
  library: () => <LibrarySection />, stems: () => <StemsSection />, appearance: () => <AppearanceSection />, about: () => <AboutSection />,
  demo: () => <DemoSection />,
};

/**
 * Settings (DESIGN.md: a Studio sheet): sections in a vertical tab list, one shown at a time. Everything here is a registry command, a
 * bridge call or the profile's preferences; nothing changes audio except the output choice.
 */
export function SettingsPanel() {
  const { mock } = useServices();
  const sections: readonly SectionId[] = ["audio", "decks", "keyboard", "controllers", "library", "stems", "appearance", "about", ...(mock ? (["demo"] as const) : [])];
  const [current, setCurrent] = useState<SectionId>("audio");
  const tabs = useRef<(HTMLButtonElement | null)[]>([]);
  const onKey = (event: KeyboardEvent<HTMLButtonElement>, at: number) => {
    const to = event.key === "ArrowDown" ? at + 1 : event.key === "ArrowUp" ? at - 1 : event.key === "Home" ? 0 : event.key === "End" ? sections.length - 1 : null;
    if (to === null) return;
    event.preventDefault();
    const next = (to + sections.length) % sections.length;
    tabs.current[next]?.focus();
    setCurrent(sections[next]!);
  };
  return (
    <PanelBody label="Settings" className="settings">
      <nav className="settings-nav" role="tablist" aria-label="Settings sections" aria-orientation="vertical">
        {sections.map((id, at) => (
          <button
            key={id} ref={(node) => { tabs.current[at] = node; }} type="button" role="tab" id={`settings-tab-${id}`} aria-controls="settings-section"
            aria-selected={id === current} tabIndex={id === current ? 0 : -1} className="settings-tab" data-demo={id === "demo" || undefined}
            onClick={() => setCurrent(id)} onKeyDown={(event) => onKey(event, at)}
          >
            {NAV[id]}
          </button>
        ))}
      </nav>
      <section className="settings-section" role="tabpanel" id="settings-section" aria-labelledby={`settings-tab-${current}`}>
        <h3 className="settings-title">{TITLE[current]}</h3>
        {BODY[current]()}
      </section>
    </PanelBody>
  );
}
