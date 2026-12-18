import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "dockview-react/dist/styles/dockview.css";
import "@mint-studio/ui/src/studio.css";
import "./styles.css";
import { App } from "./App";
import { createBridges } from "./bridge/create";
import { ServicesProvider } from "./services";
import { createServices } from "./services.factory";
import { browserDocumentStore, isTauri, tauriDocumentStore } from "./storage/documentStore";
import { ThemeController } from "./theme/themeController";
import { ProfileController } from "./workspace/profiles";

async function boot(): Promise<void> {
  const bridges = await createBridges();
  const documents = isTauri() ? tauriDocumentStore : browserDocumentStore(window.localStorage);
  const theme = new ThemeController(documents, document.documentElement, window.matchMedia("(prefers-reduced-motion: reduce)"));
  const profiles = new ProfileController(documents);
  const services = createServices({ bridges, documents, theme, profiles });

  await Promise.all([theme.init(), profiles.init()]);
  services.studio.start();
  services.commands.start();
  // The kit gallery for visual review (`/?gallery`), only in the browser build on the mock bridges.
  const Root = !isTauri() && new URLSearchParams(window.location.search).has("gallery") ? (await import("./dev/Gallery")).Gallery : App;
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <ServicesProvider services={services}><Root /></ServicesProvider>
    </StrictMode>,
  );
}

void boot();
