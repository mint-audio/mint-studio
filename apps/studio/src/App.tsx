import { useMemo } from "react";
import { useStudio } from "./services";
import { browserWindow, tauriWindow } from "./shell/appWindow";
import { PerfOverlay, perfOverlayWanted } from "./shell/PerfOverlay";
import { isTauri } from "./storage/documentStore";
import { Workspace } from "./workspace/Workspace";

/**
 * The window: the workspace (top bar, dock, hint bar), the polite live region for load, split and failure announcements, and the dev
 * performance overlay when asked for.
 */
export function App() {
  const announcement = useStudio((state) => state.announcement);
  const appWindow = useMemo(() => (isTauri() ? tauriWindow() : browserWindow()), []);
  const perf = useMemo(() => perfOverlayWanted(window.location, window.localStorage), []);
  return (
    <div className="app">
      <Workspace appWindow={appWindow} />
      <div className="visually-hidden" role="status" aria-live="polite">{announcement}</div>
      {perf ? <PerfOverlay /> : null}
    </div>
  );
}
