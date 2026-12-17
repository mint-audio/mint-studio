import { BUILTIN_THEMES, MINT_THEME, applyCssVars, contrastWarnings, isLightTheme, loadTheme, themeToCssVars, type ContrastWarning, type Theme } from "@mint-studio/theme";
import type { DocumentStore } from "../storage/documentStore";
import { Store } from "../state/store";

export type MotionSetting = "system" | "reduce" | "full";

export interface ThemeEntry {
  readonly theme: Theme;
  readonly builtin: boolean;
}

export interface ThemeState {
  readonly entries: readonly ThemeEntry[];
  readonly active: string;
  readonly motion: MotionSetting;
  readonly reducedMotion: boolean;
  /** Lenient-loading fallbacks and the fallback to Mint, shown in Settings. */
  readonly notes: readonly string[];
  readonly warnings: readonly ContrastWarning[];
}

interface ThemeSettings {
  readonly theme: string;
  readonly motion: MotionSetting;
}

const SETTINGS = "settings";
const MOTION: readonly MotionSetting[] = ["system", "reduce", "full"];
const fileName = (name: string) => name.replace(/[^A-Za-z0-9 ._-]/g, "-").replace(/^[^A-Za-z0-9]+/, "").replace(/[ .]+$/, "").slice(0, 64) || "theme";

export class ThemeController {
  readonly state: Store<ThemeState>;
  private readonly style: HTMLStyleElement;

  constructor(
    private readonly documents: DocumentStore,
    private readonly root: HTMLElement,
    private readonly media: Pick<MediaQueryList, "matches" | "addEventListener" | "removeEventListener">,
  ) {
    this.state = new Store<ThemeState>({
      entries: BUILTIN_THEMES.map((theme) => ({ theme, builtin: true })),
      active: MINT_THEME.name, motion: "system", reducedMotion: media.matches, notes: [], warnings: [],
    });
    this.style = root.ownerDocument.createElement("style");
    this.style.id = "studio-theme-css";
    root.ownerDocument.head.append(this.style);
    this.media.addEventListener("change", this.onMedia);
    this.apply();
  }

  dispose(): void {
    this.media.removeEventListener("change", this.onMedia);
    this.style.remove();
  }

  /** Reads settings and installed themes. A theme that cannot be loaded leaves Mint in place and says so. */
  async init(): Promise<void> {
    const notes: string[] = [];
    const installed: ThemeEntry[] = [];
    try {
      for (const name of await this.documents.list("themes")) {
        const text = await this.documents.read("themes", name);
        const result = text === null ? null : loadTheme(text, { trusted: true });
        if (result?.ok) installed.push({ theme: result.theme, builtin: false });
        else notes.push(`Installed theme "${name}" could not be loaded${result ? `: ${result.reason}` : "."}`);
      }
    } catch (error) {
      notes.push(`Installed themes could not be read: ${error instanceof Error ? error.message : String(error)}`);
    }
    const settings = await this.readSettings(notes);
    const entries = [...this.state.get().entries.filter((entry) => entry.builtin), ...installed];
    const active = entries.some((entry) => entry.theme.name === settings.theme) ? settings.theme : MINT_THEME.name;
    if (active !== settings.theme) notes.push(`Theme "${settings.theme}" is not installed. Using Mint.`);
    this.state.update((state) => ({ ...state, entries, active, motion: settings.motion, notes }));
    this.apply();
  }

  select(name: string): void {
    if (!this.state.get().entries.some((entry) => entry.theme.name === name)) return;
    this.state.update((state) => ({ ...state, active: name, notes: [] }));
    this.apply();
    void this.persist();
  }

  setMotion(motion: MotionSetting): void {
    this.state.update((state) => ({ ...state, motion }));
    this.apply();
    void this.persist();
  }

  /** Installs a theme document from the user: loaded leniently, kept as given, switched to on success. Returns the problem when it was rejected. */
  async install(text: string): Promise<string | null> {
    const result = loadTheme(text, { trusted: true });
    if (!result.ok) return result.reason;
    const { theme } = result;
    if (this.state.get().entries.some((entry) => entry.theme.name === theme.name)) return `A theme named "${theme.name}" already exists.`;
    await this.documents.write("themes", fileName(theme.name), text);
    this.state.update((state) => ({ ...state, entries: [...state.entries, { theme, builtin: false }], active: theme.name, notes: result.notes }));
    this.apply();
    void this.persist();
    return null;
  }

  async uninstall(name: string): Promise<void> {
    const entry = this.state.get().entries.find((one) => one.theme.name === name);
    if (!entry || entry.builtin) return;
    await this.documents.remove("themes", fileName(name));
    this.state.update((state) => ({ ...state, entries: state.entries.filter((one) => one !== entry), active: state.active === name ? MINT_THEME.name : state.active }));
    this.apply();
    void this.persist();
  }

  get active(): Theme {
    const { entries, active } = this.state.get();
    return entries.find((entry) => entry.theme.name === active)?.theme ?? MINT_THEME;
  }

  private readonly onMedia = (): void => {
    this.apply();
  };

  private apply(): void {
    const { motion } = this.state.get();
    const reducedMotion = motion === "reduce" || (motion === "system" && this.media.matches);
    const theme = this.active;
    applyCssVars(this.root, themeToCssVars(theme, { reducedMotion }));
    this.root.dataset.reducedMotion = String(reducedMotion);
    this.root.style.colorScheme = isLightTheme(theme) ? "light" : "dark";
    this.style.textContent = theme.css;
    this.state.update((state) => ({ ...state, reducedMotion, warnings: contrastWarnings(theme) }));
  }

  private async readSettings(notes: string[]): Promise<ThemeSettings> {
    const fallback: ThemeSettings = { theme: MINT_THEME.name, motion: "system" };
    try {
      const text = await this.documents.read(SETTINGS, "studio");
      if (text === null) return fallback;
      const parsed: unknown = JSON.parse(text);
      const record = typeof parsed === "object" && parsed !== null ? (parsed as Record<string, unknown>) : {};
      return {
        theme: typeof record.theme === "string" ? record.theme : fallback.theme,
        motion: MOTION.includes(record.motion as MotionSetting) ? (record.motion as MotionSetting) : fallback.motion,
      };
    } catch (error) {
      notes.push(`Settings could not be read: ${error instanceof Error ? error.message : String(error)}`);
      return fallback;
    }
  }

  private async persist(): Promise<void> {
    const { active, motion } = this.state.get();
    try {
      await this.documents.write(SETTINGS, "studio", JSON.stringify({ v: 1, theme: active, motion }, null, 2));
    } catch (error) {
      this.state.update((state) => ({ ...state, notes: [...state.notes, `Settings could not be saved: ${error instanceof Error ? error.message : String(error)}`] }));
    }
  }
}
