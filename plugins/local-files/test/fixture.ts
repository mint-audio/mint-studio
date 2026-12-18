import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { crc32, deflateSync } from "node:zlib";
import { PluginError } from "@mint-studio/plugin-sdk";
import type { LibraryChangedParams } from "@mint-studio/plugin-sdk";
import { initialize, startPlugin } from "@mint-studio/plugin-test-host";
import type { RunningPlugin } from "@mint-studio/plugin-test-host";

const scratch = join(dirname(fileURLToPath(import.meta.url)), "..", ".scratch");

export interface Tags {
  title?: string;
  artist?: string;
  album?: string;
  genre?: string;
  year?: number;
  label?: string;
  comment?: string;
  remixer?: string;
  trackNumber?: number;
  /** Picture bytes for an APIC frame, and their mime type. */
  cover?: { mime: string; data: Buffer };
}

/**
 * One second of silence as a mono 8 kHz 8-bit WAV: generated audio, no real music. Title, artist and album alone go in
 * a RIFF INFO chunk (INAM, IART, IPRD); any other tag puts everything in an ID3v2.3 `id3 ` chunk instead.
 */
export function wav(tags: Tags = {}): Buffer {
  const { title, artist, album, ...rest } = tags;
  const usesId3 = Object.values(rest).some((v) => v !== undefined);
  const fmt = Buffer.alloc(24);
  fmt.write("fmt ", 0, "ascii");
  fmt.writeUInt32LE(16, 4);
  fmt.writeUInt16LE(1, 8);
  fmt.writeUInt16LE(1, 10);
  fmt.writeUInt32LE(8000, 12);
  fmt.writeUInt32LE(8000, 16);
  fmt.writeUInt16LE(1, 20);
  fmt.writeUInt16LE(8, 22);
  const data = Buffer.concat([Buffer.from("data"), u32(8000), Buffer.alloc(8000, 128)]);
  const body = Buffer.concat([Buffer.from("WAVE"), fmt, data, usesId3 ? chunk("id3 ", id3(tags)) : info(tags)]);
  return Buffer.concat([Buffer.from("RIFF"), u32(body.length), body]);
}

function chunk(id: string, payload: Buffer): Buffer {
  const head = Buffer.alloc(8);
  head.write(id, 0, "ascii");
  head.writeUInt32LE(payload.length, 4);
  return Buffer.concat([head, payload, Buffer.alloc(payload.length % 2)]);
}

function info(tags: Tags): Buffer {
  const field = (id: string, value: string | undefined) => (value ? chunk(id, Buffer.from(`${value}\0`)) : Buffer.alloc(0));
  const fields = Buffer.concat([field("INAM", tags.title), field("IART", tags.artist), field("IPRD", tags.album)]);
  return fields.length > 0 ? chunk("LIST", Buffer.concat([Buffer.from("INFO"), fields])) : Buffer.alloc(0);
}

/** An ID3v2.3 tag with Latin-1 text frames, a comment and a front cover. */
function id3(tags: Tags): Buffer {
  const frame = (id: string, payload: Buffer) => {
    const head = Buffer.alloc(10);
    head.write(id, 0, "ascii");
    head.writeUInt32BE(payload.length, 4);
    return Buffer.concat([head, payload]);
  };
  const text = (id: string, value: string | number | undefined) => (value === undefined ? Buffer.alloc(0) : frame(id, Buffer.concat([Buffer.from([0]), Buffer.from(String(value), "latin1")])));
  const frames = Buffer.concat([
    text("TIT2", tags.title),
    text("TPE1", tags.artist),
    text("TALB", tags.album),
    text("TCON", tags.genre),
    text("TYER", tags.year),
    text("TPUB", tags.label),
    text("TPE4", tags.remixer),
    text("TRCK", tags.trackNumber),
    tags.comment === undefined ? Buffer.alloc(0) : frame("COMM", Buffer.concat([Buffer.from([0]), Buffer.from("eng\0", "latin1"), Buffer.from(tags.comment, "latin1")])),
    tags.cover === undefined ? Buffer.alloc(0) : frame("APIC", Buffer.concat([Buffer.from([0]), Buffer.from(`${tags.cover.mime}\0`, "latin1"), Buffer.from([3, 0]), tags.cover.data])),
  ]);
  const size = frames.length;
  const header = Buffer.from([0x49, 0x44, 0x33, 3, 0, 0, (size >> 21) & 0x7f, (size >> 14) & 0x7f, (size >> 7) & 0x7f, size & 0x7f]);
  return Buffer.concat([header, frames]);
}

/** A 2x2 PNG of one colour, built here (generated, not a real picture). */
export function png(rgb: [number, number, number]): Buffer {
  const part = (type: string, payload: Buffer) => {
    const typed = Buffer.concat([Buffer.from(type, "ascii"), payload]);
    const crc = Buffer.alloc(4);
    crc.writeUInt32BE(crc32(typed));
    return Buffer.concat([u32be(payload.length), typed, crc]);
  };
  const header = Buffer.concat([u32be(2), u32be(2), Buffer.from([8, 2, 0, 0, 0])]);
  const row = Buffer.from([0, ...rgb, ...rgb]);
  return Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]), part("IHDR", header), part("IDAT", deflateSync(Buffer.concat([row, row]))), part("IEND", Buffer.alloc(0))]);
}

const u32be = (n: number) => {
  const b = Buffer.alloc(4);
  b.writeUInt32BE(n);
  return b;
};

const u32 = (n: number) => {
  const b = Buffer.alloc(4);
  b.writeUInt32LE(n);
  return b;
};

export interface Scratch {
  dir: string;
  write(path: string, contents: Buffer | string): string;
  /** Returns false when the platform refuses to create the link (Windows without symlink rights). */
  link(target: string, path: string, kind: "dir" | "file"): boolean;
  remove(): void;
}

export function scratchDir(): Scratch {
  mkdirSync(scratch, { recursive: true });
  const dir = mkdtempSync(join(scratch, "t-"));
  return {
    dir,
    write(path, contents) {
      const full = join(dir, path);
      mkdirSync(dirname(full), { recursive: true });
      writeFileSync(full, contents);
      return full;
    },
    link(target, path, kind) {
      try {
        mkdirSync(dirname(join(dir, path)), { recursive: true });
        symlinkSync(join(dir, target), join(dir, path), kind === "dir" ? "junction" : "file");
        return true;
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code === "EPERM") return false;
        throw error;
      }
    },
    remove: () => rmSync(dir, { recursive: true, force: true }),
  };
}

/** Polls `probe` until it returns something truthy, failing after `ms`. */
export async function waitFor<T>(what: string, probe: () => T | undefined | false | Promise<T | undefined | false>, ms = 10_000): Promise<T> {
  const deadline = Date.now() + ms;
  for (;;) {
    const value = await probe();
    if (value) return value;
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${what}`);
    await new Promise((done) => setTimeout(done, 25));
  }
}

const pluginDir = join(dirname(fileURLToPath(import.meta.url)), "..");

/** Plugins started by a test file; `stopAll` kills any still running. */
export function launcher() {
  const running: RunningPlugin[] = [];
  return {
    /**
     * Starts the built plugin as the host does. `apiRevision` is the host's (null: a revision 0 host), `data` the
     * plugin-data folder, `readable` how many folders to wait for the first index of, and `waitMs` how long.
     */
    async start(folders: string[], { apiRevision = 1, data, readable = folders.length, waitMs }: { apiRevision?: number | null; data?: string; readable?: number; waitMs?: number } = {}) {
      const plugin = startPlugin({ dir: pluginDir, ...(data ? { env: { MINT_STUDIO_PLUGIN_DATA: data } } : {}) });
      running.push(plugin);
      const { capabilities } = await initialize(plugin, { folders, ...(apiRevision === null ? {} : { apiRevision }) });
      await waitFor("the first index", () => indexedCount(plugin) >= readable, waitMs);
      return { plugin, capabilities };
    },
    stopAll: () => {
      for (const plugin of running) plugin.kill();
    },
  };
}

/** How many folders the plugin has finished indexing, from its `log` notifications. */
export const indexedCount = (plugin: RunningPlugin) => plugin.notifications.filter((n) => n.method === "log" && /^Indexed /.test((n.params as { message: string }).message)).length;

/** The `library.changed` notifications so far. */
export const changesOf = (plugin: RunningPlugin) => plugin.notifications.filter((n) => n.method === "library.changed").map((n) => n.params as LibraryChangedParams);

/** The last status the plugin reported. */
export const statusOf = (plugin: RunningPlugin) => plugin.notifications.filter((n) => n.method === "status").at(-1)?.params as { state: string; message?: string } | undefined;

/** The error code a call failed with; fails the test if it succeeded. */
export async function failure(promise: Promise<unknown>): Promise<string> {
  try {
    await promise;
  } catch (error) {
    assert.ok(error instanceof PluginError, String(error));
    return error.code;
  }
  assert.fail("expected an error");
}
