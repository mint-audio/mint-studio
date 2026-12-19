import { beforeEach, describe, expect, it, vi } from "vitest";
import { EngineCommandError, type EngineMessage } from "./engine";

type Handler = (event: { payload: unknown }) => void;
const handlers = new Map<string, Handler>();
const sent: string[] = [];
let status: unknown = { state: "connected", stream: {} };

vi.mock("@tauri-apps/api/event", () => ({
  listen: async (name: string, handler: Handler) => { handlers.set(name, handler); return () => handlers.delete(name); },
}));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (command: string, args?: { text: string }) => {
    if (command === "engine_status") return status;
    if (command === "engine_send") { sent.push(args!.text); return undefined; }
    return undefined;
  },
}));

const { TauriEngine } = await import("./tauriEngine");
const flush = () => new Promise((resolve) => setTimeout(resolve, 0));
const batch = (...events: object[]) => handlers.get("engine://batch")!({ payload: events.map((event) => ({ v: 1, frame: 0, ...event })) });

beforeEach(() => { handlers.clear(); sent.length = 0; status = { state: "connected", stream: {} }; });

describe("TauriEngine", () => {
  it("reports the connection from the initial status and resolves a command on its ack", async () => {
    const engine = new TauriEngine();
    const seen: EngineMessage[] = [];
    engine.subscribe((message) => seen.push(message));
    await flush();
    expect(seen).toContainEqual({ kind: "connection", state: "connected" });

    const done = engine.send({ cmd: "deck.play", deck: 1 });
    await flush();
    const command = JSON.parse(sent[0]!) as { seq: number; cmd: string; client: string; v: number };
    expect(command).toMatchObject({ v: 1, cmd: "deck.play", client: "ui" });
    batch({ event: "ack", seq: command.seq, client: "ui", applied_frame: 77 });
    await expect(done).resolves.toBe(77);
    expect(seen.some((message) => message.kind === "event" && message.event.event === "ack")).toBe(true);
  });

  it("leaves a command pending when another client's answer carries the same seq", async () => {
    const engine = new TauriEngine();
    engine.subscribe(() => undefined);
    await flush();
    const done = engine.send({ cmd: "deck.play", deck: 1 });
    await flush();
    const { seq } = JSON.parse(sent[0]!) as { seq: number };
    let settled = false;
    void done.then(() => { settled = true; }, () => { settled = true; });
    batch({ event: "error", seq, client: "hardware", code: "no_such_deck", message: "not ours" }, { event: "ack", seq, client: "automix", applied_frame: 1 });
    await flush();
    expect(settled).toBe(false);
    batch({ event: "ack", seq, client: "ui", applied_frame: 5 });
    await expect(done).resolves.toBe(5);
  });

  it("rejects a command the engine refused, with the engine's code", async () => {
    const engine = new TauriEngine();
    engine.subscribe(() => undefined);
    await flush();
    const done = engine.send({ cmd: "deck.play", deck: 9 as never });
    await flush();
    const { seq } = JSON.parse(sent[0]!) as { seq: number };
    batch({ event: "error", seq, client: "ui", code: "no_such_deck", message: "no deck 9" });
    await expect(done).rejects.toMatchObject({ code: "no_such_deck", name: EngineCommandError.name });
  });

  it("refuses to send, and fails what is in flight, when the engine is unavailable", async () => {
    status = { state: "unavailable", reason: "no output device" };
    const engine = new TauriEngine();
    const seen: EngineMessage[] = [];
    engine.subscribe((message) => seen.push(message));
    await flush();
    expect(seen).toContainEqual({ kind: "connection", state: "disconnected", reason: "no output device" });
    await expect(engine.send({ cmd: "deck.play", deck: 1 })).rejects.toMatchObject({ code: "disconnected" });
    expect(sent).toHaveLength(0);
  });
});
