import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { cancelled, EngineCommandError, type EngineBridge, type EngineCommand, type EngineErrorCode, type EngineEvent, type EngineMessage } from "./engine";

type EngineStatus = { state: "connected"; stream: unknown } | { state: "unavailable"; reason: string };

interface Pending {
  resolve(appliedFrame: number): void;
  reject(error: EngineCommandError): void;
}

/**
 * The Rust engine host. Commands go out as protocol JSON through `engine_send`; events come back verbatim in batches on
 * `engine://batch` (the newest `deck.state` per deck and `meter` per interval) and the device state on `engine://status`.
 */
export class TauriEngine implements EngineBridge {
  readonly label = "Mint Studio engine";
  private readonly listeners = new Set<(message: EngineMessage) => void>();
  private readonly pending = new Map<number, Pending>();
  private seq = 0;
  private connected = false;
  private starting: Promise<void> | null = null;

  subscribe(listener: (message: EngineMessage) => void): () => void {
    this.listeners.add(listener);
    this.starting ??= this.attach();
    return () => {
      this.listeners.delete(listener);
    };
  }

  async send(command: EngineCommand): Promise<number> {
    if (!this.connected) throw new EngineCommandError("disconnected", "The audio engine is not running.");
    const seq = (this.seq += 1);
    const answer = new Promise<number>((resolve, reject) => this.pending.set(seq, { resolve, reject }));
    try {
      await invoke("engine_send", { text: JSON.stringify({ v: 1, seq, client: "ui", ...command }) });
    } catch (error) {
      this.pending.delete(seq);
      throw new EngineCommandError("disconnected", String(error));
    }
    return answer;
  }

  reconnect(): void {
    void invoke("engine_reconnect");
  }

  private async attach(): Promise<void> {
    let sawStatus = false;
    await Promise.all([
      listen<EngineStatus>("engine://status", ({ payload }) => {
        sawStatus = true;
        this.onStatus(payload);
      }),
      listen<EngineEvent[]>("engine://batch", ({ payload }) => this.onBatch(payload)),
    ]);
    const current = await invoke<EngineStatus>("engine_status");
    if (!sawStatus) this.onStatus(current);
  }

  private onStatus(status: EngineStatus): void {
    if (status.state === "connected") {
      this.connected = true;
      this.emit({ kind: "connection", state: "connected" });
      return;
    }
    this.connected = false;
    for (const { reject } of this.pending.values()) reject(new EngineCommandError("disconnected", status.reason));
    this.pending.clear();
    this.emit({ kind: "connection", state: "disconnected", reason: status.reason });
  }

  private onBatch(events: readonly EngineEvent[]): void {
    for (const event of events) {
      // Answers are matched by client as well as seq: the hardware and automix clients count their own seqs.
      if (event.event === "ack" && event.client === "ui") {
        this.pending.get(event.seq)?.resolve(event.applied_frame);
        this.pending.delete(event.seq);
      } else if (event.event === "error" && event.seq !== null && event.client === "ui") {
        this.pending.get(event.seq)?.reject(new EngineCommandError(event.code as EngineErrorCode, event.message, event.deck));
        this.pending.delete(event.seq);
      } else if (event.event === "schedule.cancelled" && event.client === "ui") {
        this.pending.get(event.seq)?.reject(cancelled(event.tag));
        this.pending.delete(event.seq);
      }
      this.emit({ kind: "event", event });
    }
  }

  private emit(message: EngineMessage): void {
    for (const listener of [...this.listeners]) listener(message);
  }
}
