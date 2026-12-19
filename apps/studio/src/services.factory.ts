import type { Bridges, MockBridges } from "./bridge";
import { Commands } from "./commands/executor";
import { DECK_LETTER } from "./components/format";
import { frames } from "./frame/scheduler";
import { recordingsLog } from "./panels/export/recordingsLog";
import { autoGainDb, preferencesFor, type Preferences, type PreferencesController } from "./panels/settings/preferences";
import type { Services } from "./services";
import { anythingPlaying } from "./shell/audible";
import { BatchedAnalysis } from "./state/analysisBatches";
import { Studio } from "./state/studio";
import { createViewStore } from "./state/view";
import type { DocumentStore } from "./storage/documentStore";
import type { ThemeController } from "./theme/themeController";
import type { ProfileController } from "./workspace/profiles";

export interface ServiceParts {
  readonly bridges: Bridges & { readonly mock: MockBridges | null };
  readonly documents: DocumentStore;
  readonly theme: ThemeController;
  readonly profiles: ProfileController;
  /** Milliseconds, for extrapolating playheads (tests drive it). */
  readonly clock?: () => number;
}

/** The active profile's preferences once they are read (the defaults stand in only until then). */
function loadedPreferences(controller: PreferencesController): Promise<Preferences> {
  return new Promise((resolve) => {
    const check = () => {
      const { loaded, preferences } = controller.state.get();
      if (!loaded) return;
      stop();
      resolve(preferences);
    };
    const stop = controller.state.subscribe(check);
    check();
  });
}

/** Wires the stores and the command executor onto the bridges. Nothing starts until `startServices`. */
export function createServices({ bridges, documents, theme, profiles, clock }: ServiceParts): Services {
  const view = createViewStore();
  // The trim a deck loads with follows the profile's auto-gain preference (Settings, Play): off loads untrimmed.
  const autoGain = ({ integrated_lufs, true_peak_db }: { readonly integrated_lufs: number | null; readonly true_peak_db: number }) => {
    const { on, targetLufs } = preferencesFor({ documents, profiles }).state.get().preferences.autoGain;
    return on ? autoGainDb(integrated_lufs, true_peak_db, targetLufs) : null;
  };
  // Decks start with the profile's quantize preference, and the pad grid with its launch quantize (Settings, Play).
  const quantize = () => loadedPreferences(preferencesFor({ documents, profiles })).then((preferences) => preferences.quantize);
  const analysis = new BatchedAnalysis(bridges.analysis);
  const studio = new Studio({ engine: bridges.engine, host: bridges.host, library: bridges.library, analysis, autoGain, quantize, ...(clock ? { clock } : {}) });
  const commands = new Commands({
    studio, host: bridges.host, library: bridges.library, analysis, setup: bridges.setup, suggest: bridges.suggest, control: bridges.control, view,
    workspace: () => profiles.state.get().settings.workspace,
  });
  return { ...bridges, analysis, studio, commands, view, documents, theme, profiles };
}

/**
 * Starts the window's services once the profile is read: the engine connection, the command executor, the recordings log, the
 * workspace the executor applies Booth rules by (sent on every change), and controller bindings that wait for UI state. Returns the stop.
 */
export function startServices(services: Services): () => void {
  const { studio, commands, control, profiles, host } = services;
  studio.start();
  commands.start();
  recordingsLog(services);
  preferencesFor(services);
  let shown: string | null = null;
  const follow = () => {
    const { workspace } = profiles.state.get().settings;
    if (workspace === shown) return;
    shown = workspace;
    control.setWorkspace(workspace).catch((error: unknown) => studio.fail("Command executor", `The ${workspace === "booth" ? "Booth" : "Studio"} workspace was not applied to remote control. ${error instanceof Error ? error.message : String(error)}`));
  };
  follow();
  const stopWorkspace = profiles.state.subscribe(follow);
  // The frame loop runs while something moves on its own and briefly after every change, and stops in an idle window.
  frames.keepRunningWhile(() => {
    const state = studio.state.get();
    const clock = state.clock;
    const counting = clock !== null && (clock.source === "internal" || clock.masterDeck !== null || profiles.state.get().settings.workspace === "booth");
    return anythingPlaying(state) || counting || state.recording?.state === "recording";
  });
  const wake = () => frames.wake();
  const stopWaking = [studio.state.subscribe(wake), services.view.subscribe(wake), profiles.state.subscribe(wake)];
  const inputs = ["pointerdown", "pointermove", "wheel", "keydown", "resize", "focus"] as const;
  for (const type of inputs) window.addEventListener(type, wake, { passive: true, capture: true });
  const stopNotices = host.hardware.onNotice((notice) => {
    if (notice.type !== "command" || !notice.needsBinding || !notice.command) return;
    const from = notice.mapping ?? "The controller";
    const params = commands.bind(notice.params ?? {});
    if (!params) {
      studio.fail(from, `${notice.command} needs a focused deck or a selected track first.`);
      return;
    }
    void commands.run(notice.command, params).then((response) => {
      if (!response.ok) studio.fail(from, `${notice.command} on ${params.deck === undefined ? "the app" : `deck ${DECK_LETTER[Number(params.deck)]}`}: ${response.error.message}`);
    });
  });
  return () => {
    for (const type of inputs) window.removeEventListener(type, wake, { capture: true });
    stopWaking.forEach((stop) => stop());
    frames.keepRunningWhile(() => false);
    stopNotices();
    stopWorkspace();
    commands.stop();
    studio.stop();
  };
}
