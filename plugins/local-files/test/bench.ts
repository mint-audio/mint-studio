// Search timing over a generated library: `npm run bench`. 5,000 one-second WAV files (generated silence with fictional
// tags) in 50 folders. The plugin runs as the host runs it, over stdio, with a fresh plugin-data folder; it is started
// twice, to time the first index and the restart that finds the saved index.
import { mkdtempSync } from "node:fs";
import { join } from "node:path";
import { performance } from "node:perf_hooks";
import type { RunningPlugin } from "@mint-studio/plugin-test-host";
import { launcher, scratchDir, wav } from "./fixture.ts";

const FILES = 5000;
const FOLDERS = 50;
const QUERIES = ["tone 1234", "artist 7", "album 33", "zzz no match", "wav"];

const scratch = scratchDir();
const plugins = launcher();
const timed = async <T>(work: () => Promise<T>): Promise<[T, number]> => {
  const start = performance.now();
  const result = await work();
  return [result, performance.now() - start];
};
const round = (ms: number) => Math.round(ms * 10) / 10;

async function searches(plugin: RunningPlugin) {
  const samples: number[] = [];
  for (let pass = 0; pass < 4; pass++) {
    for (const query of QUERIES) samples.push((await timed(() => plugin.call("library.search", { query, limit: 100 })))[1]);
  }
  samples.sort((a, b) => a - b);
  return { median: round(samples[Math.floor(samples.length / 2)] as number), max: round(samples.at(-1) as number), count: samples.length };
}

try {
  for (let i = 0; i < FILES; i++) {
    const folder = `Folder ${String(i % FOLDERS).padStart(2, "0")}`;
    scratch.write(`music/${folder}/${i} Tone ${i}.wav`, wav({ title: `Tone ${i}`, artist: `Artist ${i % 97}`, album: `Album ${i % 41}` }));
  }
  const folders = [join(scratch.dir, "music")];
  const data = mkdtempSync(join(scratch.dir, "data-"));

  const [{ plugin: cold }, firstIndexMs] = await timed(() => plugins.start(folders, { data, waitMs: 120_000 }));
  const [first, firstSearchMs] = await timed(() => cold.call("library.search", { query: "tone 4999", limit: 100 }));
  const coldSearches = await searches(cold);
  await cold.shutdown();

  const [{ plugin: warm }, restartIndexMs] = await timed(() => plugins.start(folders, { data, waitMs: 120_000 }));
  const warmSearches = await searches(warm);
  await warm.shutdown();

  console.log(
    JSON.stringify({
      files: FILES,
      firstIndexMs: Math.round(firstIndexMs),
      restartIndexMs: Math.round(restartIndexMs),
      firstSearchMs: round(firstSearchMs),
      firstSearchHits: first.tracks.length,
      medianSearchMs: coldSearches.median,
      maxSearchMs: coldSearches.max,
      medianSearchAfterRestartMs: warmSearches.median,
      searches: coldSearches.count + warmSearches.count,
    }),
  );
} finally {
  plugins.stopAll();
  scratch.remove();
}
