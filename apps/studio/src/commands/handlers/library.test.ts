import { afterEach, describe, expect, it } from "vitest";
import { primaryLocation } from "../../bridge/library";
import { testServices } from "../../testServices";

const LOCAL = "org.mint.source.local-files";
let disposers: (() => void)[] = [];
afterEach(() => { disposers.forEach((dispose) => dispose()); disposers = []; });

async function started() {
  const services = testServices();
  disposers.push(services.dispose);
  services.studio.start();
  services.commands.start();
  return services;
}

/** A source track in the library, as a deck load or a scan would add it. */
async function libraryTrack(services: Awaited<ReturnType<typeof started>>, at = 0) {
  const track = (await services.host.search(LOCAL, "")).tracks[at]!;
  return services.library.tracksEnsure({ plugin_id: LOCAL, track });
}

describe("library and stems handlers (the browser's executor)", () => {
  it("library.scan without a source scans every running source that keeps an index, and one scan of a source at a time", async () => {
    const services = await started();
    const response = await services.commands.run("library.scan", {});
    expect(response).toMatchObject({ ok: true, result: { scans: [{ plugin_id: LOCAL }] } });
    const [scan] = (response as { result: { scans: { job: string }[] } }).result.scans;
    expect(scan!.job).toEqual(expect.any(String));
    // One scan of a source at a time: a second while it runs is refused by the library.
    expect(await services.commands.run("library.scan", { plugin_id: LOCAL })).toMatchObject({ ok: false, error: { domain: "library" } });
  });

  it("track.relocate points the track's source at the new file", async () => {
    const services = await started();
    const track = await libraryTrack(services);
    const response = await services.commands.run("track.relocate", { uid: track.uid, path: "/music/moved/tone.flac" });
    expect(response.ok).toBe(true);
    const moved = (await services.library.tracksGet([track.uid])).tracks[0]!;
    expect(primaryLocation(moved)).toMatchObject({ plugin_id: LOCAL, track_id: "/music/moved/tone.flac", status: "ok" });
    expect(await services.commands.run("track.relocate", { uid: "01JH0000000000000000000099", path: "/music/x.flac" }))
      .toMatchObject({ ok: false, error: { domain: "library", domain_code: "not_found" } });
  });

  it("stems.split splits a track once, then finds it cached, and names a failed split", async () => {
    const services = await started();
    const track = await libraryTrack(services, 100);
    expect(await services.commands.run("stems.split", { tracks: [track.uid] })).toMatchObject({ ok: true, result: { split: 1, cached: 0, failed: 0, total: 1 } });
    expect(await services.commands.run("stems.split", { tracks: [track.uid] })).toMatchObject({ ok: true, result: { split: 0, cached: 1, failed: 0, total: 1 } });
    const other = await libraryTrack(services, 101);
    services.mock.host.failNextStemJob();
    const failed = await services.commands.run("stems.split", { tracks: [other.uid] });
    expect(failed).toMatchObject({ ok: false, error: { domain: "stems", domain_code: "split_failed" } });
    expect(!failed.ok && failed.error.message).toMatch(/GPU memory/);
    expect(await services.commands.run("stems.split", { tracks: [track.uid], model_id: "no-such-model" }))
      .toMatchObject({ ok: false, error: { domain: "stems", domain_code: "model_missing" } });
  });

  it("export.track renders a track in the browser as a mock job and answers the render report", async () => {
    const services = await started();
    const track = await libraryTrack(services);
    const response = await services.commands.run("export.track", { track: track.uid, path: "/renders/tone.wav" });
    expect(response).toMatchObject({ ok: true, result: { path: "/renders/tone.wav", sample_rate: 48_000, bit_depth: 24 } });
    const { frames, seconds } = (response as { result: { frames: number; seconds: number } }).result;
    expect(seconds).toBeCloseTo((track.meta.duration_ms ?? 0) / 1000, 3);
    expect(frames).toBe(Math.round(seconds * 48_000));
    expect(await services.commands.run("export.track", { track: track.uid, path: "/renders/tone.mp3" })).toMatchObject({ ok: false, error: { code: "invalid_params", param: "path" } });
  });
});
