import type { ControlResponse } from "../../bridge/control";
import type { Services } from "../../services";
import { exportForm, type ExportTab } from "./exportForm";
import { jobTracker } from "./jobs";

/**
 * Opens the Export sheet on a tab with the library's context filled in: the selected tracks, else the open crate, become the club
 * export's scope (the open crate also becomes the rekordbox export's). A choice behind a running job is left as it is.
 */
export function openExport(services: Services, tab: ExportTab): Promise<ControlResponse> {
  const { tracks, crate } = services.view.get().selection;
  const clubFree = !jobTracker(services, "club_export").busy;
  const rbFree = !jobTracker(services, "rekordbox_export").busy;
  exportForm(services).update((state) => ({
    ...state,
    tab,
    club: !clubFree ? state.club
      : tracks.length > 0 ? { ...state.club, scope: "tracks" }
      : crate ? { ...state.club, scope: "nodes", nodes: [crate] }
      : state.club,
    rbExport: rbFree && crate ? { ...state.rbExport, scope: "nodes", nodes: [crate] } : state.rbExport,
  }));
  return services.commands.run("view.panel.open", { panel: "export" });
}
