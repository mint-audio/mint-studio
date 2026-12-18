import type { ControlResponse } from "../bridge/control";
import { openExport } from "../panels/export/openExport";
import type { Services } from "../services";

/**
 * Commands whose choices only their panel can make well (a scope from the crate tree, a target on disk, a report afterwards): run by name
 * from the palette, they open that panel with the current selection filled in instead of asking for raw arguments.
 */
export const PANEL_COMMANDS: Readonly<Record<string, (services: Services) => Promise<ControlResponse>>> = {
  "export.club": (services) => openExport(services, "club"),
  "library.import_rekordbox": (services) => openExport(services, "rekordbox"),
  "library.export_rekordbox": (services) => openExport(services, "rekordbox"),
};
