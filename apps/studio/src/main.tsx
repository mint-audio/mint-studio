import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "dockview-react/dist/styles/dockview.css";
import "@mint-studio/ui/src/studio.css";
import "./styles.css";
import { App } from "./App";
import { createBridges } from "./bridge";
import { ServicesProvider, type Services } from "./services";
import { Studio } from "./state/studio";
import { browserDocumentStore, isTauri, tauriDocumentStore } from "./storage/documentStore";
import { ThemeController } from "./theme/themeController";
import { ProfileController } from "./workspace/profiles";

async function boot(): Promise<void> {
  const { engine, host, mock } = createBridges();
  const documents = isTauri() ? tauriDocumentStore : browserDocumentStore(window.localStorage);
  const theme = new ThemeController(documents, document.documentElement, window.matchMedia("(prefers-reduced-motion: reduce)"));
  const profiles = new ProfileController(documents);
  const studio = new Studio({ engine, host });
  const services: Services = { studio, engine, host, documents, theme, profiles, mock };

  await Promise.all([theme.init(), profiles.init()]);
  studio.start();
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <ServicesProvider services={services}><App /></ServicesProvider>
    </StrictMode>,
  );
}

void boot();
