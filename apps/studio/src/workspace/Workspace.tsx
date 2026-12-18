import { DockviewReact, type DockviewApi, type DockviewReadyEvent, type IDockviewPanelProps } from "dockview-react";
import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type FunctionComponent } from "react";
import type { Workspace as WorkspaceName } from "../bridge/control";
import { bindKeymap } from "../commands/keymap";
import { CommandFailure } from "../commands/types";
import { DECK_LETTER } from "../components/format";
import { PANELS, panelTitle } from "../panels/registry";
import { useServices, useStore } from "../services";
import type { DeckCount } from "../state/decks";
import { anyAudible } from "../shell/audible";
import { browserWindow, type AppWindow } from "../shell/appWindow";
import { CommandPalette } from "../shell/CommandPalette";
import { HintBar } from "../shell/HintBar";
import { HintProvider, ShellHints } from "../shell/hints";
import { PaletteRecents } from "../shell/paletteModel";
import { HelpSheet } from "./HelpSheet";
import { applyDefaultLayout, closeSheets, openPanel, restoreLayout } from "./layout";
import { DEFAULT_PROFILE, layoutKey, type DimLevel, type LayoutKey } from "./profiles";
import { TopBar } from "./TopBar";
import { useProfileSettings } from "./useProfile";
import { WorkspaceContext, type WorkspaceActions } from "./WorkspaceContext";
import "./workspace.css";

const COMPONENTS = Object.fromEntries(PANELS.map((panel) => [panel.id, panel.component])) as Record<string, FunctionComponent<IDockviewPanelProps>>;

const AUTOSAVE_MS = 600;
const DIM: Readonly<Record<DimLevel, number>> = { 100: 1, 70: 0.7, 45: 0.45 };
/** How long the top bar asks for a hold to quit before it goes back (DESIGN.md, Booth rules: Quit). */
export const QUIT_ASK_MS = 5000;

const bodies = () => [...document.querySelectorAll<HTMLElement>("[data-panel-body]")].filter((body) => body.getClientRects().length > 0);

function focusBody(label: string, inner?: string): void {
  requestAnimationFrame(() => {
    const body = bodies().find((one) => one.getAttribute("aria-label") === label);
    (inner ? body?.querySelector<HTMLElement>(inner) ?? body : body)?.focus();
  });
}

/** F6 / Shift+F6 move between panel bodies: the dock's own tabs are pointer-first. */
function cyclePanels(backwards: boolean): void {
  const shown = bodies();
  if (shown.length === 0) return;
  const current = shown.findIndex((body) => body.contains(document.activeElement));
  shown[(current + (backwards ? -1 : 1) + shown.length) % shown.length]!.focus();
}

/** After a switch (DESIGN.md, Switching): Booth focuses the first deck's play button, Studio the library search. */
function focusAfterSwitch(workspace: WorkspaceName): void {
  requestAnimationFrame(() => {
    const target = workspace === "booth"
      ? document.querySelector<HTMLElement>("[data-panel-body] .play-button") : document.querySelector<HTMLElement>("[data-panel-body] input[type=search], [data-panel-body] .search-input");
    target?.focus();
  });
}

export interface WorkspaceProps {
  /** The window to quit and whose close button to guard; the browser tab when absent. */
  readonly appWindow?: AppWindow;
}

/**
 * The app frame: top bar, the dock with the workspace's layout, and the hint bar; plus the palette and help. Switching workspace or deck
 * count changes only which layout is shown: nothing here sends an engine command (DESIGN.md, Switching).
 */
export function Workspace({ appWindow }: WorkspaceProps) {
  const { profiles, studio, commands, control, theme, documents } = useServices();
  const settings = useProfileSettings();
  const problem = useStore(profiles.state, (state) => state.problem);
  const hints = useMemo(() => new ShellHints(), []);
  const recents = useMemo(() => new PaletteRecents(documents), [documents]);
  const windowControl = useMemo(() => appWindow ?? browserWindow(), [appWindow]);
  const [help, setHelp] = useState(false);
  const [palette, setPalette] = useState(false);
  const [quitAsk, setQuitAsk] = useState(false);
  const closeHelp = useCallback(() => setHelp(false), []);
  const closePalette = useCallback(() => setPalette(false), []);
  const api = useRef<DockviewApi | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const loading = useRef(false);
  const shown = useRef<LayoutKey | null>(null);
  const key = layoutKey(settings.workspace, settings.decks);
  const locked = settings.workspace === "booth" && settings.boothLocked;

  useEffect(() => {
    void recents.load().catch((error: unknown) => studio.fail("Command palette", `Recent commands could not be read: ${error instanceof Error ? error.message : String(error)}`));
  }, [recents, studio]);

  useEffect(() => {
    if (problem) studio.fail("Profile", problem);
  }, [problem, studio]);

  const saveNow = useCallback(async () => {
    if (api.current && shown.current) await profiles.saveLayout(shown.current, api.current.toJSON());
  }, [profiles]);

  /** Shows the active profile's layout for the current workspace and deck count, or the default with a hint when it is unusable. */
  const show = useCallback(() => {
    if (!api.current) return;
    const { workspace, decks } = profiles.state.get().settings;
    const next = layoutKey(workspace, decks);
    loading.current = true;
    try {
      const saved = profiles.layout(next);
      if (!restoreLayout(api.current, saved, workspace, decks) && saved !== null) {
        studio.fail("Layout", `The saved ${workspace === "booth" ? "Booth" : "Studio"} layout for ${decks} decks could not be used. Showing the default.`);
      }
      shown.current = next;
    } finally {
      loading.current = false;
    }
  }, [profiles, studio]);

  const setWorkspace = useCallback(async (workspace: WorkspaceName) => {
    if (profiles.state.get().settings.workspace === workspace) return;
    // Sheets open in Studio close on the switch (their jobs keep running); the palette and help list the old workspace's commands.
    if (api.current) {
      loading.current = true;
      closeSheets(api.current);
      loading.current = false;
    }
    setPalette(false);
    setHelp(false);
    await saveNow();
    await profiles.update({ workspace });
    await control.setWorkspace(workspace);
  }, [control, profiles, saveNow]);

  const setDecks = useCallback(async (decks: DeckCount) => {
    if (profiles.state.get().settings.decks === decks) return;
    if (decks === 2) {
      const playing = ([3, 4] as const).filter((deck) => studio.state.get().decks[deck].transport.playing);
      if (playing.length > 0) {
        throw new CommandFailure("app", "decks_playing", `Deck ${playing.map((deck) => DECK_LETTER[deck]).join(" and ")} is playing. Stop it before showing two decks.`);
      }
    }
    await saveNow();
    await profiles.update({ decks });
  }, [profiles, saveNow, studio]);

  const quit = useCallback(() => {
    if (anyAudible(studio.state.get())) setQuitAsk(true);
    else void windowControl.quit();
  }, [studio, windowControl]);

  useEffect(() => {
    if (!quitAsk) return;
    const timer = setTimeout(() => setQuitAsk(false), QUIT_ASK_MS);
    return () => clearTimeout(timer);
  }, [quitAsk]);

  useEffect(() => windowControl.onCloseRequested(() => {
    if (!anyAudible(studio.state.get())) return true;
    setQuitAsk(true);
    return false;
  }), [studio, windowControl]);

  useEffect(() => {
    if (!api.current || shown.current === key) return;
    show();
    focusAfterSwitch(settings.workspace);
  }, [key, settings.workspace, show]);

  useEffect(() => {
    api.current?.updateOptions({ locked, disableDnd: locked });
  }, [locked]);

  const actions = useMemo<WorkspaceActions>(() => ({
    openPanel: (id) => {
      if (!api.current) return;
      const { workspace, decks, boothLocked } = profiles.state.get().settings;
      if (workspace === "booth" && boothLocked && !api.current.getPanel(id)) {
        hints.say(`Unlock the Booth layout to add ${panelTitle(id)}`);
        return;
      }
      if (openPanel(api.current, id, workspace, decks)) focusBody(panelTitle(id));
      else hints.say(`${panelTitle(id)} is not available in ${workspace === "booth" ? "Booth" : "Studio"}`);
    },
    resetLayout: () => {
      if (!api.current || !shown.current) return;
      const { workspace, decks } = profiles.state.get().settings;
      void profiles.resetLayout(shown.current);
      applyDefaultLayout(api.current, workspace, decks);
    },
    saveProfile: async (name) => {
      await saveNow();
      await profiles.saveAs(name);
    },
    switchProfile: async (name) => {
      await saveNow();
      await profiles.open(name);
      shown.current = null;
      show();
    },
    deleteProfile: async (name) => {
      await profiles.remove(name);
      await profiles.open(DEFAULT_PROFILE);
      shown.current = null;
      show();
    },
    setWorkspace: (workspace) => void setWorkspace(workspace),
    setDecks: (decks) => void setDecks(decks).catch((error: unknown) => hints.say(error instanceof Error ? error.message : String(error))),
    setBoothLocked: (boothLocked) => void profiles.update({ boothLocked }),
    setDim: (dim) => void profiles.update({ dim }),
  }), [hints, profiles, saveNow, setDecks, setWorkspace, show]);

  const onReady = useCallback((event: DockviewReadyEvent) => {
    api.current = event.api;
    event.api.onDidLayoutChange(() => {
      if (loading.current) return;
      if (timer.current) clearTimeout(timer.current);
      timer.current = setTimeout(() => void saveNow(), AUTOSAVE_MS);
    });
    show();
    void control.setWorkspace(profiles.state.get().settings.workspace);
  }, [control, profiles, saveNow, show]);

  useEffect(() => () => { if (timer.current) clearTimeout(timer.current); }, []);

  useEffect(() => bindKeymap({ commands, studio, workspace: () => profiles.state.get().settings.workspace }), [commands, profiles, studio]);

  useEffect(() => {
    const stops = [
      commands.provide("workspace", ({ workspace }) => void setWorkspace(workspace ?? (profiles.state.get().settings.workspace === "studio" ? "booth" : "studio"))),
      commands.provide("help_sheet", () => setHelp(true)),
      commands.provide("palette", () => setPalette((open) => !open)),
      commands.provide("quit", quit),
      commands.provide("panel_focus", ({ backwards }) => cyclePanels(backwards)),
      commands.provide("panel_open", ({ panel }) => actions.openPanel(panel)),
      commands.provide("panel_close", () => {
        if (locked) hints.say("Unlock the Booth layout to close panels");
        else api.current?.activePanel?.api.close();
      }),
      commands.provide("deck_layout", ({ count }) => setDecks(count)),
      commands.provide("booth_lock", ({ locked: next }) => void profiles.update({ boothLocked: next ?? !profiles.state.get().settings.boothLocked })),
      commands.provide("dim", ({ level }) => void profiles.update({ dim: level })),
      commands.provide("deck_focus", ({ deck }) => focusBody(`Deck ${DECK_LETTER[deck]}`, ".play-button")),
      commands.provide("settings", () => actions.openPanel("settings")),
      commands.provide("theme", ({ theme: name }) => theme.select(name)),
      commands.provide("fullscreen", () => {
        if (document.fullscreenElement) void document.exitFullscreen();
        else void document.documentElement.requestFullscreen();
      }),
    ];
    return () => stops.forEach((stop) => stop());
  }, [actions, commands, hints, locked, profiles, quit, setDecks, setWorkspace, theme]);

  const dim = settings.workspace === "booth" ? DIM[settings.dim] : 1;
  const quitPrompt = useMemo(() => (quitAsk ? { onQuit: () => void windowControl.quit(), onCancel: () => setQuitAsk(false) } : null), [quitAsk, windowControl]);
  return (
    <HintProvider value={hints}>
      <WorkspaceContext.Provider value={actions}>
        <div className="workspace" data-workspace={settings.workspace} data-decks={settings.decks} data-locked={locked || undefined} style={{ "--studio-dim": dim } as CSSProperties}>
          <TopBar onHelp={() => setHelp(true)} quit={quitPrompt} />
          <main className={`app-main${locked ? " is-locked" : ""}`}>
            <DockviewReact className="studio-dock" components={COMPONENTS} onReady={onReady} locked={locked} disableDnd={locked} />
          </main>
          <HintBar workspace={settings.workspace} decks={settings.decks} />
          {palette ? <CommandPalette workspace={settings.workspace} recents={recents} onClose={closePalette} /> : null}
          {help ? <HelpSheet onClose={closeHelp} workspace={settings.workspace} /> : null}
        </div>
      </WorkspaceContext.Provider>
    </HintProvider>
  );
}
