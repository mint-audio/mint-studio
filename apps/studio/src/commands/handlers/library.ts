import type { AnalysisTarget } from "../../bridge/analysis";
import type { DeckId } from "../../bridge/engine";
import { primaryLocation, type LibraryBridge, type LibraryQuery, type LibraryTrack, type Rating, type TrackColour, type Uid } from "../../bridge/library";
import { SetupError, type Asset, type ProvisionEvent, type SetupBridge } from "../../bridge/setup";
import type { SuggestRequest } from "../../bridge/suggest";
import { CommandFailure, type CommandContext, type Handler } from "../types";

type Input<Method extends keyof LibraryBridge> = LibraryBridge[Method] extends (input: infer I, ...rest: never[]) => unknown ? I : never;

/** Library commands whose params are the library function's input verbatim. */
const pass = <Method extends keyof LibraryBridge>(method: Method): Handler => (params: Input<Method>, context: CommandContext) =>
  (context.library[method] as (input: Input<Method>) => unknown)(params);

const each = async (uids: readonly Uid[], change: (uid: Uid) => Promise<unknown>) => {
  for (const uid of uids) await change(uid);
  return { updated: uids.length };
};

/** The tracks a job names: `tracks`, or a `crate`'s. */
async function listed(context: CommandContext, p: { readonly tracks?: readonly Uid[]; readonly crate?: Uid }): Promise<LibraryTrack[]> {
  if (p.tracks) return [...(await context.library.tracksGet(p.tracks)).tracks];
  const out: LibraryTrack[] = [];
  let cursor: string | undefined;
  do {
    const page = await context.library.tracksQuery({ scope: { crate: p.crate! }, limit: 500, ...(cursor ? { cursor } : {}) });
    out.push(...page.tracks);
    cursor = page.next ?? undefined;
  } while (cursor);
  return out;
}

/**
 * `library.scan`: one source's scan, answered at once with the library's job (`library.job` events follow it); without `plugin_id`,
 * every running source that keeps an index, answered as `{scans: [{plugin_id, job}]}`.
 */
async function scan(p: { readonly plugin_id?: string; readonly full?: boolean }, context: CommandContext): Promise<unknown> {
  const full = p.full ? { full: true } : {};
  if (p.plugin_id) return context.library.scanStart({ plugin_id: p.plugin_id, ...full });
  const sources = (await context.host.listPlugins()).filter((plugin) => plugin.capabilities?.includes("index") && (plugin.lifecycle === "ready" || plugin.lifecycle === "degraded"));
  if (sources.length === 0) throw new CommandFailure("library", "source_unavailable", "No running source keeps an index.");
  const scans = [];
  for (const source of sources) scans.push({ plugin_id: source.id, ...(await context.library.scanStart({ plugin_id: source.id, ...full })) });
  return { scans };
}

/**
 * `stems.split`: splits each track's stems in turn through the host's prepare step (a cache hit answers at once), as the desktop
 * executor's stems batch does; answers its counts. A track whose split fails is counted, not fatal.
 */
async function split(p: { readonly tracks?: readonly Uid[]; readonly crate?: Uid; readonly model_id?: string }, context: CommandContext): Promise<unknown> {
  // The prepare step splits with the installed model, and analyses each track on the way (`analyze` is always so here).
  if (p.model_id !== undefined) {
    const model = (await context.setup.status()).models.find((one) => one.model_id === p.model_id);
    if (model?.state !== "installed") throw new CommandFailure("stems", "model_missing", `The stem model ${p.model_id} is not installed: install it in Setup.`);
  }
  const tracks = await listed(context, p);
  const counts = { split: 0, cached: 0, failed: 0, total: tracks.length };
  let lastFailure = "";
  for (const track of tracks) {
    const job = jobId("split");
    let cached = false;
    const stop = context.host.onStemJob((event) => {
      if (event.job_id === job && event.type === "stems.done") cached = event.cached;
    });
    try {
      const location = primaryLocation(track);
      await context.host.prepareTrack(location.plugin_id, {
        id: location.track_id, title: track.meta.title, artist: track.meta.artist, ...(track.meta.album ? { album: track.meta.album } : {}),
        ...(track.meta.duration_ms ? { durationSec: track.meta.duration_ms / 1000 } : {}),
      }, job);
      if (cached) counts.cached += 1;
      else counts.split += 1;
    } catch (error) {
      counts.failed += 1;
      lastFailure = `${track.meta.title}: ${error instanceof Error ? error.message : String(error)}`;
    } finally {
      stop();
    }
  }
  if (counts.total > 0 && counts.failed === counts.total) throw new CommandFailure("stems", "split_failed", counts.total === 1 ? lastFailure : `None of the ${counts.total} tracks could be split. ${lastFailure}`);
  return counts;
}

let jobCounter = 0;
const jobId = (kind: string) => `ui-${kind}-${Date.now().toString(36)}-${(jobCounter += 1)}`;

type Provisioned = Extract<ProvisionEvent, { readonly type: "provision.done" }>;

/**
 * Runs one install job (`start` with its job id) to its terminal provision event: `{asset, event}` when done; a failed one fails with
 * the provisioner's code, a cancelled one as cancelled (docs/control.md, Jobs).
 */
async function provision(context: CommandContext, asset: Asset, start: (job: string) => Promise<void>): Promise<{ readonly asset: Asset; readonly event: Provisioned }> {
  const job = jobId("install");
  let stop: () => void = () => undefined;
  const ended = new Promise<ProvisionEvent>((resolve) => {
    stop = context.setup.subscribe((event) => {
      if (event.job_id === job && (event.type === "provision.done" || event.type === "provision.failed" || event.type === "provision.cancelled")) resolve(event);
    });
  });
  try {
    await start(job);
    const event = await ended;
    if (event.type === "provision.failed") throw new SetupError(event.error_code, event.message);
    if (event.type === "provision.cancelled") throw new SetupError("cancelled", `Installing ${event.asset.id} was cancelled.`);
    return { asset, event: event as Provisioned };
  } finally {
    stop();
  }
}

/**
 * `stems.setup.install`: every asset of the plan in order, each to its terminal event, then the model's first-run benchmark. A step that
 * needs consent stops it (`license_unverified`), and so does a blocked one (its `blocked_code`, saying its `blocked_reason`).
 */
async function install(p: { readonly model_id?: string; readonly analysis?: boolean }, context: CommandContext): Promise<unknown> {
  const plan = await context.setup.plan({ ...(p.model_id ? { model_id: p.model_id } : {}), analysis: p.analysis ?? false });
  const installed = [];
  for (const step of plan.steps) {
    if (step.state === "needs_consent") {
      throw new SetupError("license_unverified", `${step.asset.id} needs its licence (${step.license.spdx}) accepted first: accept it in Setup or with mint stems setup --accept-license.`);
    }
    if (step.state === "blocked") throw new SetupError(step.blocked_code, step.blocked_reason);
    installed.push(await provision(context, step.asset, (job) => context.setup.install(job, step.asset, { acceptUnverifiedLicense: false })));
  }
  return { model_id: plan.model_id, installed, first_run: await context.setup.firstRun(plan.model_id) };
}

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
  "library.scan": scan,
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
  "track.relocate": async (p: { readonly uid: Uid; readonly path: string }, c: CommandContext) => {
    const track = (await c.library.tracksGet([p.uid])).tracks[0];
    if (!track) throw new CommandFailure("library", "not_found", `No track ${p.uid} in the library.`);
    return c.library.tracksRelocate({ uid: p.uid, plugin_id: primaryLocation(track).plugin_id, track_id: p.path });
  },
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
  "stems.split": split,
  "stems.setup.plan": (p: Parameters<SetupBridge["plan"]>[0], c: CommandContext) => c.setup.plan({ ...p, analysis: p.analysis ?? false }),
  "stems.setup.consent": (p: { readonly asset: Asset; readonly spdx: string }, c: CommandContext) => c.setup.recordConsent(p.asset, p.spdx),
  "stems.setup.install": install,
  "stems.setup.import": (p: { readonly asset: Asset; readonly path: string }, c: CommandContext) => provision(c, p.asset, (job) => c.setup.importFile(job, p.asset, p.path)),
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
