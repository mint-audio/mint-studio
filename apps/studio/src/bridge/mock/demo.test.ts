import Ajv2020 from "ajv/dist/2020";
import addFormats from "ajv-formats";
import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import type { AnalysisEvent } from "../analysis";
import type { LibraryEvent, LibraryJobEvent } from "../library";
import type { ProvisionEvent } from "../setup";
import { MockAnalysis } from "./analysis";
import type { StemJobEvent } from "../host";
import { createMockBridges } from "../index";
import { demoCatalog, sourceTrack } from "./catalog";
import { MockLibrary } from "./library";
import { MockSetup } from "./setup";

const SCHEMAS = resolve(__dirname, "../../../../../schemas");
const ajv = new Ajv2020({ strict: false, allErrors: true });
addFormats(ajv);
for (const file of readdirSync(SCHEMAS).filter((name) => name.endsWith(".schema.json"))) ajv.addSchema(JSON.parse(readFileSync(resolve(SCHEMAS, file), "utf8")));
const valid = (name: string, value: unknown) => {
  const validate = ajv.getSchema(`https://mint-studio.dev/schemas/${name}.schema.json`)!;
  const ok = validate(value) as boolean;
  return ok ? "valid" : JSON.stringify(validate.errors).slice(0, 600);
};
const wait = (ms = 0) => new Promise((done) => setTimeout(done, ms));
const demo = (storage?: Pick<Storage, "getItem" | "setItem">) => new MockLibrary({ latencyMs: 0, demo: true, ...(storage ? { storage } : {}) });

async function jobEnd(library: MockLibrary, start: () => Promise<{ job: string }>): Promise<{ events: LibraryJobEvent[]; end: LibraryJobEvent }> {
  const events: LibraryJobEvent[] = [];
  const done = new Promise<LibraryJobEvent>((resolve) => {
    library.subscribe((event: LibraryEvent) => {
      if (event.type !== "library.job") return;
      events.push(event);
      if (event.state !== "running") resolve(event);
    });
  });
  const { job } = await start();
  const end = await done;
  expect(end.job).toBe(job);
  return { events, end };
}

describe("demo collection", () => {
  it("is 2,000 fictional tracks with the special cases a demo needs, all in the contract's shape", async () => {
    const catalog = demoCatalog();
    expect(catalog).toHaveLength(2000);
    expect(catalog.filter((entry) => entry.bpm === null)).toHaveLength(1);
    expect(catalog.filter((entry) => entry.missing).length).toBeGreaterThanOrEqual(5);
    expect(catalog.filter((entry) => !entry.analysed).length).toBeGreaterThan(20);
    expect(catalog.filter((entry) => entry.hasStems).length).toBeGreaterThan(300);
    expect(new Set(catalog.map((entry) => entry.uid)).size).toBe(2000);
    const library = demo();
    const { tracks } = await library.tracksQuery({ limit: 500 });
    for (const track of tracks) expect(valid("library-track", track)).toBe("valid");
    const beatless = catalog.find((entry) => entry.bpm === null)!;
    const [gridless] = (await library.tracksGet([beatless.uid])).tracks;
    expect(gridless!.analysis).toMatchObject({ bpm: null, beats_per_bar: null, downbeat_index: null });
    expect(valid("library-track", gridless)).toBe("valid");
    expect(valid("library-crates", await library.cratesTree())).toBe("valid");
    expect(valid("library-tags", await library.tagsCatalog())).toBe("valid");
    for (const clip of (await library.clipsList()).clips) expect(valid("library-clip", clip)).toBe("valid");
    for (const preset of (await library.padsList()).presets) expect(valid("library-pad-preset", preset)).toBe("valid");
    for (const { uid } of (await library.setsList()).sets) expect(valid("library-set", await library.setsGet(uid))).toBe("valid");
    const sessions = (await library.historySessions({ limit: 20 })).sessions;
    expect(sessions.length).toBeGreaterThanOrEqual(6);
    const older = (await library.historySessions({ limit: 20, before: sessions[1]!.uid })).sessions;
    expect(older.map((one) => one.uid)).toEqual(sessions.slice(2).map((one) => one.uid));
    expect(valid("library-history", await library.historyGet(sessions[0]!.uid))).toBe("valid");
    const cued = tracks.find((track) => track.flags.has_cues)!;
    expect(valid("library-cues", await library.cuesGet(cued.uid))).toBe("valid");
    const edited = (await library.tracksQuery({ limit: 1, filter: { match: "all", rules: [{ field: "has_edits", op: "is", value: true }] } })).tracks[0]!;
    for (const edit of (await library.editsList(edited.uid)).edit_lists) expect(valid("library-edit-list", edit)).toBe("valid");
  });

  it("keeps cues, grids and edit lists across a reload through storage", async () => {
    const data = new Map<string, string>();
    const storage = { getItem: (key: string) => data.get(key) ?? null, setItem: (key: string, value: string) => void data.set(key, value) };
    const first = demo(storage);
    const track = (await first.tracksQuery({ limit: 1, filter: { match: "all", rules: [{ field: "has_cues", op: "is", value: false }, { field: "analyzed", op: "is", value: true }] } })).tracks[0]!;
    await first.cuesPut({ track: track.uid, cues: [{ uid: "01JH000000000000000000CUE1", kind: "hot", index: 1, name: "Drop", colour: "#ff5a5f", position_ms: 61_000, position_beats: 124, loop: null, active_loop: false }] });
    await first.gridPut({ track: track.uid, beats_per_bar: 4, locked: true, origin: "user", markers: [{ position_ms: 120, bpm: 124, beat_in_bar: 1 }] });
    const again = demo(storage);
    expect((await again.cuesGet(track.uid)).cues.map((cue) => cue.name)).toEqual(["Drop"]);
    expect(await again.gridGet(track.uid)).toMatchObject({ locked: true, origin: "user" });
    expect((await again.tracksGet([track.uid])).tracks[0]!.flags).toMatchObject({ has_cues: true, grid_locked: true });
  });

  it("keeps crates, smart crates, ratings, sets, history and analyses across a reload through storage, as the desktop library does", async () => {
    const data = new Map<string, string>();
    const storage = { getItem: (key: string) => data.get(key) ?? null, setItem: (key: string, value: string) => void data.set(key, value) };
    const first = demo(storage);
    const crate = await first.cratesCreate({ parent: null, kind: "crate", name: "Friday warm-up" });
    const smart = await first.cratesCreate({ parent: null, kind: "smart", name: "New smart crate", smart: { rules: { match: "all", rules: [{ field: "rating", op: "gte", value: 4 }] } } });
    const [rated, added] = (await first.tracksQuery({ limit: 2, filter: { match: "all", rules: [{ field: "missing", op: "is", value: false }] } })).tracks;
    await first.tracksUpdate({ uid: rated!.uid, rating: 5 });
    await first.cratesAdd({ crate: crate.uid, tracks: [added!.uid, rated!.uid] });
    const { uid: setUid } = (await first.setsList()).sets[0]!;
    const set = await first.setsGet(setUid);
    await first.setsPut({ ...set, uid: "01JH0000000000000000000SET", name: "Saturday plan" });
    const doomed = (await first.cratesTree()).nodes.find((node) => node.parent === null && node.uid !== crate.uid && node.uid !== smart.uid)!;
    await first.cratesDelete(doomed.uid);
    const analysis = new MockAnalysis({ latencyMs: 0, library: first, demo: true, storage });
    const todo = (await first.tracksQuery({ limit: 1, filter: { match: "all", rules: [{ field: "analyzed", op: "is", value: false }, { field: "missing", op: "is", value: false }] } })).tracks[0]!;
    await analysis.batch({ tracks: [todo.uid] });
    while (analysis.pending > 0) await wait(1);
    const analysed = (await first.tracksGet([todo.uid])).tracks[0]!;
    await wait();

    const again = demo(storage);
    const tree = (await again.cratesTree()).nodes;
    expect(tree.find((node) => node.uid === crate.uid)).toMatchObject({ name: "Friday warm-up", count: 2 });
    expect(tree.find((node) => node.uid === smart.uid)).toMatchObject({ kind: "smart", name: "New smart crate" });
    expect(tree.some((node) => node.uid === doomed.uid)).toBe(false);
    expect((await again.tracksQuery({ limit: 10, scope: { crate: crate.uid } })).tracks.map((track) => track.uid)).toEqual([added!.uid, rated!.uid]);
    expect((await again.tracksGet([rated!.uid])).tracks[0]!.user.rating).toBe(5);
    expect((await again.setsGet("01JH0000000000000000000SET")).name).toBe("Saturday plan");
    expect((await again.tracksGet([todo.uid])).tracks[0]).toMatchObject({ identity: "content", analysis: analysed.analysis, meta: { bpm: analysed.meta.bpm } });
    const reloaded = new MockAnalysis({ latencyMs: 0, library: again, demo: true, storage });
    expect(await reloaded.result(analysed.content_hash!)).toMatchObject({ track_hash: analysed.content_hash, analysed_at: analysed.analysis!.analyzed_at });
    expect(valid("library-crates", await again.cratesTree())).toBe("valid");
  });

  it("pages a query from one sort and sorts again after a change", async () => {
    const library = demo();
    const query = { limit: 500, sort: [{ field: "rating" as const, dir: "desc" as const }] };
    const uids: string[] = [];
    let cursor: string | null = null;
    do {
      const page = await library.tracksQuery({ ...query, ...(cursor ? { cursor } : {}) });
      uids.push(...page.tracks.map((track) => track.uid));
      cursor = page.next;
    } while (cursor);
    expect(uids).toHaveLength(2000);
    expect(new Set(uids).size).toBe(2000);
    await library.tracksUpdate({ uid: uids[0]!, rating: 0 });
    const first = await library.tracksQuery(query);
    expect(first.tracks.slice(0, 50).some((track) => track.uid === uids[0])).toBe(false);
    expect(first.tracks[0]!.uid).toBe(uids[1]);
  });

  it("runs a scan with progress and counts, and refuses a second scan of the same source", async () => {
    const library = demo();
    const run = jobEnd(library, () => library.scanStart({ plugin_id: "org.mint.source.local-files" }));
    await expect(library.scanStart({ plugin_id: "org.mint.source.local-files" })).rejects.toMatchObject({ code: "busy" });
    const { events, end } = await run;
    expect(events.filter((event) => event.state === "running").length).toBeGreaterThan(5);
    expect(events[0]).toMatchObject({ kind: "scan", total: null });
    expect(end).toMatchObject({ state: "done", counts: { missing: 7 } });
    expect(end.counts!.seen).toBe(end.total);
  });

  it("starts a first run empty: the first Local files scan adds the folder's songs, none analysed or split, and a reload keeps them", async () => {
    const data = new Map<string, string>();
    const storage = { getItem: (key: string) => data.get(key) ?? null, setItem: (key: string, value: string) => void data.set(key, value) };
    const fresh = () => new MockLibrary({ latencyMs: 0, demo: true, firstRun: true, storage });
    const library = fresh();
    expect((await library.tracksQuery({ limit: 1 })).total).toBe(0);
    expect((await library.cratesTree()).nodes).toEqual([]);
    const { end } = await jobEnd(library, () => library.scanStart({ plugin_id: "org.mint.source.local-files" }));
    const local = demoCatalog().filter((entry) => entry.plugin_id === "org.mint.source.local-files" && !entry.missing).length;
    expect(end).toMatchObject({ state: "done", total: local, counts: { seen: local, added: local, updated: 0, unchanged: 0, missing: 0 } });
    const unanalysed = { match: "all" as const, rules: [{ field: "analyzed" as const, op: "is" as const, value: false }] };
    expect((await library.tracksQuery({ limit: 1 })).total).toBe(local);
    expect((await library.tracksQuery({ limit: 1, filter: unanalysed })).total).toBe(local);
    const analysis = new MockAnalysis({ latencyMs: 0, library, demo: true, firstRun: true, storage });
    const first = demoCatalog().find((entry) => entry.plugin_id === "org.mint.source.local-files" && entry.analysed && entry.hasStems)!;
    expect(await analysis.result(first.hash)).toBeNull();
    await expect(analysis.waveformStems(first.hash, "htdemucs")).rejects.toMatchObject({ code: "stems_not_ready" });
    // The demo's own saved changes stay apart, and a reload keeps what the scan added: the next scan adds nothing.
    await wait();
    expect((await new MockLibrary({ latencyMs: 0, demo: true, storage }).tracksQuery({ limit: 1 })).total).toBe(demoCatalog().length);
    const again = fresh();
    expect((await again.tracksQuery({ limit: 1 })).total).toBe(local);
    expect((await jobEnd(again, () => again.scanStart({ plugin_id: "org.mint.source.local-files" }))).end).toMatchObject({ counts: { added: 0 } });
  });

  it("writes rekordbox and club export reports the report reader returns", async () => {
    const library = demo();
    const imported = (await jobEnd(library, () => library.rekordboxImport({ path: "/home/dj/rekordbox.xml" }))).end;
    const report = await library.reportRead(imported.report!);
    expect(valid("rekordbox-report", report)).toBe("valid");
    expect((await library.cratesTree()).nodes.some((node) => /^rekordbox \d{4}-\d{2}-\d{2} \d{2}:\d{2}$/.test(node.name))).toBe(true);
    const { nodes } = await library.cratesTree();
    const scope = { nodes: [nodes.find((node) => node.name === "Glasshouse Friday")!.uid, nodes.find((node) => node.name === "Missing files")!.uid] };
    const club = (await jobEnd(library, () => library.clubExport({ target: "/media/USB stick", scope, render_edits: true }))).end;
    const exported = await library.reportRead(club.report!);
    expect(valid("library-export-report", exported)).toBe("valid");
    const fridayTracks = new Set((await library.tracksQuery({ limit: 500, scope: { crate: scope.nodes[0]! } })).tracks.filter((track) => track.flags.has_stems).map((track) => track.uid));
    let saved = 0;
    for (const uid of fridayTracks) saved += (await library.editsList(uid)).edit_lists.length;
    expect("totals" in exported && exported.totals.rendered).toBe(saved);
    expect(exported).toMatchObject({ totals: { skipped: expect.any(Number) }, warnings: expect.arrayContaining([expect.objectContaining({ code: "filesystem_fat32" })]) });
    if ("items" in exported) expect(exported.items.some((item) => item.reason === "source_missing")).toBe(true);
    const twice = await library.reportRead((await jobEnd(library, () => library.clubExport({ target: "/media/USB stick", scope }))).end.report!);
    expect("totals" in twice && twice.totals.up_to_date).toBeGreaterThan(0);
    await expect(library.clubExport({ target: "stick", scope })).rejects.toMatchObject({ code: "target_invalid" });
    const xml = (await jobEnd(library, () => library.rekordboxExport({ path: "/home/dj/out.xml", scope: "all" }))).end;
    expect(valid("rekordbox-report", await library.reportRead(xml.report!))).toBe("valid");
    // A saved set exports as one playlist of its songs' tracks; selected tracks export without one.
    const { uid: set } = (await library.setsList()).sets[0]!;
    const songs = (await library.setsGet(set)).arrangement.songs;
    const fromSet = await library.reportRead((await jobEnd(library, () => library.rekordboxExport({ path: "/home/dj/set.xml", scope: { set } }))).end.report!);
    expect(fromSet).toMatchObject({ counts: { tracks: new Set(songs.map((song) => song.track_hash)).size } });
    const [one] = (await library.tracksQuery({ limit: 1 })).tracks;
    const picked = await library.reportRead((await jobEnd(library, () => library.rekordboxExport({ path: "/home/dj/one.xml", scope: { tracks: [one!.uid] } }))).end.report!);
    expect(picked).toMatchObject({ counts: { tracks: 1 } });
  });

  it("round-trips rekordbox: the import counts what it stored, and relinked imports export as files", async () => {
    const library = demo();
    const imported = (await jobEnd(library, () => library.rekordboxImport({ path: "/home/dj/rekordbox.xml" }))).end;
    const report = await library.reportRead(imported.report!);
    if (!("direction" in report)) throw new Error("not a rekordbox report");
    const { nodes } = await library.cratesTree();
    const promos = nodes.find((node) => node.name === "Promos")!;
    const created = (await library.tracksQuery({ limit: 50, scope: { crate: promos.uid } })).tracks;
    expect(created).toHaveLength(report.counts.tracks_created);
    const cues = (await Promise.all(created.map((track) => library.cuesGet(track.uid)))).flatMap((stored) => stored.cues);
    const grids = (await Promise.all(created.map((track) => library.gridGet(track.uid)))).filter((grid) => grid !== null);
    expect(report.counts).toMatchObject({
      hot_cues: cues.filter((cue) => cue.kind === "hot").length, memory_cues: cues.filter((cue) => cue.kind === "memory").length, grids: grids.length,
    });
    expect(report.counts.hot_cues).toBeGreaterThan(0);
    const imports = nodes.filter((node) => node.parent === report.into_folder);
    let entries = 0;
    for (const node of imports) entries += (await library.tracksQuery({ limit: 500, scope: { crate: node.uid } })).total;
    expect(report.counts.playlist_entries).toBe(entries);
    for (const track of created) await library.tracksRelocate({ uid: track.uid, plugin_id: "app.mint.studio.file", track_id: `/home/dj/Music/${track.meta.title}.mp3` });
    const all = [];
    for (let cursor: string | null | undefined; cursor !== null;) {
      const page = await library.tracksQuery({ limit: 500, ...(cursor ? { cursor } : {}) });
      all.push(...page.tracks);
      cursor = page.next;
    }
    const total = all.length;
    const remote = all.filter((track) => !track.locations.some((one) => one.plugin_id === "app.mint.studio.file" || one.file)).length;
    const xml = await library.reportRead((await jobEnd(library, () => library.rekordboxExport({ path: "/home/dj/out.xml", scope: "all" }))).end.report!);
    if (!("direction" in xml)) throw new Error("not a rekordbox report");
    expect(xml.counts.tracks).toBe(total - remote);
    expect(xml.lost.find((one) => one.what === "remote_tracks")?.count ?? 0).toBe(remote);
    expect(xml.counts.hot_cues).toBeGreaterThanOrEqual(report.counts.hot_cues);
    const relinked = (await library.tracksGet(created.map((track) => track.uid))).tracks;
    expect(relinked.every((track) => !track.flags.missing && track.locations[0]!.file?.path === track.locations[0]!.track_id)).toBe(true);
  });

  it("records plays into a session and counts plays of 30 s or more", async () => {
    const library = demo();
    const track = (await library.tracksQuery({ limit: 1 })).tracks[0]!;
    await library.historyRecordPlay({ track: track.uid, deck: 2, started_at: new Date().toISOString(), played_ms: 45_000, ended: true });
    const [latest] = (await library.historySessions({ limit: 1 })).sessions;
    expect(latest).toMatchObject({ ended_at: null, plays: 1 });
    expect((await library.tracksGet([track.uid])).tracks[0]!.stats.play_count).toBe(track.stats.play_count + 1);
  });
  it("spreads recent arrivals over weeks, with energy on every analysed one and only the last two days' waiting", async () => {
    const library = demo();
    const { tracks } = await library.tracksQuery({ limit: 60, sort: [{ field: "date_added", dir: "desc" }] });
    const days = new Set(tracks.map((track) => track.added_at.slice(0, 10)));
    expect(days.size).toBeGreaterThan(7);
    const waiting = tracks.filter((track) => track.analysis === null);
    expect(waiting.length).toBeGreaterThan(0);
    expect(waiting.length).toBeLessThan(15);
    for (const track of waiting) expect(Date.now() - Date.parse(track.added_at)).toBeLessThan(2 * 86_400_000);
    for (const track of tracks.filter((one) => one.analysis !== null)) expect(track.analysis!.energy).toEqual(expect.any(Number));
  });
});

describe("demo analysis", () => {
  it("serves results and v2 waveforms for analysed tracks, matching the contract", async () => {
    const library = demo();
    const analysis = new MockAnalysis({ latencyMs: 0, library, demo: true });
    const entry = demoCatalog().find((one) => one.analysed && one.hasStems && one.bpm !== null)!;
    const result = (await analysis.result(entry.hash))!;
    expect(valid("analysis-result", result)).toBe("valid");
    expect(result.sections.map((section) => section.kind).slice(0, 4)).toEqual(["intro", "build", entry.sung ? "chorus" : "drop", "break"]);
    const mix = await analysis.waveformMix(entry.hash);
    expect(mix).toMatchObject({ kind: "mix", binsPerSecond: 100, detailBins: Math.round(entry.durationMs / 10) });
    expect(Math.max(...mix.detail.low)).toBeGreaterThan(150);
    const stems = await analysis.waveformStems(entry.hash, "htdemucs");
    expect(stems.kind).toBe("stems");
    const beatless = demoCatalog().find((one) => one.bpm === null)!;
    expect(await analysis.result(beatless.hash)).toMatchObject({ bpm: null, grid: null, sections: [] });
  });

  it("works through a batch in stages, writes each result to the library and refuses missing files", async () => {
    const library = demo();
    const analysis = new MockAnalysis({ latencyMs: 0, library, demo: true });
    const events: AnalysisEvent[] = [];
    analysis.subscribe((event) => events.push(event));
    const todo = (await library.tracksQuery({ limit: 3, filter: { match: "all", rules: [{ field: "analyzed", op: "is", value: false }, { field: "missing", op: "is", value: false }] } })).tracks;
    const missing = (await library.tracksQuery({ limit: 1, filter: { match: "all", rules: [{ field: "missing", op: "is", value: true }] } })).tracks[0]!;
    const { jobs } = await analysis.batch({ tracks: todo.map((track) => track.uid) });
    await analysis.submit({ job_id: "again", track: missing.uid, priority: "deck", force: true });
    expect(jobs).toHaveLength(3);
    while (analysis.pending > 0) await wait(1);
    for (const event of events) expect(valid("analysis-event", event)).toBe("valid");
    expect(events.filter((event) => event.type === "analysis.done")).toHaveLength(3);
    expect(events.find((event) => event.type === "analysis.failed")).toMatchObject({ job_id: "again", error_code: "decode_failed" });
    const progress = events.filter((event): event is Extract<AnalysisEvent, { type: "analysis.progress" }> => event.type === "analysis.progress" && event.job_id === jobs[0]!.job_id);
    expect(progress.map((event) => event.stage)).toContain("grid");
    expect(progress.map((event) => event.fraction)).toEqual([...progress.map((event) => event.fraction)].sort((a, b) => a - b));
    const after = (await library.tracksGet(todo.map((track) => track.uid))).tracks;
    expect(after.every((track) => track.analysis !== null && track.identity === "content")).toBe(true);
    for (const track of after) expect(valid("library-track", track)).toBe("valid");
  });
});

describe("demo setup", () => {
  it("goes from nothing installed through a failed, resumed download to a benchmark with a fallback", async () => {
    const setup = new MockSetup(0, "not_installed");
    const events: ProvisionEvent[] = [];
    setup.subscribe((event) => events.push(event));
    expect((await setup.status()).models[0]!.state).toBe("missing");
    const plan = await setup.plan({ analysis: true });
    expect(valid("stem-setup-plan", plan)).toBe("valid");
    expect(plan.benchmark_needed).toBe(true);
    const key = plan.steps.find((step) => step.state === "needs_consent")!;
    await expect(setup.install("k1", key.asset, { acceptUnverifiedLicense: false })).rejects.toMatchObject({ code: "license_unverified" });
    const model = plan.steps[0]!.asset;
    setup.failNextDownload();
    await setup.install("m1", model, { acceptUnverifiedLicense: false });
    await wait(5);
    expect(events.at(-1)).toMatchObject({ type: "provision.failed", error_code: "source_unreachable" });
    expect((await setup.status()).models[0]!.state).toBe("partial");
    await setup.install("m2", model, { acceptUnverifiedLicense: false });
    await wait(5);
    expect(events.find((event) => event.type === "provision.started" && event.job_id === "m2")).toMatchObject({ resumed_bytes: expect.any(Number) });
    expect(events.at(-1)).toMatchObject({ type: "provision.done", job_id: "m2", already_installed: false });
    for (const event of events) expect(valid("stem-provision-event", event)).toBe("valid");
    setup.failNextBenchmark();
    const first = await setup.firstRun("htdemucs");
    expect(valid("stem-first-run", first)).toBe("valid");
    expect(first).toMatchObject({ selected: { provider: "directml" }, fallback_from: { provider: "cuda", error_code: "provider_crashed" } });
    expect((await setup.plan({ analysis: false })).benchmark_needed).toBe(false);
  });

  it("keeps a first run's installed models, licence consents and benchmark across a reload, beside the library", async () => {
    const data = new Map<string, string>();
    const storage = { getItem: (key: string) => data.get(key) ?? null, setItem: (key: string, value: string) => void data.set(key, value) };
    const first = createMockBridges({ latencyMs: 0, demo: true, firstRun: true, storage, splitMs: 0 });
    expect(first.mock.setup.stemModelInstalled()).toBe(false);
    const plan = await first.setup.plan({ analysis: true });
    const key = plan.steps.find((step) => step.state === "needs_consent")!;
    await first.setup.recordConsent(key.asset, key.license!.spdx);
    for (const step of plan.steps) await first.setup.install(`i-${step.asset.id}`, step.asset, { acceptUnverifiedLicense: false });
    await wait(5);
    await first.setup.firstRun("htdemucs");
    expect(first.mock.setup.stemModelInstalled()).toBe(true);
    // A split on this page load: the library marks it, and the next page load finds it in the stem cache.
    await jobEnd(first.mock.library, () => first.library.scanStart({ plugin_id: "org.mint.source.local-files" }));
    const entry = demoCatalog().find((one) => one.plugin_id === "org.mint.source.local-files" && !one.missing)!;
    await first.host.prepareTrack(entry.plugin_id, sourceTrack(entry), "split-1");
    await wait(5);
    expect((await first.library.tracksLookup({ plugin_id: entry.plugin_id, track_id: entry.track_id })).flags.has_stems).toBe(true);

    const again = createMockBridges({ latencyMs: 0, demo: true, firstRun: true, storage, splitMs: 0 });
    expect(again.mock.setup.stemModelInstalled()).toBe(true);
    const status = await again.setup.status();
    expect([...status.models, ...status.analysis_models].every((model) => model.state === "installed")).toBe(true);
    expect(await again.setup.consent(key.asset)).toMatchObject({ spdx: key.license!.spdx });
    expect((await again.setup.plan({ analysis: true })).benchmark_needed).toBe(false);
    const events: StemJobEvent[] = [];
    again.host.onStemJob((event) => events.push(event));
    await again.host.prepareTrack(entry.plugin_id, sourceTrack(entry), "split-2");
    expect(events).toContainEqual(expect.objectContaining({ type: "stems.done", cached: true }));
    // The demo (not a first run) keeps its own.
    expect(createMockBridges({ latencyMs: 0, demo: true, storage }).mock.setup.stemModelInstalled()).toBe(true);
  });
});
