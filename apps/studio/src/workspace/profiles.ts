import { Store } from "../state/store";
import { isValidName, type DocumentStore } from "../storage/documentStore";

export const DEFAULT_PROFILE = "Default";

export interface ProfileState {
  readonly names: readonly string[];
  readonly active: string;
  /** Set when the saved layout could not be read or written, so the UI can say so rather than silently use the default. */
  readonly problem: string | null;
}

interface ProfileDocument {
  readonly v: 1;
  readonly name: string;
  readonly layout: unknown;
}

/** A profile is a named, shareable layout file. Panels' content is never stored: closing a panel does not touch the engine. */
export class ProfileController {
  readonly state = new Store<ProfileState>({ names: [], active: DEFAULT_PROFILE, problem: null });

  constructor(private readonly documents: DocumentStore) {}

  async init(): Promise<void> {
    try {
      const names = await this.documents.list("profiles");
      const saved = await this.documents.read("settings", "workspace");
      const active = saved === null ? DEFAULT_PROFILE : (JSON.parse(saved) as { activeProfile?: unknown }).activeProfile;
      this.state.set({ names, active: typeof active === "string" && isValidName(active) ? active : DEFAULT_PROFILE, problem: null });
    } catch (error) {
      this.state.update((state) => ({ ...state, problem: `Profiles could not be read: ${message(error)}` }));
    }
  }

  /** The saved layout of a profile, or null when there is none or it cannot be read (then `problem` says why). */
  async load(name: string): Promise<unknown | null> {
    try {
      const text = await this.documents.read("profiles", name);
      if (text === null) return null;
      const document = JSON.parse(text) as Partial<ProfileDocument>;
      if (document.v !== 1 || document.layout === undefined) throw new Error("not a Studio profile");
      this.state.update((state) => ({ ...state, problem: null }));
      return document.layout;
    } catch (error) {
      this.state.update((state) => ({ ...state, problem: `Profile "${name}" could not be read: ${message(error)}. Using the default layout.` }));
      return null;
    }
  }

  async save(name: string, layout: unknown): Promise<void> {
    if (!isValidName(name)) throw new Error(`"${name}" is not a valid profile name. Use letters, digits, spaces, dots, dashes or underscores.`);
    const document: ProfileDocument = { v: 1, name, layout };
    try {
      await this.documents.write("profiles", name, JSON.stringify(document, null, 2));
      this.state.update((state) => ({ ...state, names: state.names.includes(name) ? state.names : [...state.names, name].sort(), problem: null }));
    } catch (error) {
      this.state.update((state) => ({ ...state, problem: `Profile "${name}" could not be saved: ${message(error)}` }));
    }
  }

  async activate(name: string): Promise<void> {
    this.state.update((state) => ({ ...state, active: name }));
    try {
      await this.documents.write("settings", "workspace", JSON.stringify({ v: 1, activeProfile: name }));
    } catch (error) {
      this.state.update((state) => ({ ...state, problem: `The active profile could not be remembered: ${message(error)}` }));
    }
  }

  async remove(name: string): Promise<void> {
    try {
      await this.documents.remove("profiles", name);
      this.state.update((state) => ({ ...state, names: state.names.filter((one) => one !== name), problem: null }));
    } catch (error) {
      this.state.update((state) => ({ ...state, problem: `Profile "${name}" could not be deleted: ${message(error)}` }));
    }
  }
}

const message = (error: unknown) => (error instanceof Error ? error.message : String(error));
