import { DockviewReact, type DockviewApi, type DockviewReadyEvent, type IDockviewPanelProps } from "dockview-react";
import { useCallback, useEffect, useMemo, useRef, useState, type FunctionComponent } from "react";
import { ArrangementPanel } from "../panels/ArrangementPanel";
import { BrowserPanel } from "../panels/BrowserPanel";
import { DeckPanel } from "../panels/DeckPanel";
import { MixerPanel } from "../panels/MixerPanel";
import { PluginsPanel } from "../panels/PluginsPanel";
import { SettingsPanel } from "../panels/SettingsPanel";
import { StemRackPanel } from "../panels/StemRackPanel";
import { ThemePanel } from "../panels/ThemePanel";
import { WaveformsPanel } from "../panels/WaveformsPanel";
import { useServices, useStore } from "../services";
import { HelpSheet } from "./HelpSheet";
import { applyDefaultLayout, openPanel, panelTitle, restoreLayout, type PanelId } from "./layout";
import { DEFAULT_PROFILE } from "./profiles";
import { bindShortcuts } from "./shortcuts";
import { TopBar } from "./TopBar";
import { WorkspaceContext, type WorkspaceActions } from "./WorkspaceContext";

const COMPONENTS: Record<PanelId, FunctionComponent<IDockviewPanelProps>> = {
  waveforms: WaveformsPanel,
  "deck-1": () => <DeckPanel deck={1} />,
  "deck-2": () => <DeckPanel deck={2} />,
  mixer: MixerPanel,
  stems: StemRackPanel,
  browser: BrowserPanel,
  arrangement: ArrangementPanel,
  settings: SettingsPanel,
  plugins: PluginsPanel,
  theme: ThemePanel,
};

const AUTOSAVE_MS = 600;

function focusBody(label: string): void {
  requestAnimationFrame(() => {
    const bodies = [...document.querySelectorAll<HTMLElement>("[data-panel-body]")];
    bodies.find((body) => body.getAttribute("aria-label") === label)?.focus();
  });
}

/** F6 / Shift+F6 move between panel bodies: the dock's own tabs are pointer-first. */
function cyclePanels(backwards: boolean): void {
  const bodies = [...document.querySelectorAll<HTMLElement>("[data-panel-body]")].filter((body) => body.offsetParent !== null || body.getClientRects().length > 0);
  if (bodies.length === 0) return;
  const current = bodies.findIndex((body) => body.contains(document.activeElement));
  const next = (current + (backwards ? -1 : 1) + bodies.length) % bodies.length;
  bodies[next]!.focus();
}

export function Workspace() {
  const { profiles, studio } = useServices();
  const [help, setHelp] = useState(false);
  const closeHelp = useCallback(() => setHelp(false), []);
  const api = useRef<DockviewApi | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const loading = useRef(false);
  const active = useStore(profiles.state, (state) => state.active);
  const activeRef = useRef(active);
  activeRef.current = active;

  const saveNow = useCallback(async (name: string) => {
    if (api.current) await profiles.save(name, api.current.toJSON());
  }, [profiles]);

  const show = useCallback(async (name: string) => {
    if (!api.current) return;
    loading.current = true;
    try {
      restoreLayout(api.current, await profiles.load(name));
    } finally {
      loading.current = false;
    }
  }, [profiles]);

  const actions = useMemo<WorkspaceActions>(() => ({
    openPanel: (id) => { if (api.current) { openPanel(api.current, id); focusBody(panelTitle(id)); } },
    resetLayout: () => { if (api.current) applyDefaultLayout(api.current); },
    saveProfile: async (name) => {
      await saveNow(name);
      await profiles.activate(name);
    },
    switchProfile: async (name) => {
      await saveNow(activeRef.current);
      await profiles.activate(name);
      await show(name);
    },
    deleteProfile: async (name) => {
      await profiles.remove(name);
      await profiles.activate(DEFAULT_PROFILE);
      await show(DEFAULT_PROFILE);
    },
  }), [profiles, saveNow, show]);

  const onReady = useCallback((event: DockviewReadyEvent) => {
    api.current = event.api;
    event.api.onDidLayoutChange(() => {
      if (loading.current) return;
      if (timer.current) clearTimeout(timer.current);
      timer.current = setTimeout(() => void saveNow(activeRef.current), AUTOSAVE_MS);
    });
    void show(profiles.state.get().active);
  }, [profiles, saveNow, show]);

  useEffect(() => () => { if (timer.current) clearTimeout(timer.current); }, []);

  useEffect(() => bindShortcuts(studio), [studio]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const typing = event.target instanceof HTMLElement && (event.target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(event.target.tagName));
      if (event.key === "?" && !typing && !event.ctrlKey && !event.metaKey) {
        event.preventDefault();
        setHelp(true);
      } else if (event.key === "F1") {
        event.preventDefault();
        setHelp(true);
      } else if (event.key === "F6") {
        event.preventDefault();
        cyclePanels(event.shiftKey);
      } else if (event.key.toLowerCase() === "w" && event.ctrlKey && event.shiftKey) {
        event.preventDefault();
        api.current?.activePanel?.api.close();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  return (
    <WorkspaceContext.Provider value={actions}>
      <TopBar onHelp={() => setHelp(true)} />
      <main className="app-main">
        <DockviewReact className="studio-dock" components={COMPONENTS} onReady={onReady} />
      </main>
      {help ? <HelpSheet onClose={closeHelp} /> : null}
    </WorkspaceContext.Provider>
  );
}
