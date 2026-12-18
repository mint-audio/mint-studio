import { getCurrentWindow } from "@tauri-apps/api/window";

/**
 * The window the app lives in: quitting, and the close button (DESIGN.md, Booth rules: Quit). `onCloseRequested`'s handler answers
 * whether the window may close now; when it answers false the close is held back and the shell asks for a hold instead.
 */
export interface AppWindow {
  quit(): Promise<void>;
  onCloseRequested(mayClose: () => boolean): () => void;
}

/** The Tauri window: a close the handler refuses is prevented; quitting destroys the window, which ends the app. */
export function tauriWindow(): AppWindow {
  const current = getCurrentWindow();
  return {
    quit: () => current.destroy(),
    onCloseRequested(mayClose) {
      let off: (() => void) | null = null;
      let cancelled = false;
      void current.onCloseRequested((event) => { if (!mayClose()) event.preventDefault(); }).then((stop) => {
        if (cancelled) stop();
        else off = stop;
      });
      return () => {
        cancelled = true;
        off?.();
      };
    },
  };
}

/** The browser preview: closing the tab while music plays asks the browser to confirm; quitting closes the tab where the browser allows. */
export function browserWindow(target: Window = window): AppWindow {
  return {
    quit: async () => target.close(),
    onCloseRequested(mayClose) {
      const onBeforeUnload = (event: BeforeUnloadEvent) => { if (!mayClose()) event.preventDefault(); };
      target.addEventListener("beforeunload", onBeforeUnload);
      return () => target.removeEventListener("beforeunload", onBeforeUnload);
    },
  };
}
