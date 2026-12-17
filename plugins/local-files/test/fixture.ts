import { mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const scratch = join(dirname(fileURLToPath(import.meta.url)), "..", ".scratch");

/** One second of silence as a mono 8 kHz WAV with an INFO chunk (INAM title, IART artist, IPRD album): generated audio, no real music. */
export function wav(tags: { title?: string; artist?: string; album?: string } = {}): Buffer {
  const field = (id: string, value: string | undefined) => {
    if (!value) return Buffer.alloc(0);
    const text = Buffer.from(`${value}\0`);
    const pad = text.length % 2;
    const head = Buffer.alloc(8);
    head.write(id, 0, "ascii");
    head.writeUInt32LE(text.length, 4);
    return Buffer.concat([head, text, Buffer.alloc(pad)]);
  };
  const info = Buffer.concat([Buffer.from("INFO"), field("INAM", tags.title), field("IART", tags.artist), field("IPRD", tags.album)]);
  const list = info.length > 4 ? Buffer.concat([Buffer.from("LIST"), u32(info.length), info]) : Buffer.alloc(0);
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
  const body = Buffer.concat([Buffer.from("WAVE"), fmt, list, data]);
  return Buffer.concat([Buffer.from("RIFF"), u32(body.length), body]);
}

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
