import type { ExportScope, Uid } from "../../bridge/library";
import type { Services } from "../../services";
import { Store } from "../../state/store";
import type { ScopeStats } from "./scopeStats";

export type ScopeChoice = "all" | "nodes" | "tracks";
export type ExportTab = "club" | "rekordbox" | "recordings";

export interface PathMapRow {
  readonly from: string;
  readonly to: string;
}

/** The sheet's choices, kept outside it so they survive closing the sheet or a trip to Booth (DESIGN.md, Switching). */
export interface ExportForm {
  readonly tab: ExportTab;
  readonly club: {
    readonly target: string | null; readonly scope: ScopeChoice; readonly nodes: readonly Uid[]; readonly profile: "cdj-safe" | "any";
    /** null follows the scope: on when it holds tracks with saved edits, until the DJ ticks or clears it. */
    readonly renderEdits: boolean | null; readonly skipUnsupported: boolean;
    /** The scope's counts when the last export started, for its report (crate entries that repeat a track). */
    readonly startedWith: ScopeStats | null;
  };
  readonly rbExport: { readonly path: string | null; readonly scope: Exclude<ScopeChoice, "tracks">; readonly nodes: readonly Uid[]; readonly tagsToComment: boolean };
  readonly rbImport: {
    readonly path: string | null; readonly onConflict: "merge" | "prefer_xml" | "keep_library"; readonly grids: "import" | "keep_analysis";
    readonly offsetMs: number; readonly pathMap: readonly PathMapRow[]; readonly intoFolder: Uid | null;
  };
}

const forms = new WeakMap<Services, Store<ExportForm>>();

export function exportForm(services: Services): Store<ExportForm> {
  let form = forms.get(services);
  if (!form) {
    form = new Store<ExportForm>({
      tab: "club",
      club: { target: null, scope: "all", nodes: [], profile: "cdj-safe", renderEdits: null, skipUnsupported: true, startedWith: null },
      rbExport: { path: null, scope: "all", nodes: [], tagsToComment: false },
      rbImport: { path: null, onConflict: "merge", grids: "import", offsetMs: 0, pathMap: [], intoFolder: null },
    });
    forms.set(services, form);
  }
  return form;
}

/** The library's scope for a choice; null when it selects nothing (the empty state). */
export function scopeOf(choice: ScopeChoice, nodes: readonly Uid[], tracks: readonly Uid[]): ExportScope | null {
  if (choice === "all") return "all";
  if (choice === "nodes") return nodes.length > 0 ? { nodes: [...nodes] } : null;
  return tracks.length > 0 ? { tracks: [...tracks] } : null;
}
