import type { Workspace } from "../bridge/control";
import type { DeckCount } from "../state/decks";
import { Store } from "../state/store";
import { isValidName, type DocumentStore } from "../storage/documentStore";

export const DEFAULT_PROFILE = "Default";

export type LayoutKey = `${Workspace}-${DeckCount}`;
export const LAYOUT_KEYS: readonly LayoutKey[] = ["studio-2", "studio-4", "booth-2", "booth-4"];
export const layoutKey = (workspace: Workspace, decks: DeckCount): LayoutKey => `${workspace}-${decks}`;

export type DimLevel = 100 | 70 | 45;

/** What a profile remembers besides its layouts (DESIGN.md, Layouts and Booth rules). */
export interface ProfileSettings {
  readonly decks: DeckCount;
  readonly workspace: Workspace;
  /** The Booth dimmer, per profile. */
  readonly dim: DimLevel;
  /** Booth's layout lock (locked by default). */
  readonly boothLocked: boolean;
}

/** A profile document v2: `{v: 2, name, decks, workspace, layouts}`, plus the dimmer and Booth lock it remembers. */
export interface ProfileDocument {
  readonly v: 2;
  readonly name: string;
  readonly decks: DeckCount;
  readonly workspace: Workspace;
  readonly layouts: Readonly<Partial<Record<LayoutKey, unknown>>>;
  readonly dim?: DimLevel;
  readonly booth_locked?: boolean;
}

export interface ProfileState {
  readonly names: readonly string[];
  readonly active: string;
  readonly settings: ProfileSettings;
  /** Set when a saved profile or layout could not be read or written, so the UI says so rather than silently use the default. */
  readonly problem: string | null;
}

export const DEFAULT_SETTINGS: ProfileSettings = { decks: 2, workspace: "studio", dim: 100, boothLocked: true };

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === "object" && value !== null && !Array.isArray(value);
const message = (error: unknown) => (error instanceof Error ? error.message : String(error));

/** Renames panel ids throughout a saved dock layout (panel keys, view lists, active views). */
export function renamePanels(layout: unknown, names: Readonly<Record<string, string>>): unknown {
  if (Array.isArray(layout)) return layout.map((item) => renamePanels(item, names));
  if (isRecord(layout)) {
    return Object.fromEntries(Object.entries(layout).map(([key, value]) => [names[key] ?? key, renamePanels(value, names)]));
  }
  return typeof layout === "string" ? names[layout] ?? layout : layout;
}

/** Reads a stored profile, upgrading v1 (`{v: 1, name, layout}`: its layout becomes `studio-2`, `browser` → `library`, `arrangement` → `timeline`). */
export function readProfile(name: string, text: string): { readonly document: ProfileDocument; readonly migrated: boolean } {
  const raw: unknown = JSON.parse(text);
  if (!isRecord(raw)) throw new Error("not a Studio profile");
  if (raw.v === 1 && raw.layout !== undefined) {
    const layout = renamePanels(raw.layout, { browser: "library", arrangement: "timeline" });
    return { document: { v: 2, name, decks: 2, workspace: "studio", layouts: { "studio-2": layout } }, migrated: true };
  }
  if (raw.v !== 2 || (raw.decks !== 2 && raw.decks !== 4) || (raw.workspace !== "studio" && raw.workspace !== "booth") || !isRecord(raw.layouts)) {
    throw new Error("not a Studio profile");
  }
  const layouts = Object.fromEntries(LAYOUT_KEYS.filter((key) => raw.layouts && key in (raw.layouts as object)).map((key) => [key, (raw.layouts as Record<string, unknown>)[key]]));
  return {
    document: {
      v: 2, name, decks: raw.decks, workspace: raw.workspace, layouts,
      ...(raw.dim === 100 || raw.dim === 70 || raw.dim === 45 ? { dim: raw.dim } : {}),
      ...(typeof raw.booth_locked === "boolean" ? { booth_locked: raw.booth_locked } : {}),
    },
    migrated: false,
  };
}

const settingsOf = (document: ProfileDocument): ProfileSettings => ({
  decks: document.decks, workspace: document.workspace, dim: document.dim ?? DEFAULT_SETTINGS.dim, boothLocked: document.booth_locked ?? DEFAULT_SETTINGS.boothLocked,
});

/**
 * A profile is a named, shareable file: the deck count, the workspace shown, and a layout per workspace and deck count. Panels' content
 * is never stored: closing a panel does not touch the engine.
 */
export class ProfileController {
  readonly state = new Store<ProfileState>({ names: [], active: DEFAULT_PROFILE, settings: DEFAULT_SETTINGS, problem: null });
  private document: ProfileDocument = { v: 2, name: DEFAULT_PROFILE, decks: 2, workspace: "studio", layouts: {} };

  constructor(private readonly documents: DocumentStore) {}

  /** Reads the profile list and opens the profile active last time. */
  async init(): Promise<void> {
    let active = DEFAULT_PROFILE;
    try {
      const names = await this.documents.list("profiles");
      const saved = await this.documents.read("settings", "workspace");
      const remembered = saved === null ? null : (JSON.parse(saved) as { activeProfile?: unknown }).activeProfile;
      if (typeof remembered === "string" && isValidName(remembered)) active = remembered;
      this.state.update((state) => ({ ...state, names }));
    } catch (error) {
      this.state.update((state) => ({ ...state, problem: `Profiles could not be read: ${message(error)}` }));
    }
    await this.open(active);
  }

  /** Makes `name` the active profile, reading its document (a missing or unreadable one starts from the defaults and says why). */
  async open(name: string): Promise<void> {
    let problem: string | null = null;
    let document: ProfileDocument = { v: 2, name, decks: DEFAULT_SETTINGS.decks, workspace: DEFAULT_SETTINGS.workspace, layouts: {} };
    try {
      const text = await this.documents.read("profiles", name);
      if (text !== null) {
        const read = readProfile(name, text);
        document = read.document;
        if (read.migrated) await this.write(document);
      }
    } catch (error) {
      problem = `Profile "${name}" could not be read: ${message(error)}. Using the default layout.`;
    }
    this.document = document;
    this.state.update((state) => ({ ...state, active: name, settings: settingsOf(document), problem }));
    try {
      await this.documents.write("settings", "workspace", JSON.stringify({ v: 1, activeProfile: name }));
    } catch (error) {
      this.state.update((state) => ({ ...state, problem: `The active profile could not be remembered: ${message(error)}` }));
    }
  }

  /** The active profile's saved layout for a workspace and deck count, or null (then the default layout applies). */
  layout(key: LayoutKey): unknown | null {
    return this.document.layouts[key] ?? null;
  }

  async saveLayout(key: LayoutKey, layout: unknown): Promise<void> {
    await this.write({ ...this.document, layouts: { ...this.document.layouts, [key]: layout } });
  }

  /** Forgets a saved layout so the default applies again (Reset layout). */
  async resetLayout(key: LayoutKey): Promise<void> {
    const { [key]: _dropped, ...layouts } = this.document.layouts;
    await this.write({ ...this.document, layouts });
  }

  /** Changes the deck count, workspace, dimmer or Booth lock of the active profile. */
  async update(change: Partial<ProfileSettings>): Promise<void> {
    const next = { ...settingsOf(this.document), ...change };
    this.state.update((state) => ({ ...state, settings: next }));
    await this.write({ ...this.document, decks: next.decks, workspace: next.workspace, dim: next.dim, booth_locked: next.boothLocked });
  }

  /** Saves the active profile under a new name and makes it active. */
  async saveAs(name: string): Promise<void> {
    if (!isValidName(name)) throw new Error(`"${name}" is not a valid profile name. Use letters, digits, spaces, dots, dashes or underscores.`);
    await this.write({ ...this.document, name });
    await this.open(name);
  }

  async remove(name: string): Promise<void> {
    try {
      await this.documents.remove("profiles", name);
      this.state.update((state) => ({ ...state, names: state.names.filter((one) => one !== name), problem: null }));
    } catch (error) {
      this.state.update((state) => ({ ...state, problem: `Profile "${name}" could not be deleted: ${message(error)}` }));
    }
  }

  private async write(document: ProfileDocument): Promise<void> {
    if (document.name === this.document.name) this.document = document;
    try {
      await this.documents.write("profiles", document.name, JSON.stringify(document, null, 2));
      this.state.update((state) => ({ ...state, names: state.names.includes(document.name) ? state.names : [...state.names, document.name].sort() }));
    } catch (error) {
      this.state.update((state) => ({ ...state, problem: `Profile "${document.name}" could not be saved: ${message(error)}` }));
    }
  }
}
