import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { MockEngine } from "../bridge/mockEngine";
import { MockHost } from "../bridge/mockHost";
import { ServicesProvider, type Services } from "../services";
import { Studio } from "../state/studio";
import { browserDocumentStore } from "../storage/documentStore";
import { ThemeController } from "../theme/themeController";
import { ProfileController } from "./profiles";
import { Workspace } from "./Workspace";

describe("Workspace", () => {
  it("lays out the default panels", async () => {
    const engine = new MockEngine();
    const host = new MockHost();
    const data = new Map<string, string>();
    const documents = browserDocumentStore({ getItem: (k) => data.get(k) ?? null, setItem: (k, v) => void data.set(k, v), removeItem: (k) => void data.delete(k), key: (at) => [...data.keys()][at] ?? null, get length() { return data.size; } });
    const services: Services = {
      studio: new Studio({ engine, host }), engine, host, documents, mock: null,
      theme: new ThemeController(documents, document.documentElement, { matches: false, addEventListener: () => undefined, removeEventListener: () => undefined }),
      profiles: new ProfileController(documents),
    };
    render(<ServicesProvider services={services}><Workspace /></ServicesProvider>);
    expect((await screen.findAllByRole("region", { name: "Mixer" })).length).toBeGreaterThan(0);
    expect(screen.getAllByRole("region", { name: "Deck A" }).length).toBeGreaterThan(0);
    expect(screen.getAllByRole("region", { name: "Browser" }).length).toBeGreaterThan(0);
    engine.dispose();
  });
});
