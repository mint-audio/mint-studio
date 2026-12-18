import { useMemo } from "react";
import { useStudio } from "./services";
import { browserWindow, tauriWindow } from "./shell/appWindow";
import { isTauri } from "./storage/documentStore";
import { Workspace } from "./workspace/Workspace";

/** The window: the workspace (top bar, dock, hint bar) and the polite live region for load, split and failure announcements. */
export function App() {
  const announcement = useStudio((state) => state.announcement);
  const appWindow = useMemo(() => (isTauri() ? tauriWindow() : browserWindow()), []);
  return (
    <div className="app">
      <Workspace appWindow={appWindow} />
      <div className="visually-hidden" role="status" aria-live="polite">{announcement}</div>
    </div>
  );
}
