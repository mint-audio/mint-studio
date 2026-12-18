import { describe, expect, it, vi } from "vitest";
import type { ClipCapturedEvent, CuesChangedEvent } from "../engine";
import { LibraryError } from "../library";

const calls: { command: string; args: unknown }[] = [];
let rejection: unknown = null;

vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (command: string, args?: unknown) => {
    calls.push({ command, args });
    if (rejection !== null) throw rejection;
    return {};
  },
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => undefined }));

const { TauriLibrary } = await import("./library");

const cuesChanged: CuesChangedEvent = {
  v: 1, frame: 3_614_976, event: "deck.cues.changed", deck: 1, cue_point: { beat: 4, ms: 1846 }, hot_cues: [{ index: 1, beat: 16, ms: 7385 }], saved_loops: [],
};
const captured: ClipCapturedEvent = {
  v: 1, frame: 96_000, event: "clip.captured", seq: 7, client: "ui", deck: 1, row: 1, column: 1, stems: [],
  clip: { path: "clips/.incoming/a.wav", bpm: 130, beats: 4, start_ms: 0, gain_db: 0 }, source_regions: [{ source_beat: 0, beats: 4 }], frames: 88_615,
};

describe("TauriLibrary", () => {
  it("hands the library an engine event's body: the event tag without the envelope it refuses", async () => {
    rejection = null;
    calls.length = 0;
    const library = new TauriLibrary();
    await library.cuesSaveDeck({ track: "01MA54V3ME5KH544MC213SE3X4", cues_changed: cuesChanged });
    await library.clipsAddCaptured({ clip_captured: captured, track: "01MA54V3ME5KH544MC213SE3X4", name: "cap1" });
    const { v: _v, frame: _frame, ...cuesBody } = cuesChanged;
    const { v: _cv, frame: _cframe, ...capturedBody } = captured;
    expect(calls).toEqual([
      { command: "library_cues_save_deck", args: { input: { track: "01MA54V3ME5KH544MC213SE3X4", cues_changed: cuesBody } } },
      { command: "library_clips_add_captured", args: { input: { track: "01MA54V3ME5KH544MC213SE3X4", name: "cap1", clip_captured: capturedBody } } },
    ]);
  });

  it("keeps the library's own refusals as library errors, and an IPC failure as a plain error", async () => {
    const library = new TauriLibrary();
    rejection = { code: "not_found", message: "no track" };
    await expect(library.cuesGet("01MA54V3ME5KH544MC213SE3X4")).rejects.toMatchObject({ code: "not_found" });
    rejection = "invalid args `input` for command `library_cues_get`: missing field `track`";
    const error = await library.cuesGet("01MA54V3ME5KH544MC213SE3X4").catch((caught: unknown) => caught);
    expect(error).toBeInstanceOf(Error);
    expect(error).not.toBeInstanceOf(LibraryError);
    expect((error as Error).message).toContain("invalid args");
    rejection = null;
  });
});
