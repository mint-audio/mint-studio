import type { Services } from "../../services";
import type { Recording } from "../../state/studio";
import { Store } from "../../state/store";

/** One finished recording of the master output, from the engine's last `record.progress` for it. */
export interface RecordingEntry {
  readonly path: string;
  readonly bytes: number;
  readonly seconds: number;
  /** ISO time the recording ended. */
  readonly endedAt: string;
  readonly failed: boolean;
}

export type RecordingsView =
  | { readonly state: "pending" }
  | { readonly state: "ready"; readonly entries: readonly RecordingEntry[] }
  | { readonly state: "failed"; readonly message: string; readonly entries: readonly RecordingEntry[] };

const DOCUMENT = "recordings";
const KEEP = 20;

const isEntry = (value: unknown): value is RecordingEntry => {
  if (typeof value !== "object" || value === null) return false;
  const entry = value as Record<string, unknown>;
  return typeof entry.path === "string" && typeof entry.bytes === "number" && typeof entry.seconds === "number" && typeof entry.endedAt === "string"
    && typeof entry.failed === "boolean";
};

/**
 * The recent recordings: every recording the engine ends (`record.progress` stopped or failed) goes on top, the newest 20 are kept in the
 * app data folder (`settings/recordings.json`) so the list outlives the session.
 */
export class RecordingsLog {
  readonly view = new Store<RecordingsView>({ state: "pending" });
  private last: Recording | null = null;
  private entries: RecordingEntry[] = [];

  constructor(private readonly services: Services, private readonly now: () => number = Date.now) {
    services.documents.read("settings", DOCUMENT).then(
      (text) => {
        const stored = text ? (JSON.parse(text) as unknown) : [];
        const valid = Array.isArray(stored) ? stored.filter(isEntry) : [];
        this.entries = [...this.entries, ...valid.filter((one) => !this.entries.some((mine) => mine.path === one.path))].slice(0, KEEP);
        this.view.set({ state: "ready", entries: this.entries });
      },
      (error: unknown) => this.view.set({ state: "failed", message: error instanceof Error ? error.message : String(error), entries: this.entries }),
    );
    this.observe();
    services.studio.state.subscribe(() => this.observe());
  }

  private observe(): void {
    const { recording, output } = this.services.studio.state.get();
    if (recording === this.last) return;
    this.last = recording;
    if (!recording || recording.state === "recording") return;
    const entry: RecordingEntry = {
      path: recording.path, bytes: recording.bytes, seconds: recording.frames / (output?.sampleRate ?? 48_000), endedAt: new Date(this.now()).toISOString(),
      failed: recording.state === "failed",
    };
    this.entries = [entry, ...this.entries.filter((one) => one.path !== entry.path)].slice(0, KEEP);
    const view = this.view.get();
    this.view.set(view.state === "pending" ? view : { ...view, entries: this.entries });
    this.services.documents.write("settings", DOCUMENT, JSON.stringify(this.entries)).catch((error: unknown) =>
      this.view.set({ state: "failed", message: `The list of recordings could not be saved. ${error instanceof Error ? error.message : String(error)}`, entries: this.entries }));
  }
}

const logs = new WeakMap<Services, RecordingsLog>();

/** The window's recordings log, made on first use. */
export function recordingsLog(services: Services): RecordingsLog {
  let log = logs.get(services);
  if (!log) {
    log = new RecordingsLog(services);
    logs.set(services, log);
  }
  return log;
}
