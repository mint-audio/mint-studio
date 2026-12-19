import type { ExtensionPoint, FolderPermission, Lifecycle, SourceCapability } from "../../bridge/host";

export const LIFECYCLE_TEXT: Readonly<Record<Lifecycle, string>> = {
  installed: "Installed", enabled: "Enabled", starting: "Starting", ready: "Ready", degraded: "Degraded", failed: "Failed", disabled: "Disabled",
};

/** A shape per lifecycle, so the state never rests on colour alone. */
export const LIFECYCLE_ICON: Readonly<Record<Lifecycle, string>> = {
  installed: "○", enabled: "◌", starting: "◌", ready: "●", degraded: "◐", failed: "⚠", disabled: "○",
};

/** Off: the plugin is not running and can be enabled. */
export const OFF: readonly Lifecycle[] = ["disabled", "installed"];

/** Section titles, in the order the panel lists them. */
export const POINT_TITLE: Readonly<Record<ExtensionPoint, string>> = {
  source: "Song sources", effect: "Effects", theme: "Themes", mapping: "Controller mappings", panel: "Panels",
  analyzer: "Analysers", "stem-model": "Stem models", "export-target": "Export targets",
};
export const POINT_ORDER = Object.keys(POINT_TITLE) as ExtensionPoint[];

export const POINT_NOUN: Readonly<Record<ExtensionPoint, string>> = {
  source: "songs", effect: "effects", theme: "a theme", mapping: "controller mappings", panel: "a panel",
  analyzer: "analysis", "stem-model": "a stem model", "export-target": "an export target",
};

/**
 * Extension points the app does not consume yet, with what to do instead: a plugin that only provides these is shown as unusable here
 * rather than promising its feature once enabled. Themes: the host hands no theme file to the window yet (plugin-host contract).
 */
export const NOT_CONSUMED: Readonly<Partial<Record<ExtensionPoint, string>>> = {
  theme: "Studio does not use theme plugins yet, enabled or not. To use this theme, import its theme file (.json) in the Theme sheet.",
};

/** What each source capability lets the app do, in words (docs/plugin-api.md, Capabilities). */
export const CAPABILITY: Readonly<Record<SourceCapability, { readonly label: string; readonly detail: string }>> = {
  browse: { label: "Browse", detail: "Lists its folders and playlists in the library's source tree" },
  search: { label: "Search", detail: "Answers searches from the library" },
  metadata: { label: "Metadata", detail: "Gives titles, artists, tempo and key for its songs" },
  resolve: { label: "Plays songs", detail: "Hands its songs to the decks" },
  "likes.read": { label: "Likes", detail: "Shows the songs you liked" },
  index: { label: "Library index", detail: "Lets the library scan everything it holds and keep it current" },
  locate: { label: "Finds files", detail: "Links a file the app already knows (from a rekordbox import) to this source" },
};
export const CAPABILITY_ORDER = Object.keys(CAPABILITY) as SourceCapability[];

export const FOLDER_TEXT: Readonly<Record<FolderPermission, string>> = { "user-selected": "folders you share", "plugin-data": "its own data folder" };
