import { DockviewReact, type AnnouncementEvent, type DockviewApi, type DockviewReadyEvent, type IDockviewPanelProps } from "dockview-react";
import { Activity, createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ComponentType, type CSSProperties, type FunctionComponent } from "react";
import type { Workspace as WorkspaceName } from "../bridge/control";
import { bindKeymap } from "../commands/keymap";
import { CommandFailure } from "../commands/types";
import { DECK_LETTER } from "../components/format";
import { DockedPanel } from "../components/PanelBody";
import { editorStore, openTrack } from "../panels/editor/session";
import { useFirstRunSetup } from "../panels/setup/firstRun";
import { PANELS, panelById, panelFits, panelTitle } from "../panels/registry";
import { useServices, useStore } from "../services";
import type { DeckCount } from "../state/decks";
import { anyAudible } from "../shell/audible";
import { browserWindow, type AppWindow } from "../shell/appWindow";
import { CommandPalette } from "../shell/CommandPalette";
import { HintBar } from "../shell/HintBar";
import { HintProvider, ShellHints } from "../shell/hints";
import { PaletteRecents } from "../shell/paletteModel";
import { useUiScale } from "../shell/uiScale";
import { preferencesFor } from "../panels/settings/preferences";
import { HelpSheet } from "./HelpSheet";
import { applyDefaultLayout, openPanel, restoreLayout } from "./layout";
import { DEFAULT_PROFILE, layoutKey, type DimLevel, type LayoutKey } from "./profiles";
import { SheetHost } from "./SheetHost";
import { TopBar } from "./TopBar";
import { useKeyBindings } from "./useKeyBindings";
import { DockWorkspaceContext, useProfileSettings } from "./useProfile";
import { WorkspaceContext, type WorkspaceActions } from "./WorkspaceContext";
import "./workspace.css";

const WORKSPACES: readonly WorkspaceName[] = ["studio", "booth"];
type PerDock<T> = Record<WorkspaceName, T>;

/** Whether a panel's dock is the one on screen. */
const DockShownContext = createContext(true);

/**
 * Both workspaces' docks stay built, so a switch only shows the other one (DESIGN.md, Switching: immediate). A panel in the hidden dock
 * keeps its state but is paused: its effects, and with them its engine subscriptions and frame callbacks, are released until it is
 * shown again (DESIGN.md, Canvas performance).
 */
function paused(Panel: ComponentType<Partial<IDockviewPanelProps>>): FunctionComponent<IDockviewPanelProps> {
  function DockPanel({ api, containerApi, params }: IDockviewPanelProps) {
    // The same element while the dock gives the same panel, so showing or hiding the dock re-renders nothing inside the panel.
    const panel = useMemo(() => <Panel api={api} containerApi={containerApi} params={params} />, [api, containerApi, params]);
    return <Activity mode={useContext(DockShownContext) ? "visible" : "hidden"}><DockedPanel.Provider value>{panel}</DockedPanel.Provider></Activity>;
  }
  return DockPanel;
}

const COMPONENTS = Object.fromEntries(PANELS.filter((panel) => !panel.sheet).map((panel) => [panel.id, paused(panel.component)])) as Record<string, FunctionComponent<IDockviewPanelProps>>;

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

/** How many frames a switch waits for the new layout's panels to mount before it gives up moving focus. */
const FOCUS_FRAMES = 30;

/**
 * After a switch (DESIGN.md, Switching): Booth focuses the first deck's play button (deck A, else the leftmost), Studio the library
 * search. Panels mount over the next frames, so it looks once per frame until the target is there.
 */
function focusAfterSwitch(workspace: WorkspaceName, root: HTMLElement): () => void {
  let frame = 0;
  let left = FOCUS_FRAMES;
  const shown = (element: Element) => (typeof element.checkVisibility === "function" ? element.checkVisibility() : true);
  const find = (): HTMLElement | null => {
    if (workspace === "studio") return root.querySelector<HTMLElement>("[data-panel-body] input[type=search], [data-panel-body] .search-input");
    const decks = [...root.querySelectorAll<HTMLElement>("[data-panel-body]")].filter((body) => /^Deck [A-D]$/.test(body.getAttribute("aria-label") ?? ""));
    const deck = decks.find((body) => body.getAttribute("aria-label") === "Deck A") ?? decks[0];
    // An empty deck has no play button to take focus (or a disabled one): the deck itself does, and Tab goes on into it.
    const play = deck?.querySelector<HTMLButtonElement>(".play-button");
    return play && !play.disabled ? play : deck ?? null;
  };
  const look = () => {
    const target = find();
    if (target && shown(target)) target.focus();
    else if (--left > 0) frame = requestAnimationFrame(look);
  };
  frame = requestAnimationFrame(look);
  return () => cancelAnimationFrame(frame);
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
  const services = useServices();
  const { profiles, studio, commands, theme, documents } = services;
  const settings = useProfileSettings();
  useFirstRunSetup();
  const problem = useStore(profiles.state, (state) => state.problem);
  const hints = useMemo(() => new ShellHints(), []);
  const recents = useMemo(() => new PaletteRecents(documents), [documents]);
  const windowControl = useMemo(() => appWindow ?? browserWindow(), [appWindow]);
  const uiScale = useStore(preferencesFor(services).state, (state) => state.preferences.uiScale);
  const scaleFailed = useCallback((message: string) => studio.fail("Interface size", message), [studio]);
  useUiScale(windowControl, uiScale, scaleFailed);
  const [help, setHelp] = useState(false);
  const [palette, setPalette] = useState(false);
  const [quitAsk, setQuitAsk] = useState(false);
  /** The Studio sheet on screen, and the control that opened the first one (focus returns there). */
  const [sheet, setSheet] = useState<{ readonly id: string; readonly returnTo: HTMLElement | null } | null>(null);
  const closeSheet = useCallback(() => setSheet(null), []);
  const closeHelp = useCallback(() => setHelp(false), []);
  const closePalette = useCallback(() => setPalette(false), []);
  /** Panels in each dock now, for the Panels menu's check marks. */
  const [openPanels, setOpenPanels] = useState<PerDock<ReadonlySet<string>>>({ studio: new Set(), booth: new Set() });
  const docks = useRef<PerDock<DockviewApi | null>>({ studio: null, booth: null });
  /** The least size each dock's layout keeps its panels at their minimums in; below it the dock scrolls instead of squeezing them. */
  const [minimums, setMinimums] = useState<PerDock<{ readonly width: number; readonly height: number }>>({ studio: { width: 0, height: 0 }, booth: { width: 0, height: 0 } });
  const frames = useRef<PerDock<HTMLDivElement | null>>({ studio: null, booth: null });
  /** The layout each dock shows, and whether it changed since it was last saved. */
  const shown = useRef<PerDock<LayoutKey | null>>({ studio: null, booth: null });
  const dirty = useRef<PerDock<boolean>>({ studio: false, booth: false });
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const loading = useRef(false);
  const key = layoutKey(settings.workspace, settings.decks);
  const locked = settings.workspace === "booth" && settings.boothLocked;
  /** The dock on screen. */
  const active = useCallback(() => docks.current[profiles.state.get().settings.workspace], [profiles]);

  useEffect(() => {
    void recents.load().catch((error: unknown) => studio.fail("Command palette", `Recent commands could not be read: ${error instanceof Error ? error.message : String(error)}`));
  }, [recents, studio]);

  useEffect(() => {
    if (problem) studio.fail("Profile", problem);
  }, [problem, studio]);

  /** Saves the layouts that changed since they were shown or last saved. */
  const saveNow = useCallback(async () => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
    for (const workspace of WORKSPACES) {
      const api = docks.current[workspace];
      const layout = shown.current[workspace];
      if (!api || !layout || !dirty.current[workspace]) continue;
      dirty.current[workspace] = false;
      await profiles.saveLayout(layout, api.toJSON());
    }
  }, [profiles]);

  /**
   * Sizes a dock to its window before a layout is built in it: the frame's minimum belongs to the layout it showed, and a default is built
   * for the room the window has (DESIGN.md, Layouts). The next layout change measures the new minimum.
   */
  const fitWindow = useCallback((workspace: WorkspaceName) => {
    const frame = frames.current[workspace];
    const api = docks.current[workspace];
    if (!frame || !api) return;
    frame.style.minWidth = "0";
    frame.style.minHeight = "0";
    api.layout(frame.clientWidth, frame.clientHeight);
  }, []);

  /**
   * Shows in a workspace's dock the active profile's layout for the current deck count (unless it shows it already, or `again`), or the
   * default with a hint when the saved one is unusable.
   */
  const show = useCallback((workspace: WorkspaceName, again = false) => {
    const api = docks.current[workspace];
    if (!api) return;
    const { decks } = profiles.state.get().settings;
    const next = layoutKey(workspace, decks);
    if (shown.current[workspace] === next && !again) return;
    loading.current = true;
    fitWindow(workspace);
    try {
      const saved = profiles.layout(next);
      if (!restoreLayout(api, saved, workspace, decks) && saved !== null) {
        studio.fail("Layout", `The saved ${workspace === "booth" ? "Booth" : "Studio"} layout for ${decks} decks could not be used. Showing the default.`);
      }
      shown.current[workspace] = next;
      dirty.current[workspace] = false;
    } finally {
      loading.current = false;
    }
  }, [fitWindow, profiles, studio]);

  const showAgain = useCallback(() => WORKSPACES.forEach((workspace) => show(workspace, true)), [show]);

  const setWorkspace = useCallback(async (workspace: WorkspaceName) => {
    if (profiles.state.get().settings.workspace === workspace) return;
    // Sheets open in Studio close on the switch (their jobs keep running); the palette and help list the old workspace's commands.
    setSheet(null);
    setPalette(false);
    setHelp(false);
    await saveNow();
    // The executor hears of it from the services (`startServices`), as of every workspace change.
    await profiles.update({ workspace });
  }, [profiles, saveNow]);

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

  // A deck count change lays out both docks; a workspace switch only shows the other, already built one.
  const shownWorkspace = useRef(settings.workspace);
  useEffect(() => {
    WORKSPACES.forEach((workspace) => show(workspace));
    // Only a workspace switch moves focus; a deck count change leaves it where the DJ put it.
    const root = frames.current[settings.workspace];
    if (shownWorkspace.current === settings.workspace || !root) return;
    shownWorkspace.current = settings.workspace;
    return focusAfterSwitch(settings.workspace, root);
  }, [key, settings.workspace, show]);

  const actions = useMemo<WorkspaceActions>(() => ({
    openPanel: (id) => {
      const api = active();
      if (!api) return;
      const { workspace, decks, boothLocked } = profiles.state.get().settings;
      const descriptor = panelById(id);
      if (descriptor?.sheet) {
        if (panelFits(descriptor, workspace, decks)) {
          // One overlay at a time: a sheet closes the palette and help, so Tab in the sheet never runs into a stale popover.
          setPalette(false);
          setHelp(false);
          setSheet((open) => ({ id, returnTo: open ? open.returnTo : document.activeElement as HTMLElement | null }));
        } else hints.say(`${descriptor.title} is not available in ${workspace === "booth" ? "Booth" : "Studio"}`);
        return;
      }
      if (workspace === "booth" && boothLocked && !api.getPanel(id)) {
        hints.say(`Unlock the Booth layout to add ${panelTitle(id)}`);
        return;
      }
      if (openPanel(api, id, workspace, decks)) focusBody(panelTitle(id));
      else hints.say(`${panelTitle(id)} is not available in ${workspace === "booth" ? "Booth" : "Studio"}`);
    },
    resetLayout: () => {
      const { workspace, decks } = profiles.state.get().settings;
      const api = docks.current[workspace];
      const layout = shown.current[workspace];
      if (!api || !layout) return;
      dirty.current[workspace] = false;
      void profiles.resetLayout(layout);
      loading.current = true;
      fitWindow(workspace);
      try {
        applyDefaultLayout(api, workspace, decks);
      } finally {
        loading.current = false;
      }
    },
    saveProfile: async (name) => {
      await saveNow();
      await profiles.saveAs(name);
    },
    switchProfile: async (name) => {
      await saveNow();
      await profiles.open(name);
      showAgain();
    },
    deleteProfile: async (name) => {
      await profiles.remove(name);
      await profiles.open(DEFAULT_PROFILE);
      showAgain();
    },
    setWorkspace: (workspace) => void setWorkspace(workspace),
    setDecks: (decks) => void setDecks(decks).catch((error: unknown) => hints.say(error instanceof Error ? error.message : String(error))),
    setBoothLocked: (boothLocked) => void profiles.update({ boothLocked }),
    setDim: (dim) => void profiles.update({ dim }),
  }), [active, fitWindow, hints, profiles, saveNow, setDecks, setWorkspace, showAgain]);

  const onReady = useMemo(() => Object.fromEntries(WORKSPACES.map((workspace) => [workspace, (event: DockviewReadyEvent) => {
    docks.current[workspace] = event.api;
    const listOpen = () => setOpenPanels((all) => ({ ...all, [workspace]: new Set(event.api.panels.map((panel) => panel.id)) }));
    event.api.onDidAddPanel(listOpen);
    event.api.onDidRemovePanel(listOpen);
    const measure = () => setMinimums((all) => {
      const width = Math.ceil(event.api.minimumWidth);
      const height = Math.ceil(event.api.minimumHeight);
      return all[workspace].width === width && all[workspace].height === height ? all : { ...all, [workspace]: { width, height } };
    });
    event.api.onDidLayoutChange(() => {
      measure();
      if (loading.current) return;
      dirty.current[workspace] = true;
      if (timer.current) clearTimeout(timer.current);
      timer.current = setTimeout(() => void saveNow(), AUTOSAVE_MS);
    });
    show(workspace);
  }])) as PerDock<(event: DockviewReadyEvent) => void>, [saveNow, show]);

  useEffect(() => () => { if (timer.current) clearTimeout(timer.current); }, []);

  /**
   * The dock's own panel narration ("Library opened") goes to the app's one polite region, and only for changes the DJ made: building a
   * layout (startup, a switch, a profile, Reset) says nothing. Dockview's own live regions stay silent.
   */
  const announce = useCallback(({ message }: AnnouncementEvent) => {
    if (!loading.current) studio.announce(message);
  }, [studio]);

  const bindings = useKeyBindings();
  useEffect(() => bindKeymap({
    commands, studio, bindings, say: hints.say,
    workspace: () => profiles.state.get().settings.workspace,
    decks: () => profiles.state.get().settings.decks,
  }), [bindings, commands, hints, profiles, studio]);

  useEffect(() => {
    const stops = [
      commands.provide("workspace", ({ workspace }) => void setWorkspace(workspace ?? (profiles.state.get().settings.workspace === "studio" ? "booth" : "studio"))),
      commands.provide("help_sheet", () => setHelp((open) => !open)),
      commands.provide("palette", () => setPalette((open) => !open)),
      commands.provide("quit", quit),
      commands.provide("panel_focus", ({ backwards }) => cyclePanels(backwards)),
      commands.provide("panel_open", ({ panel }) => actions.openPanel(panel)),
      // `view.editor` opens the editor first, then points it at the track (the editor's store outlives the panel).
      commands.provide("editor_open", ({ track, edit }) => {
        openTrack(editorStore(studio), studio.state.get().decks, track, edit);
        actions.openPanel("editor");
      }),
      commands.provide("panel_close", () => {
        if (sheet) closeSheet();
        else if (locked) hints.say("Unlock the Booth layout to close panels");
        else active()?.activePanel?.api.close();
      }),
      commands.provide("deck_layout", ({ count }) => setDecks(count)),
      commands.provide("booth_lock", ({ locked: next }) => void profiles.update({ boothLocked: next ?? !profiles.state.get().settings.boothLocked })),
      commands.provide("dim", ({ level }) => void profiles.update({ dim: level })),
      commands.provide("deck_focus", ({ deck }) => focusBody(`Deck ${DECK_LETTER[deck]}`, ".play-button")),
      commands.provide("settings", () => {
        if (sheet?.id === "settings") closeSheet();
        else actions.openPanel("settings");
      }),
      commands.provide("theme", ({ theme: name }) => theme.select(name)),
      commands.provide("fullscreen", () => {
        if (document.fullscreenElement) void document.exitFullscreen();
        else void document.documentElement.requestFullscreen();
      }),
    ];
    return () => stops.forEach((stop) => stop());
  }, [actions, active, closeSheet, commands, hints, locked, profiles, quit, setDecks, setWorkspace, sheet, theme]);

  /** Studio: a double-click on a tab fills the dock with that tab's group, and one on a tab of the full group puts the layout back. */
  const toggleMaximised = (target: Element) => {
    const api = docks.current.studio;
    // The double-click's first press made the tab's panel the active one.
    const panel = target.closest(".dv-tab") ? api?.activePanel : undefined;
    if (!api || !panel) return;
    if (api.hasMaximizedGroup()) api.exitMaximizedGroup();
    else api.maximizeGroup(panel);
  };

  const dim = settings.workspace === "booth" ? DIM[settings.dim] : 1;
  const shownPanels = openPanels[settings.workspace];
  const quitPrompt = useMemo(() => (quitAsk ? { onQuit: () => void windowControl.quit(), onCancel: () => setQuitAsk(false) } : null), [quitAsk, windowControl]);
  return (
    <HintProvider value={hints}>
      <WorkspaceContext.Provider value={actions}>
        <div className="workspace" data-workspace={settings.workspace} data-decks={settings.decks} data-locked={locked || undefined} style={{ "--studio-dim": dim } as CSSProperties}>
          <TopBar onHelp={() => setHelp((open) => !open)} quit={quitPrompt} openPanels={sheet ? new Set([...shownPanels, sheet.id]) : shownPanels} />
          {/* Next to its trigger in the tab order: Tab from the sheet goes on into the desk, never off the page. */}
          {help ? <HelpSheet onClose={closeHelp} workspace={settings.workspace} bindings={bindings} /> : null}
          <main className="app-main" inert={sheet !== null}>
            {WORKSPACES.map((workspace) => {
              const here = workspace === settings.workspace;
              const still = workspace === "booth" && settings.boothLocked;
              const minimum = minimums[workspace];
              return (
                <div
                  key={workspace} ref={(element) => { frames.current[workspace] = element; }} className={`dock-frame${still ? " is-locked" : ""}`}
                  data-dock={workspace} data-parked={here ? undefined : true} aria-hidden={here ? undefined : true}
                  style={{ minWidth: minimum.width, minHeight: minimum.height }}
                  onDoubleClick={workspace === "studio" ? (event) => toggleMaximised(event.target as Element) : undefined}
                >
                  <DockWorkspaceContext.Provider value={workspace}>
                    <DockShownContext.Provider value={here}>
                      <DockviewReact
                        className="studio-dock" components={COMPONENTS} onReady={onReady[workspace]} locked={still} disableDnd={still} announcer={announce}
                      />
                    </DockShownContext.Provider>
                  </DockWorkspaceContext.Provider>
                </div>
              );
            })}
          </main>
          <HintBar workspace={settings.workspace} decks={settings.decks} />
          {sheet ? <SheetHost id={sheet.id} returnTo={sheet.returnTo} onClose={closeSheet} /> : null}
          {palette ? <CommandPalette workspace={settings.workspace} recents={recents} bindings={bindings} onClose={closePalette} /> : null}
        </div>
      </WorkspaceContext.Provider>
    </HintProvider>
  );
}
