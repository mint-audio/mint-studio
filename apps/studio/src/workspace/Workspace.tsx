import { DockviewReact, type AnnouncementEvent, type DockviewApi, type DockviewReadyEvent, type IDockviewPanelProps } from "dockview-react";
import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type FunctionComponent } from "react";
import type { Workspace as WorkspaceName } from "../bridge/control";
import { bindKeymap } from "../commands/keymap";
import { CommandFailure } from "../commands/types";
import { DECK_LETTER } from "../components/format";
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
import { HelpSheet } from "./HelpSheet";
import { applyDefaultLayout, DOCK_MINIMUM, openPanel, restoreLayout } from "./layout";
import { DEFAULT_PROFILE, layoutKey, type DimLevel, type LayoutKey } from "./profiles";
import { SheetHost } from "./SheetHost";
import { TopBar } from "./TopBar";
import { useProfileSettings } from "./useProfile";
import { WorkspaceContext, type WorkspaceActions } from "./WorkspaceContext";
import "./workspace.css";

const COMPONENTS = Object.fromEntries(PANELS.filter((panel) => !panel.sheet).map((panel) => [panel.id, panel.component])) as Record<string, FunctionComponent<IDockviewPanelProps>>;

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
function focusAfterSwitch(workspace: WorkspaceName): () => void {
  let frame = 0;
  let left = FOCUS_FRAMES;
  const shown = (element: Element) => (typeof element.checkVisibility === "function" ? element.checkVisibility() : true);
  const find = (): HTMLElement | null => {
    if (workspace === "studio") return document.querySelector<HTMLElement>("[data-panel-body] input[type=search], [data-panel-body] .search-input");
    const decks = [...document.querySelectorAll<HTMLElement>("[data-panel-body]")].filter((body) => /^Deck [A-D]$/.test(body.getAttribute("aria-label") ?? ""));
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
  const { profiles, studio, commands, control, theme, documents } = useServices();
  const settings = useProfileSettings();
  useFirstRunSetup();
  const problem = useStore(profiles.state, (state) => state.problem);
  const hints = useMemo(() => new ShellHints(), []);
  const recents = useMemo(() => new PaletteRecents(documents), [documents]);
  const windowControl = useMemo(() => appWindow ?? browserWindow(), [appWindow]);
  const [help, setHelp] = useState(false);
  const [palette, setPalette] = useState(false);
  const [quitAsk, setQuitAsk] = useState(false);
  /** The Studio sheet on screen, and the control that opened the first one (focus returns there). */
  const [sheet, setSheet] = useState<{ readonly id: string; readonly returnTo: HTMLElement | null } | null>(null);
  const closeSheet = useCallback(() => setSheet(null), []);
  const closeHelp = useCallback(() => setHelp(false), []);
  const closePalette = useCallback(() => setPalette(false), []);
  /** Panels in the dock now, for the Panels menu's check marks. */
  const [openPanels, setOpenPanels] = useState<ReadonlySet<string>>(new Set());
  const api = useRef<DockviewApi | null>(null);
  const frame = useRef<HTMLDivElement>(null);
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
    // The frame's minimum changes with the layout; size the dock to it now, not on its next resize event, so the layout's sizes fit.
    if (frame.current) api.current.layout(frame.current.clientWidth, frame.current.clientHeight);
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
    setSheet(null);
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

  const shownWorkspace = useRef(settings.workspace);
  useEffect(() => {
    if (!api.current || shown.current === key) return;
    show();
    // Only a workspace switch moves focus; a deck count change leaves it where the DJ put it.
    if (shownWorkspace.current === settings.workspace) return;
    shownWorkspace.current = settings.workspace;
    return focusAfterSwitch(settings.workspace);
  }, [key, settings.workspace, show]);

  const actions = useMemo<WorkspaceActions>(() => ({
    openPanel: (id) => {
      if (!api.current) return;
      const { workspace, decks, boothLocked } = profiles.state.get().settings;
      const descriptor = panelById(id);
      if (descriptor?.sheet) {
        if (panelFits(descriptor, workspace, decks)) setSheet((open) => ({ id, returnTo: open ? open.returnTo : document.activeElement as HTMLElement | null }));
        else hints.say(`${descriptor.title} is not available in ${workspace === "booth" ? "Booth" : "Studio"}`);
        return;
      }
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
      loading.current = true;
      try {
        applyDefaultLayout(api.current, workspace, decks);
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
    const listOpen = () => setOpenPanels(new Set(event.api.panels.map((panel) => panel.id)));
    event.api.onDidAddPanel(listOpen);
    event.api.onDidRemovePanel(listOpen);
    event.api.onDidLayoutChange(() => {
      if (loading.current) return;
      if (timer.current) clearTimeout(timer.current);
      timer.current = setTimeout(() => void saveNow(), AUTOSAVE_MS);
    });
    show();
    void control.setWorkspace(profiles.state.get().settings.workspace);
  }, [control, profiles, saveNow, show]);

  useEffect(() => () => { if (timer.current) clearTimeout(timer.current); }, []);

  /**
   * The dock's own panel narration ("Library opened") goes to the app's one polite region, and only for changes the DJ made: building a
   * layout (startup, a switch, a profile, Reset) says nothing. Dockview's own live regions stay silent.
   */
  const announce = useCallback(({ message }: AnnouncementEvent) => {
    if (!loading.current) studio.announce(message);
  }, [studio]);

  useEffect(() => bindKeymap({ commands, studio, workspace: () => profiles.state.get().settings.workspace }), [commands, profiles, studio]);

  useEffect(() => {
    const stops = [
      commands.provide("workspace", ({ workspace }) => void setWorkspace(workspace ?? (profiles.state.get().settings.workspace === "studio" ? "booth" : "studio"))),
      commands.provide("help_sheet", () => setHelp((open) => !open)),
      commands.provide("palette", () => setPalette((open) => !open)),
      commands.provide("quit", quit),
      commands.provide("panel_focus", ({ backwards }) => cyclePanels(backwards)),
      commands.provide("panel_open", ({ panel }) => actions.openPanel(panel)),
      commands.provide("panel_close", () => {
        if (sheet) closeSheet();
        else if (locked) hints.say("Unlock the Booth layout to close panels");
        else api.current?.activePanel?.api.close();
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
  }, [actions, closeSheet, commands, hints, locked, profiles, quit, setDecks, setWorkspace, sheet, theme]);

  const dim = settings.workspace === "booth" ? DIM[settings.dim] : 1;
  const quitPrompt = useMemo(() => (quitAsk ? { onQuit: () => void windowControl.quit(), onCancel: () => setQuitAsk(false) } : null), [quitAsk, windowControl]);
  return (
    <HintProvider value={hints}>
      <WorkspaceContext.Provider value={actions}>
        <div className="workspace" data-workspace={settings.workspace} data-decks={settings.decks} data-locked={locked || undefined} style={{ "--studio-dim": dim } as CSSProperties}>
          <TopBar onHelp={() => setHelp((open) => !open)} quit={quitPrompt} openPanels={sheet ? new Set([...openPanels, sheet.id]) : openPanels} />
          {/* Next to its trigger in the tab order: Tab from the sheet goes on into the desk, never off the page. */}
          {help ? <HelpSheet onClose={closeHelp} workspace={settings.workspace} /> : null}
          <main className={`app-main${locked ? " is-locked" : ""}`} inert={sheet !== null}>
            <div ref={frame} className="dock-frame" style={{ minWidth: DOCK_MINIMUM[key].width, minHeight: DOCK_MINIMUM[key].height }}>
              <DockviewReact className="studio-dock" components={COMPONENTS} onReady={onReady} locked={locked} disableDnd={locked} announcer={announce} />
            </div>
          </main>
          <HintBar workspace={settings.workspace} decks={settings.decks} />
          {sheet ? <SheetHost id={sheet.id} returnTo={sheet.returnTo} onClose={closeSheet} /> : null}
          {palette ? <CommandPalette workspace={settings.workspace} recents={recents} onClose={closePalette} /> : null}
        </div>
      </WorkspaceContext.Provider>
    </HintProvider>
  );
}
