import type { AnalysisTarget } from "../../bridge/analysis";
import type { DeckId } from "../../bridge/engine";
import type { LibraryBridge, LibraryQuery, Rating, TrackColour, Uid } from "../../bridge/library";
import type { Asset, SetupBridge } from "../../bridge/setup";
import type { SuggestRequest } from "../../bridge/suggest";
import type { CommandContext, Handler } from "../types";

type Input<Method extends keyof LibraryBridge> = LibraryBridge[Method] extends (input: infer I, ...rest: never[]) => unknown ? I : never;

/** Library commands whose params are the library function's input verbatim. */
const pass = <Method extends keyof LibraryBridge>(method: Method): Handler => (params: Input<Method>, context: CommandContext) =>
  (context.library[method] as (input: Input<Method>) => unknown)(params);

const each = async (uids: readonly Uid[], change: (uid: Uid) => Promise<unknown>) => {
  for (const uid of uids) await change(uid);
  return { updated: uids.length };
};

let jobCounter = 0;
const jobId = (kind: string) => `ui-${kind}-${Date.now().toString(36)}-${(jobCounter += 1)}`;

/** Library, analysis, stems setup and suggestion commands: each one bridge call. */
export const LIBRARY_HANDLERS: Readonly<Record<string, Handler>> = {
  "clip.list": (_p: object, c: CommandContext) => c.library.clipsList(),
  "clip.import": pass("clipsImport"),
  "clip.update": pass("clipsUpdate"),
  "clip.delete": (p: { readonly uid: Uid }, c: CommandContext) => c.library.clipsDelete(p.uid),

  "library.search": (p: { readonly query: LibraryQuery }, c: CommandContext) => c.library.tracksQuery(p.query),
  "library.suggest": (p: SuggestRequest, c: CommandContext) => {
    const track = p.track ?? (p.deck === undefined ? undefined : c.studio.state.get().decks[p.deck as DeckId].trackUid ?? undefined);
    return c.suggest.suggest({ ...p, ...(track ? { track } : {}) });
  },
  "library.scan": pass("scanStart"),
  "library.import_rekordbox": pass("rekordboxImport"),
  "library.export_rekordbox": pass("rekordboxExport"),
  "library.tags": (_p: object, c: CommandContext) => c.library.tagsCatalog(),
  "library.tag.category.create": pass("tagsCreateCategory"),
  "library.tag.create": pass("tagsCreate"),
  "library.tag.update": pass("tagsUpdate"),
  "library.tag.delete": (p: { readonly uid: Uid }, c: CommandContext) => c.library.tagsDelete(p.uid),
  "library.history": pass("historySessions"),
  "library.history.show": (p: { readonly uid: Uid }, c: CommandContext) => c.library.historyGet(p.uid),
  "library.history.end": (_p: object, c: CommandContext) => c.library.historyEndSession(),
  "library.history.rename": pass("historyRename"),
  "library.history.delete": (p: { readonly uid: Uid }, c: CommandContext) => c.library.historyDelete(p.uid),

  "crate.list": (_p: object, c: CommandContext) => c.library.cratesTree(),
  "crate.show": (p: { readonly crate: Uid; readonly limit: number; readonly cursor?: string }, c: CommandContext) =>
    c.library.tracksQuery({ scope: { crate: p.crate }, limit: p.limit, ...(p.cursor ? { cursor: p.cursor } : {}) }),
  "crate.create": (p: { readonly name: string; readonly kind: "crate" | "folder"; readonly parent?: Uid | null; readonly position?: number }, c: CommandContext) =>
    c.library.cratesCreate({ name: p.name, kind: p.kind, parent: p.parent ?? null, ...(p.position === undefined ? {} : { position: p.position }) }),
  "crate.create_smart": (p: { readonly name: string; readonly parent?: Uid | null; readonly smart: NonNullable<Input<"cratesCreate">["smart"]> }, c: CommandContext) =>
    c.library.cratesCreate({ name: p.name, kind: "smart", parent: p.parent ?? null, smart: p.smart }),
  "crate.rename": pass("cratesUpdate"),
  "crate.move": pass("cratesUpdate"),
  "crate.rules": pass("cratesUpdate"),
  "crate.delete": (p: { readonly uid: Uid }, c: CommandContext) => c.library.cratesDelete(p.uid),
  "crate.add": pass("cratesAdd"),
  "crate.remove": pass("cratesRemove"),
  "crate.reorder": pass("cratesReorder"),

  "track.show": (p: { readonly uids: readonly Uid[] }, c: CommandContext) => c.library.tracksGet(p.uids),
  "track.rate": (p: { readonly uids: readonly Uid[]; readonly rating: Rating }, c: CommandContext) =>
    each(p.uids, (uid) => c.library.tracksUpdate({ uid, rating: p.rating })),
  "track.colour": (p: { readonly uids: readonly Uid[]; readonly colour: TrackColour | null }, c: CommandContext) =>
    each(p.uids, (uid) => c.library.tracksUpdate({ uid, colour: p.colour })),
  "track.comment": pass("tracksUpdate"),
  "track.tag": (p: { readonly uids: readonly Uid[]; readonly add?: readonly Uid[]; readonly remove?: readonly Uid[] }, c: CommandContext) =>
    c.library.tracksTag({ uids: p.uids, add: p.add ?? [], remove: p.remove ?? [] }),
  "track.override": pass("tracksUpdate"),
  "track.remove": (p: { readonly uids: readonly Uid[] }, c: CommandContext) => c.library.tracksRemove(p.uids),
  "track.cues": (p: { readonly track: Uid }, c: CommandContext) => c.library.cuesGet(p.track),
  "track.cues.put": (p: { readonly cues: Input<"cuesPut"> }, c: CommandContext) => c.library.cuesPut(p.cues),
  "track.grid": (p: { readonly track: Uid }, c: CommandContext) => c.library.gridGet(p.track),
  "track.grid.put": (p: { readonly grid: Input<"gridPut"> }, c: CommandContext) => c.library.gridPut(p.grid),
  "track.grid.lock": async (p: { readonly track: Uid; readonly locked: boolean }, c: CommandContext) => {
    const deck = Object.values(c.studio.state.get().decks).find((slot) => slot.trackUid === p.track && slot.grid);
    const grid = deck?.grid;
    return c.library.gridLock({ track: p.track, locked: p.locked, ...(grid ? { beat_grid: { ...grid, beats_per_bar: grid.beats_per_bar ?? 4 } } : {}) });
  },
  "track.grid.clear": (p: { readonly track: Uid }, c: CommandContext) => c.library.gridClear(p.track),
  "track.edits": (p: { readonly track: Uid }, c: CommandContext) => c.library.editsList(p.track),
  "track.edit.put": (p: { readonly edit: Input<"editsPut"> }, c: CommandContext) => c.library.editsPut(p.edit),
  "track.edit.delete": (p: { readonly uid: Uid }, c: CommandContext) => c.library.editsDelete(p.uid),

  "analysis.run": (p: AnalysisTarget & { readonly force?: boolean }, c: CommandContext) => c.analysis.batch(p, p.force ? { force: true } : {}),
  "analysis.show": async (p: { readonly track: Uid; readonly effective?: boolean }, c: CommandContext) => {
    const { tracks } = await c.library.tracksGet([p.track]);
    const hash = tracks[0]?.content_hash;
    return hash ? c.analysis.result(hash, p.effective ? { effective: true } : {}) : null;
  },

  "stems.status": (_p: object, c: CommandContext) => c.setup.status(),
  "stems.setup.plan": (p: Parameters<SetupBridge["plan"]>[0], c: CommandContext) => c.setup.plan({ ...p, analysis: p.analysis ?? false }),
  "stems.setup.consent": (p: { readonly asset: Asset; readonly spdx: string }, c: CommandContext) => c.setup.recordConsent(p.asset, p.spdx),
  "stems.setup.install": async (p: { readonly model_id?: string; readonly analysis?: boolean }, c: CommandContext) => {
    const plan = await c.setup.plan({ ...(p.model_id ? { model_id: p.model_id } : {}), analysis: p.analysis ?? false });
    const jobs = [];
    for (const step of plan.steps) {
      if (step.state !== "ready") continue;
      const job = jobId("install");
      await c.setup.install(job, step.asset, { acceptUnverifiedLicense: false });
      jobs.push({ job, asset: step.asset });
    }
    return { jobs, waiting: plan.steps.filter((step) => step.state !== "ready").map((step) => ({ asset: step.asset, state: step.state })) };
  },
  "stems.setup.import": async (p: { readonly asset: Asset; readonly path: string }, c: CommandContext) => {
    const job = jobId("import");
    await c.setup.importFile(job, p.asset, p.path);
    return { job };
  },
  "stems.benchmark": async (p: { readonly model_id?: string }, c: CommandContext) => {
    const modelId = p.model_id ?? (await c.setup.plan({ analysis: false })).model_id;
    return c.setup.firstRun(modelId);
  },

  "set.list": (_p: object, c: CommandContext) => c.library.setsList(),
  "set.show": (p: { readonly uid: Uid }, c: CommandContext) => c.library.setsGet(p.uid),
  "set.put": (p: { readonly set: Input<"setsPut"> }, c: CommandContext) => c.library.setsPut(p.set),
  "set.delete": (p: { readonly uid: Uid }, c: CommandContext) => c.library.setsDelete(p.uid),
  "set.stop": (_p: object, c: CommandContext) => c.suggest.stopPreview(),
  "export.club": pass("clubExport"),
};
